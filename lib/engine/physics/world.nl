//! A world of bodies, written once over the two solvers: `physics.planar` and `physics.spatial` are this file with
//! `engine/physics/planar` and `engine/physics/spatial` set in, so what one teaches holds in the other.
//!
//! ```nya
//! const Layer := enum u8 { ground; creature; pickup; };
//!
//! let land := physics.spatial.World(Layer, void).create(memory, .{})!;
//! _ = land.add(.{ shape = .box(.{ 20, 1, 20 }), kind = .static })!;
//! let crate := land.add(.{ shape = .box(.{ 1, 1, 1 }), position = .{ 0, 5, 0 }, layers = .{ .creature } })!;
//! for hit in land.step(tick.seconds) {
//!     if hit.kind == .impact { thud_play(hit.point, hit.speed); }
//! }
//! ```
//!
//! One order of calls gives one run, bit for bit, on every machine and with any number of workers: both solvers say so
//! of themselves, and nothing here reads a clock, a pointer's value or a global into the state.
scope world(solver: scope);

const arena := scope "std/arena";
const character := scope "engine/physics/character";
const convert := scope "std/convert";
const entities := scope "engine/world";
const error := scope "std/error";
const flags := scope "std/flags";
const handle := scope "std/handle";
const hash := scope "std/hash";
const io := scope "std/io";
const iter := scope "std/iter";
const job := scope "std/job";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const terms := scope "engine/physics/terms";
const text := scope "std/text";
const value := scope "engine/world/value";
const water := scope "engine/physics/water";
const wiring := scope "engine/physics/wiring";

pub const .{ Shape, Coordinates, Rotation, Spin, UNTURNED, UNSPUN, GRAVITY, UNITS_PER_METER, DENSITY } := solver;
pub const JointOptions := solver.JointOptions;

/// The one layer of a program that has none of its own.
pub const Everything := enum u8 {
    everything;
};

pub const Options := struct {
    /// What `context.live`, the logs and the reports call the world.
    name: String = solver.NAME;
    /// In metres per second squared, whatever a world unit is.
    gravity: Coordinates = solver.GRAVITY;
    units_per_meter: f32 = solver.UNITS_PER_METER;
    /// How often one step solves. More is stiffer and slower.
    sub_steps: u32 = 4;
    /// Below this many metres per second two bodies meet without an `.impact`.
    hit_speed: f32 = 4.0;
    /// Where a step spreads its work. `.none` steps on the caller alone, to the same result.
    jobs: ?*mut job.Pool = .none;
    /// The most to step on. The pool may give fewer, and a simulated one gives 1; `context.live` lists how many it is.
    workers: u32 = 1;
    /// Address space for what this module keeps of the bodies.
    capacity_bytes: u64 = 256 << 20;
    /// The memory a world in space lives in when it has to be imaged. The plane needs none, and images always.
    rewind_bytes: u64 = 0;
    /// About how many bodies the world will hold. Their lists are given room once, so that growing them leaves no dead
    /// buffers in the world's arena, which every image of it copies. 0 leaves the lists to grow as bodies come.
    bodies_expected: u32 = 0;
    /// Address space for each image of the world, `capacity_bytes` for 0. An image of a world that has come to use more
    /// fails, so it is the most the world's arena is expected to hold, with room.
    image_bytes: u64 = 0;
} requires math.is_finite(gravity) and math.is_finite(hit_speed) and hit_speed >= 0.0
    and units_per_meter >= terms.UNITS_MIN and units_per_meter <= terms.UNITS_MAX and sub_steps > 0 and workers > 0
    and workers <= wiring.WORKERS_MAX and image_bytes <= capacity_bytes;

pub const CreateError := union {
    /// The process has as many worlds as the solver was built for.
    no_world;
    not_kept;
    /// A world in space with `rewind_bytes` lives beside no other one, whichever is made first.
    several_worlds;
    other_world;
    out_of_memory;
};

pub const BodyOptions := struct(Layer: type, Owner: type) {
    shape: Shape;
    position: Coordinates = .{};
    rotation: Rotation = UNTURNED;
    kind: terms.Kind = .dynamic;
    surface: terms.Surface = .{ density = solver.DENSITY };
    velocity: Coordinates = .{};
    spin: Spin = UNSPUN;
    linear_damping: f32 = 0.0;
    angular_damping: f32 = 0.0;
    /// 0 for a body that moves itself, a character.
    gravity_scale: f32 = 1.0;
    /// Swept against other moving bodies too, not only against the ground.
    is_bullet: b8 = false;
    is_sleepless: b8 = false;
    /// Never turns.
    is_upright: b8 = false;
    /// Touches nothing, and tells who comes and goes.
    is_sensor: b8 = false;
    /// Has no part in an `.impact`.
    is_quiet: b8 = false;
    /// Where to a body passes through this one freely, a ledge jumped onto from below. Zero is solid. A mesh or a
    /// ground can only be solid.
    through: Coordinates = .{};
    /// The layers it is in.
    layers: flags.flags(Layer) = flags.flags(Layer).{}.with(meta.values(Layer)[0]);
    /// The layers it touches. Two bodies touch when each is in a layer the other meets.
    meets: flags.flags(Layer) = .all;
    /// What the program finds again behind a hit, an entity's handle.
    owner: ?Owner = .none;
    name: String = "";
};

pub const BodyError := union {
    refused: terms.Refusal;
    out_of_memory;
};

/// Whether a solver can take every number of it. The shape's own are looked at where it is built.
const BodyOptions.is_whole := fn(options: *BodyOptions($Layer, $Owner), units: f32) -> b8 {
    return are_finite(options.position, units)
        and solver.is_rotation_finite(options.rotation)
        and are_finite(options.velocity, units)
        and math.is_finite(options.spin)
        and are_finite(options.through, 1.0)
        and options.surface.is_whole()
        and terms.is_amount(options.linear_damping)
        and terms.is_amount(options.angular_damping)
        and math.is_finite(options.gravity_scale);
};

/// What the world keeps of one body. Everything here stands as of the last step or the last call that changed it.
pub const Body := struct {
    id: solver.BodyId;
    geometry: solver.Geometry;
    kind: terms.Kind;
    name: terms.Name;
    /// `.none` for a surface: a chain, a mesh or a ground.
    outline: ?water.Outline;
    position: Coordinates;
    rotation: Rotation;
    velocity: Coordinates;
    spin: Spin;
    surface: terms.Surface;
    layers: u64;
    meets: u64;
    gravity_scale: f32;
    is_sensor: b8;
    is_quiet: b8;
    /// On its way to a place that `follow` gave it.
    is_driven: b8 = false;
    /// Seconds it still falls through what is one-way.
    dropping: f32 = 0.0;
    joints_count: u32 = 0;
    /// The first of its joints, the rest following by `Joint.next_after`; `joints_count` long.
    joint_first: ?JointId = .none;
    /// The step `ground` was worked out in.
    ground_step: u64 = 0;
    /// What holds it up.
    ground: ?BodyId = .none;
    /// Whether `copy_restore` leaves its place and its motion as they are then. `Bodies` sets it for a `.lasting`
    /// entity.
    is_lasting: b8 = false;
    /// Whether its entity hangs under a `.lasting` one, so that its place in the world follows from that one's.
    is_hanging: b8 = false;
    /// A number for it was refused, which is said once.
    has_refused: b8 = false;
    /// The solver lost its place, which is said once.
    was_lost: b8 = false;
};

/// Good in the run that made it, and there over a `copy_restore` too. A save leaves it out, so no entity holds one:
/// `Bodies` finds it by the entity, and a `world.Side` keeps any other.
pub const BodyId := handle.Handle(Body);
pub const BodyId.IS_OF_ONE_RUN: b8 = true;

/// What a body does, apart from where it stands: plain, for a save.
pub const Motion := struct {
    velocity: Coordinates = .{};
    spin: Spin = UNSPUN;
    /// False for one that sleeps, and for a static one.
    is_awake: b8 = true;
};

pub const Joint := struct {
    id: solver.JointId;
    kind: terms.JointKind;
    name: terms.Name;
    body: BodyId;
    other: BodyId;
    /// The joint after this one in the list of `body`'s joints, and in that of `other`'s.
    next_body: ?JointId = .none;
    next_other: ?JointId = .none;
};
/// Good in the run that made it, as a `BodyId` is. A program joins its bodies again after a load.
pub const JointId := handle.Handle(Joint);
pub const JointId.IS_OF_ONE_RUN: b8 = true;

/// Which joint follows `joint` in the list of the joints of `body`, one of the two it joins.
const Joint.next_after := fn(joint: *Joint, body: BodyId) -> ?JointId {
    return if joint.body == body { joint.next_body } else { joint.next_other };
};

const Joint.next_set := fn(joint: *mut Joint, body: BodyId, next: ?JointId) {
    if joint.body == body {
        joint.next_body = next;
    } else {
        joint.next_other = next;
    }
};

pub const Hit := struct {
    kind: terms.HitKind;
    /// The sensor, for an `.enter` and a `.leave`.
    body: BodyId;
    other: BodyId;
    /// Where they met; for a sensor the middle between the two.
    point: Coordinates;
    /// From `body` to `other`, zero for a sensor.
    normal: Coordinates;
    /// How fast they closed in, in world units per second. 0 for a sensor.
    speed: f32;
};

/// Everything of a world that a later step depends on and the solver does not hold. It stands in the world's own arena
/// whole, so a snapshot of that arena is one of it.
const State := struct(Owner: type) {
    bodies: handle.Pool(Body);
    joints: handle.Pool(Joint);
    /// By a body's slot.
    owners: list.DynamicArray(?Owner);
    /// By an entity's slot, the body `Bodies` made for it. Here, so that it goes back with the bodies it names.
    standing: list.DynamicArray(?BodyId);
    /// By the solver's index of a body.
    known: list.DynamicArray(?BodyId);
    passages: list.DynamicArray(wiring.Passage);
    gravity: Coordinates;
    steps: u64;
    seconds: f64;
    /// The bodies that have a drop window open, each once. `add` keeps room for as many as there are bodies.
    dropping: list.DynamicArray(BodyId);
    /// `through_set` changed what the next step has to ask about every contact.
    is_asking_anew: b8;
    hits: list.DynamicArray(Hit);
    /// Where the hits of sensors begin in `hits`, after the impacts of the step.
    sensors_first: u64;
    moved: list.DynamicArray(BodyId);
};

pub const World := struct(Layer: type, Owner: type) {
    /// For the solver's own functions, `box2d.b2World_…` or `box3d.b3World_…`. Lengths there are in metres.
    id: solver.WorldId;
    units_per_meter: f32;
    sub_steps: u32;
    memory: arena.Arena;
    state: *mut State(Owner);
    stage: *mut wiring.Stage;
    kept: solver.Kept;
    /// Hits that no step reported, since the world was made.
    hits_dropped: u64;
    /// Address space for each image of `memory`.
    image_bytes: u64;
    /// The lasting bodies as they are, while `copy_restore` puts the rest back. Outside `memory`, which is put back.
    lasting: list.DynamicArray(Lasting);
    listed: live.Object;
};

const WORLD: live.Kind = .{
    name = solver.NAME,
    numbers = .{
        .{ name = "bodies", unit = .count },
        .{ name = "awake", unit = .count },
        .{ name = "joints", unit = .count },
        .{ name = "contacts", unit = .count },
        .{ name = "solver memory", unit = .bytes },
        .{ name = "last step", unit = .nanoseconds, measured_only = true },
        .{ name = "hits dropped", unit = .count },
        .{ name = "workers", unit = .count },
        .{ name = "numbers refused", unit = .count },
    },
};
const BODIES: u64 = 0;
const AWAKE: u64 = 1;
const JOINTS: u64 = 2;
const CONTACTS: u64 = 3;
const SOLVER_BYTES: u64 = 4;
const STEP_TIME: u64 = 5;
const HITS_DROPPED: u64 = 6;
const WORKERS: u64 = 7;
const REFUSED: u64 = 8;

/// Stands in `memory` and stays where it is. `World.destroy` gives back the solver's part.
pub const World.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(*mut World($Layer, $Owner), CreateError) {
    let mut kept := solver.kept_create(options.rewind_bytes, memory, site)!;
    defer(.error) solver.kept_destroy(&mut kept, site);
    // A solver's workers wait for each other in C, where a simulated pool cannot switch between them.
    let workers := if let .some(jobs) := options.jobs { jobs.workers_outside(options.workers) } else { 1 };
    let stage := wiring.Stage.create(if workers > 1 { options.jobs } else { .none }, memory, site)!;
    defer(.error) stage.destroy(site);
    let made := solver.world_create(.{ gravity = options.gravity, hit_speed = options.hit_speed, workers, stage });
    let id := made.or_error(.no_world)!;
    defer(.error) solver.world_destroy(id);
    solver.kept_world(&mut kept, id);

    let world := memory.push(World(Layer, Owner))!;
    world.memory = arena.Arena.create(.{ name = options.name, capacity_bytes = options.capacity_bytes }, site)!;
    defer(.error) world.memory.destroy(site);
    let state := world.memory.push(State(Owner))!;
    state.bodies = handle.Pool(Body).create(.{ memory = .some(&mut world.memory), name = "bodies" }, site);
    state.joints = handle.Pool(Joint).create(.{ memory = .some(&mut world.memory), name = "joints" }, site);
    state.owners = list.DynamicArray(?Owner).create(&mut world.memory, site);
    state.standing = list.DynamicArray(?BodyId).create(&mut world.memory, site);
    state.known = list.DynamicArray(?BodyId).create(&mut world.memory, site);
    state.passages = list.DynamicArray(wiring.Passage).create(&mut world.memory, site);
    state.hits = list.DynamicArray(Hit).create(&mut world.memory, site);
    state.moved = list.DynamicArray(BodyId).create(&mut world.memory, site);
    state.dropping = list.DynamicArray(BodyId).create(&mut world.memory, site);
    if options.bodies_expected > 0 {
        let expected := u64.(options.bodies_expected);
        state.bodies.reserve(expected, site)!;
        state.owners.reserve(expected, site)!;
        state.known.reserve(expected, site)!;
        state.passages.reserve(expected, site)!;
        state.dropping.reserve(expected, site)!;
    }
    state.gravity = options.gravity;
    world.state = state;
    world.id = id;
    world.units_per_meter = options.units_per_meter;
    world.sub_steps = options.sub_steps;
    world.stage = stage;
    world.kept = kept;
    world.hits_dropped = 0;
    world.image_bytes = if options.image_bytes > 0 { options.image_bytes } else { options.capacity_bytes };
    world.lasting = list.DynamicArray(Lasting).create(memory, site);
    world.listed = context.live.open(&WORLD, options.name, site);
    context.live.set(world.listed, WORKERS, workers);
    log.info("a physics world was made", .{ name = options.name, workers, sub_steps = options.sub_steps });
    return world;
};

/// Takes every body and joint with it.
#resource.Release
pub const World.destroy := fn(world: *mut World($Layer, $Owner), site: meta.Location = meta.caller()) {
    let state := world.state;
    for (id, _) in state.joints.walk() {
        state.joints.free(id, site);
    }
    for (id, body) in state.bodies.walk() {
        solver.body_destroy(body.id, body.geometry);
        state.bodies.free(id, site);
    }
    solver.world_destroy(world.id);
    world.stage.destroy(site);
    solver.kept_destroy(&mut world.kept, site);
    state.joints.destroy();
    state.bodies.destroy();
    context.live.close(world.listed, site);
    world.memory.destroy(site);
};

// BODIES

/// A number that is not finite, or that no body can have, is refused.
pub const World.add := fn(
    world: *mut World($Layer, $Owner),
    options: BodyOptions(Layer, Owner),
    site: meta.Location = meta.caller(),
) -> Result(BodyId, BodyError) {
    let state := world.state;
    if not options.is_whole(world.units_per_meter) {
        context.live.add(world.listed, REFUSED);
        return .error(world.body_refused(options.name, .number_out_of_bounds, site));
    }
    let outline := solver.outline(options.shape);
    if options.through != Coordinates.{} and not solver.may_pass(outline) {
        return .error(world.body_refused(options.name, .needs_solid, site));
    }
    let name := terms.Name.of(options.name);
    let plan: solver.Plan = .{
        kind = options.kind,
        shape = options.shape,
        surface = options.surface,
        position = options.position,
        rotation = options.rotation,
        velocity = options.velocity,
        spin = options.spin,
        linear_damping = options.linear_damping,
        angular_damping = options.angular_damping,
        gravity_scale = options.gravity_scale,
        is_bullet = options.is_bullet,
        is_sleepless = options.is_sleepless,
        is_upright = options.is_upright,
        is_sensor = options.is_sensor,
        is_quiet = options.is_quiet,
        is_passable = options.through != Coordinates.{},
        layers = layer_bits(options.layers),
        meets = layer_bits(options.meets),
        name = name.start(),
    };
    let made := switch solver.body_create(world.id, &plan, world.units_per_meter) {
        case .value(made): { made };
        case .error(.refused(reason)): { return .error(world.body_refused(options.name, reason, site)); };
    };
    defer(.error) solver.body_destroy(made.id, made.geometry);

    let index := solver.body_index(made.id);
    while state.known.items.count <= index limit none {
        state.known.push(.none)!;
    }
    while state.passages.items.count <= index limit none {
        state.passages.push(.{})!;
    }
    // So that opening a drop window, which cannot fail, never has to grow the list.
    if state.bodies.count >= state.dropping.capacity {
        state.dropping.reserve(math.max(state.bodies.count + 1, state.dropping.capacity * 2))!;
    }
    let body := state.bodies.insert(
        .{
            id = made.id,
            geometry = made.geometry,
            kind = options.kind,
            name,
            outline,
            position = options.position,
            rotation = options.rotation,
            velocity = options.velocity,
            spin = options.spin,
            surface = options.surface,
            layers = plan.layers,
            meets = plan.meets,
            gravity_scale = options.gravity_scale,
            is_sensor = options.is_sensor,
            is_quiet = options.is_quiet,
        },
        site,
    )!;
    defer(.error) state.bodies.free(body, site);
    while state.owners.items.count <= u64.(body.slot) limit none {
        state.owners.push(.none)!;
    }
    state.owners[body.slot] = options.owner;
    state.known[index] = .some(body);
    state.passages[index] = .{ through = math.normalize_or(solver.widened(options.through), .{}) };
    context.live.set(world.listed, BODIES, state.bodies.count);
    return body;
};

const World.body_refused := fn(
    world: *World($Layer, $Owner),
    name: String,
    reason: terms.Refusal,
    site: meta.Location,
) -> BodyError {
    log.warn("a body was refused", .{ name, reason, site });
    context.live.failed(world.listed, "a body was refused");
    return .refused(reason);
};

/// Its joints go with it.
pub const World.remove := fn(world: *mut World($Layer, $Owner), body: BodyId, site: meta.Location = meta.caller()) {
    let state := world.state;
    let gone := *state.bodies.get(body);
    // Each `unjoin` leaves the list, so the next is read first.
    let mut at := gone.joint_first;
    for _ in 0 .. gone.joints_count {
        let .some(joint) := at else {
            break;
        };
        at = state.joints.get(joint).next_after(body);
        world.unjoin(joint, site);
    }
    if gone.dropping > 0.0 {
        state.windows_forget(body);
    }
    let index := solver.body_index(gone.id);
    state.known[index] = .none;
    state.passages[index] = .{};
    state.owners[body.slot] = .none;
    solver.body_destroy(gone.id, gone.geometry);
    state.bodies.free(body, site);
    context.live.set(world.listed, BODIES, state.bodies.count);
};

pub const World.contains := fn(world: *World($Layer, $Owner), body: BodyId) -> b8 {
    return world.state.bodies.contains(body);
};

/// What the world keeps of `body`; `body.id` in it is the solver's own. Traps when the body is gone.
pub const World.(_[_]) := fn(world: *World($Layer, $Owner), body: BodyId) -> *Body {
    let state: *State(Owner) = world.state;
    return state.bodies.get(body);
};

/// Every body, in the order of their slots. The body of the loop may remove the one it stands on.
pub const World.bodies := fn(world: *mut World($Layer, $Owner)) -> handle.Walk(Body) {
    return world.state.bodies.walk();
};

pub const World.joints := fn(world: *mut World($Layer, $Owner)) -> handle.Walk(Joint) {
    return world.state.joints.walk();
};

pub const World.owner := fn(world: *World($Layer, $Owner), body: BodyId) -> ?Owner {
    _ = world[body];
    return world.state.owners[body.slot];
};

/// Counts a number for `body` that is not finite, in metres too. The body keeps what it has, and the log says so once a
/// body. All that takes a number for a body asks this, so none reaches the solver.
pub const World.refuse := fn(world: *mut World($Layer, $Owner), body: BodyId) {
    let held := world.state.bodies.get(body);
    context.live.add(world.listed, REFUSED);
    if not held.has_refused {
        held.has_refused = true;
        context.live.failed(world.listed, "a number for a body was not finite");
        log.warn(
            "a body keeps what it has, since it was given a number that is not finite",
            .{ name = held.name.words() },
        );
    }
};

/// The same for what is of no body.
const World.number_refused := fn(world: *World($Layer, $Owner), what: String) {
    context.live.add(world.listed, REFUSED);
    log.warn("a physics world was given a number that is not finite", .{ what });
};

/// Puts a body somewhere at once, through whatever lies between, and at rest if it was on its way.
pub const World.place := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    position: Coordinates,
    rotation: Rotation,
) {
    if not are_finite(position, world.units_per_meter) or not solver.is_rotation_finite(rotation) {
        world.refuse(body);
        return;
    }
    let held := world.state.bodies.get(body);
    if held.is_driven {
        held.rest();
    }
    world.jump(held, position, rotation);
    held.position = position;
    held.rotation = rotation;
    held.is_driven = false;
};

/// Puts a body somewhere and wakes it and what touches it now, or both could hang in the air asleep.
const World.jump := fn(world: *mut World($Layer, $Owner), held: *mut Body, position: Coordinates, rotation: Rotation) {
    world.touching_wake(held);
    let place := solver.metres(position, world.units_per_meter);
    solver.body_place_set(held.id, place, solver.rotation_native(rotation));
    solver.body_awake_set(held.id, true);
};

/// Before a change that may take from what touches `held` what it rests on. A solver wakes a body for its own sake
/// only.
const World.touching_wake := fn(world: *World($Layer, $Owner), held: *Body) {
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    for contact in contacts_of(held, memory) {
        solver.body_awake_set(touching(contact, held).id, true);
    }
};

/// The contacts of a body as of the last step, all of them.
const contacts_of := fn(held: *Body, memory: *mut arena.Arena) -> Slice(*solver.ContactData) {
    let room := solver.body_contacts_room(held.id);
    if room <= 0 {
        return .{};
    }
    let .value(contacts) := memory.push_uninitialized(solver.ContactData, convert.exact(u64, s32.(room))) else {
        log.error("a body's contacts were not read, since no memory is left", .{ name = held.name.words() });
        return .{};
    };
    let count := solver.body_contacts(held.id, contacts.start, room);
    return contacts[0 .. convert.exact(u64, s32.(count))];
};

/// The other body of a contact, and the sign that turns its normal to point from `held` to it.
const touching := fn(contact: *solver.ContactData, held: *Body) -> struct { id: solver.BodyId; sign: f32; } {
    let first := solver.shape_body(contact.shapeIdA);
    if solver.body_index(first) == solver.body_index(held.id) {
        return .{ id = solver.shape_body(contact.shapeIdB), sign = 1.0 };
    }
    return .{ id = first, sign = -1.0 };
};

/// Hands the solver the place the program has for a body, before a step of `seconds`. The place it was read at last is
/// no news and leaves the solver to it. A kinematic body sweeps to a new one within the step, so it pushes what is in
/// its way and carries what stands on it by friction, and a character by `walk`; a jump past what a step can sweep, and
/// any other body, is put there at once.
pub const World.follow := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    position: Coordinates,
    rotation: Rotation,
    seconds: f32,
) {
    if not are_finite(position, world.units_per_meter) or not solver.is_rotation_finite(rotation) {
        world.refuse(body);
        return;
    }
    let held := world.state.bodies.get(body);
    let units := world.units_per_meter;
    if held.is_at(position, rotation, terms.WRITE_SLACK) {
        if held.is_driven {
            // It has arrived, and would go on by the speed that brought it.
            solver.body_place_set(held.id, solver.metres(position, units), solver.rotation_native(rotation));
            held.rest();
            held.is_driven = false;
        }
        return;
    }
    if held.kind == .kinematic and seconds > 0.0 {
        let speed := math.length(position - held.position) / (units * seconds);
        let is_near := solver.half_turn_cosine(held.rotation, rotation) >= terms.SWEEP_HALF_TURN_COSINE;
        if is_near and speed <= solver.speed_max(world.id) * terms.SWEEP_SPEED_SHARE {
            solver.body_drive(held.id, position, rotation, seconds, units);
            // The solver leaves a body asleep whose way is too short to matter; that one is put there.
            if solver.body_is_awake(held.id) {
                held.position = position;
                held.rotation = rotation;
                held.is_driven = true;
                return;
            }
        }
    }
    world.jump(held, position, rotation);
    if held.kind == .kinematic {
        held.rest();
    }
    held.position = position;
    held.rotation = rotation;
    held.is_driven = false;
};

const Body.is_at := fn(body: *Body, position: Coordinates, rotation: Rotation, slack: f32) -> b8 {
    let left := solver.widened(body.position);
    let right := solver.widened(position);
    for axis in 0 .. 3 {
        if math.abs(left[axis] - right[axis]) > math.max(math.abs(right[axis]), 1.0) * slack {
            return false;
        }
    }
    return solver.is_rotation_near(body.rotation, rotation, slack);
};

const Body.rest := fn(body: *mut Body) {
    body.velocity = .{};
    body.spin = UNSPUN;
    solver.body_velocity_set(body.id, solver.metres(.{}, 1.0));
    solver.body_spin_set(body.id, solver.spin_native(UNSPUN));
};

/// In world units per second.
pub const World.velocity := fn(world: *World($Layer, $Owner), body: BodyId) -> Coordinates {
    return solver.world_units(solver.body_velocity(world[body].id), world.units_per_meter);
};

pub const World.velocity_set := fn(world: *mut World($Layer, $Owner), body: BodyId, velocity: Coordinates) {
    if not are_finite(velocity, world.units_per_meter) {
        world.refuse(body);
        return;
    }
    let held := world.state.bodies.get(body);
    held.velocity = velocity;
    held.is_driven = false;
    solver.body_velocity_set(held.id, solver.metres(velocity, world.units_per_meter));
};

pub const World.spin := fn(world: *World($Layer, $Owner), body: BodyId) -> Spin {
    return solver.spin_world(solver.body_spin(world[body].id));
};

pub const World.spin_set := fn(world: *mut World($Layer, $Owner), body: BodyId, spin: Spin) {
    if not math.is_finite(spin) {
        world.refuse(body);
        return;
    }
    let held := world.state.bodies.get(body);
    held.spin = spin;
    held.is_driven = false;
    solver.body_spin_set(held.id, solver.spin_native(spin));
};

/// For a save, beside the body's place. One that is swept to a place by `follow` has no motion of its own.
pub const World.motion := fn(world: *World($Layer, $Owner), body: BodyId) -> Motion {
    let is_awake := world.is_awake(body);
    if world[body].is_driven {
        return .{ is_awake };
    }
    return .{ velocity = world.velocity(body), spin = world.spin(body), is_awake };
};

pub const World.motion_set := fn(world: *mut World($Layer, $Owner), body: BodyId, motion: Motion) {
    world.velocity_set(body, motion.velocity);
    world.spin_set(body, motion.spin);
    world.awake_set(body, motion.is_awake);
};

/// At once: a jump, a blow. Kilograms times world units per second, through the middle, or at `point` with a spin.
pub const World.impulse := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    impulse: Coordinates,
    point: ?Coordinates = .none,
) {
    if not are_finite(impulse, world.units_per_meter) or not are_finite(point.or(.{}), world.units_per_meter) {
        world.refuse(body);
        return;
    }
    let units := world.units_per_meter;
    let id := world[body].id;
    if let .some(at) := point {
        solver.body_impulse(id, solver.metres(impulse, units), solver.metres(at, units), true);
    } else {
        solver.body_impulse_centre(id, solver.metres(impulse, units), true);
    }
};

pub const World.spin_impulse := fn(world: *mut World($Layer, $Owner), body: BodyId, impulse: Spin) {
    let units := world.units_per_meter;
    if not math.is_finite(impulse / (units * units)) {
        world.refuse(body);
        return;
    }
    solver.body_spin_impulse(world[body].id, solver.spin_impulse_native(impulse, units), true);
};

/// Over the next step: wind, a thruster. Kilograms times world units per second squared.
pub const World.force := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    force: Coordinates,
    point: ?Coordinates = .none,
) {
    if not are_finite(force, world.units_per_meter) or not are_finite(point.or(.{}), world.units_per_meter) {
        world.refuse(body);
        return;
    }
    let units := world.units_per_meter;
    let id := world[body].id;
    if let .some(at) := point {
        solver.body_force(id, solver.metres(force, units), solver.metres(at, units), true);
    } else {
        solver.body_force_centre(id, solver.metres(force, units), true);
    }
};

/// In kilograms, 0 for a body the solver does not move.
pub const World.mass := fn(world: *World($Layer, $Owner), body: BodyId) -> f32 {
    let held := world[body];
    return if held.kind == .dynamic { solver.body_mass(held.id) } else { 0.0 };
};

pub const World.is_awake := fn(world: *World($Layer, $Owner), body: BodyId) -> b8 {
    return solver.body_is_awake(world[body].id);
};

pub const World.awake_set := fn(world: *mut World($Layer, $Owner), body: BodyId, is_awake: b8) {
    solver.body_awake_set(world[body].id, is_awake);
};

pub const World.kind_set := fn(world: *mut World($Layer, $Owner), body: BodyId, kind: terms.Kind) {
    let held := world.state.bodies.get(body);
    world.touching_wake(held);
    held.kind = kind;
    held.is_driven = false;
    solver.body_kind_set(held.id, kind);
};

pub const World.layers_set := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    layers: flags.flags(Layer),
    meets: flags.flags(Layer),
) {
    let held := world.state.bodies.get(body);
    world.touching_wake(held);
    held.layers = layer_bits(layers);
    held.meets = layer_bits(meets);
    let mut shapes: solver.ShapeId[solver.SHAPES_MAX] = .{};
    for shape in held.shapes(&mut shapes) {
        solver.shape_filter_set(*shape, held.layers, held.meets);
    }
    solver.body_awake_set(held.id, true);
};

pub const World.surface_set := fn(world: *mut World($Layer, $Owner), body: BodyId, surface: terms.Surface) {
    if not surface.is_whole() {
        world.refuse(body);
        return;
    }
    let held := world.state.bodies.get(body);
    held.surface = surface;
    let mut shapes: solver.ShapeId[solver.SHAPES_MAX] = .{};
    let all := held.shapes(&mut shapes);
    for (index, shape) in all |> iter.enumerate() {
        solver.shape_friction_set(*shape, surface.friction);
        solver.shape_restitution_set(*shape, surface.restitution);
        // The body's mass is summed anew once, after the last.
        solver.shape_density_set(*shape, surface.density, index + 1 == all.count);
    }
    solver.body_awake_set(held.id, true);
};

const Body.shapes := fn(body: *Body, out: *mut solver.ShapeId[solver.SHAPES_MAX]) -> Slice(*solver.ShapeId) {
    let count := solver.body_shapes(body.id, &mut out[0], c_int.(convert.exact(s32, solver.SHAPES_MAX)));
    return out[0 .. convert.exact(u64, s32.(count))];
};

/// Zero makes the body solid from every side. What rests on it falls when it no longer holds it.
pub const World.through_set := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    through: Coordinates,
    site: meta.Location = meta.caller(),
) -> Result(void, BodyError) {
    let held := world[body];
    if not are_finite(through, 1.0) {
        world.refuse(body);
        return .error(.refused(.number_out_of_bounds));
    }
    if through != Coordinates.{} and not solver.may_pass(held.outline) {
        return .error(world.body_refused(held.name.words(), .needs_solid, site));
    }
    world.touching_wake(held);
    world.state.is_asking_anew = true;
    world.state.passages[solver.body_index(held.id)].through = math.normalize_or(solver.widened(through), .{});
    // Only a body with a way through is put to the veto. A contact keeps the flag its shapes had when it began, which
    // `is_asking_anew` renews.
    let mut shapes: solver.ShapeId[solver.SHAPES_MAX] = .{};
    for shape in held.shapes(&mut shapes) {
        solver.shape_presolve_set(*shape, through != Coordinates.{});
    }
    solver.body_awake_set(held.id, true);
};

/// Lets a body fall through what is one-way for `seconds`, in place of what it had left.
pub const World.drop_through := fn(world: *mut World($Layer, $Owner), body: BodyId, seconds: f32) {
    if not math.is_finite(seconds) {
        world.refuse(body);
        return;
    }
    let state := world.state;
    let held := state.bodies.get(body);
    let was_open := held.dropping > 0.0;
    held.dropping = math.max(seconds, 0.0);
    let is_open := held.dropping > 0.0;
    if is_open and not was_open {
        let pushed := state.dropping.push(body);
        assert pushed is .value(_);
    }
    if was_open and not is_open {
        state.windows_forget(body);
    }
    state.passages[solver.body_index(held.id)].is_dropping = is_open;
    solver.body_awake_set(held.id, true);
};

/// Whether something that is ground holds the body up, as of the last step.
pub const World.is_grounded := fn(world: *mut World($Layer, $Owner), body: BodyId) -> b8 {
    return world.ground_of(body) is .some(_);
};

/// The first body found that is ground under this one, as of the last step. Worked out once a step.
pub const World.ground_of := fn(world: *mut World($Layer, $Owner), body: BodyId) -> ?BodyId {
    let state := world.state;
    let held := state.bodies.get(body);
    if held.ground_step != state.steps + 1 {
        held.ground_step = state.steps + 1;
        held.ground = .none;
        let memory := context.temporary;
        let mark := memory.scope_begin();
        defer memory.scope_end(mark);
        for contact in contacts_of(held, memory) {
            let other := touching(contact, held);
            if solver.contact_is_ground(contact, other.sign, solver.DOWN, terms.GROUND_NORMAL_MIN) {
                held.ground = world.known_at(solver.body_index(other.id));
                break;
            }
        }
    }
    let ground := held.ground?;
    return if state.bodies.contains(ground) { .some(ground) } else { .none };
};

// THE STEP

/// Moves the world on and tells what happened: the impacts, then who came into a sensor, then who left one, in the
/// solver's order. The slice stands until the next step. No time at all does nothing.
pub const World.step := fn(world: *mut World($Layer, $Owner), seconds: f32) -> Slice(*Hit)
requires math.is_finite(seconds)
{
    let state := world.state;
    state.hits.clear();
    state.sensors_first = 0;
    state.moved.clear();
    if seconds <= 0.0 {
        return state.hits.items;
    }
    state.steps += 1;
    state.seconds += seconds;
    let dropping_before := state.dropping.items.count;
    if dropping_before > 0 {
        world.windows_close(seconds);
    }

    // A contact taken over from the last step is not asked about again, so one that a window or a passage opens would
    // stay solid.
    let distance := solver.recycling(world.id);
    let is_asking := dropping_before > 0 or state.is_asking_anew;
    state.is_asking_anew = false;
    if is_asking {
        solver.recycling_set(world.id, 0.0);
    }
    world.stage.begin(state.passages.items);
    if live.IS_MEASURING {
        let started := context.clock.elapsed();
        world.solve(seconds);
        let spent := (context.clock.elapsed() - started).nanoseconds();
        context.live.set(world.listed, STEP_TIME, convert.saturate(u64, spent));
        log.histogram("physics.step", convert.exact(f64, spent) / 1e9);
    } else {
        world.solve(seconds);
    }
    if is_asking {
        solver.recycling_set(world.id, distance);
    }
    world.hits_collect();
    world.moves_collect();
    let counters := world.numbers_show();
    log.gauge("physics.bodies_awake", counters.bodies_awake);
    log.gauge("physics.contacts", counters.contacts);
    return state.hits.items;
};

/// The solver's own step, where the trace sees it.
const World.solve := fn(world: *mut World($Layer, $Owner), seconds: f32) {
    @trace("physics.step") {
        solver.world_step(world.id, seconds, c_int.(convert.exact(s32, world.sub_steps)));
    }
};

/// After whatever may change all of them, a step and a `copy_restore`.
const World.numbers_show := fn(world: *World($Layer, $Owner)) -> terms.Counters {
    let counters := world.counters();
    context.live.set(world.listed, BODIES, world.state.bodies.count);
    context.live.set(world.listed, JOINTS, world.state.joints.count);
    context.live.set(world.listed, AWAKE, counters.bodies_awake);
    context.live.set(world.listed, CONTACTS, counters.contacts);
    context.live.set(world.listed, SOLVER_BYTES, counters.bytes);
    return counters;
};

/// What the last step told, again.
pub const World.hits := fn(world: *World($Layer, $Owner)) -> Slice(*Hit) {
    return world.state.hits.items;
};

/// The bodies the last step moved or put to sleep, in the solver's order. All others stand where they stood.
pub const World.moved := fn(world: *World($Layer, $Owner)) -> Slice(*BodyId) {
    return world.state.moved.items;
};

/// Counts the drop windows down, those of the bodies in `dropping` alone. One that reaches its end is closed for this
/// step already, and leaves the list.
const World.windows_close := fn(world: *mut World($Layer, $Owner), seconds: f32) {
    let state := world.state;
    let mut position: u64 = 0;
    let count := state.dropping.items.count;
    while position < state.dropping.items.count limit iterations count + 1 {
        let body := state.bodies.get(state.dropping[position]);
        body.dropping = math.max(body.dropping - seconds, 0.0);
        let is_open := body.dropping > 0.0;
        state.passages[solver.body_index(body.id)].is_dropping = is_open;
        if is_open {
            position += 1;
        } else {
            _ = state.dropping.remove_swap(position);
        }
    }
};

/// Takes a body whose window closed before its time out of `dropping`.
const State.windows_forget := fn(state: *mut State($Owner), body: BodyId) {
    for position in 0 .. state.dropping.items.count {
        if state.dropping[position] == body {
            _ = state.dropping.remove_swap(position);
            return;
        }
    }
};

/// An array the solver lends until its next step.
const lent := fn(first: ?*$T, count: c_int) -> Slice(*T) {
    let .some(start) := first else {
        return .{};
    };
    return .{ start, count = convert.exact(u64, s32.(count)) };
};

/// The body behind a shape of an event, `.none` once either is gone.
const World.body_behind := fn(world: *World($Layer, $Owner), shape: solver.ShapeId) -> ?BodyId {
    if not solver.shape_is_valid(shape) {
        return .none;
    }
    return world.known_at(solver.body_index(solver.shape_body(shape)));
};

const World.known_at := fn(world: *World($Layer, $Owner), index: u64) -> ?BodyId {
    return if index < world.state.known.items.count { world.state.known[index] } else { .none };
};

const World.hits_collect := fn(world: *mut World($Layer, $Owner)) {
    let state := world.state;
    let contacts := solver.contact_events(world.id);
    let sensors := solver.sensor_events(world.id);
    let impacts := lent(contacts.hitEvents, contacts.hitCount);
    let begins := lent(sensors.beginEvents, sensors.beginCount);
    let ends := lent(sensors.endEvents, sensors.endCount);

    let dropped_before := world.hits_dropped;
    let mut impacts_count: u64 = 0;
    for event in impacts {
        let .some(body) := world.body_behind(event.shapeIdA) else {
            continue;
        };
        let .some(other) := world.body_behind(event.shapeIdB) else {
            continue;
        };
        // The solvers tell of an impact when either of the two asks for it.
        if world[body].is_quiet or world[other].is_quiet {
            continue;
        }
        if impacts_count == terms.HITS_MAX {
            world.hits_dropped += 1;
            continue;
        }
        impacts_count += 1;
        world.hit_tell(
            .{
                kind = .impact,
                body,
                other,
                point = solver.world_units(event.point, world.units_per_meter),
                normal = solver.direction(event.normal),
                speed = event.approachSpeed * world.units_per_meter,
            },
        );
    }
    // None is left out for being many: a `leave` that is lost would keep who left inside a trigger for good.
    state.sensors_first = state.hits.items.count;
    for event in begins {
        world.sensor_collect(.enter, event.sensorShapeId, event.visitorShapeId);
    }
    for event in ends {
        world.sensor_collect(.leave, event.sensorShapeId, event.visitorShapeId);
    }

    if world.hits_dropped != dropped_before {
        context.live.set(world.listed, HITS_DROPPED, world.hits_dropped);
        log.warn(
            "a physics step had more hits than it reports",
            .{ kept = state.hits.items.count, dropped = world.hits_dropped - dropped_before },
        );
    }
};

const World.hit_tell := fn(world: *mut World($Layer, $Owner), hit: Hit) {
    if world.state.hits.push(hit) is .error(_) {
        world.hits_dropped += 1;
    }
};

const World.sensor_collect := fn(
    world: *mut World($Layer, $Owner),
    kind: terms.HitKind,
    sensor: solver.ShapeId,
    visitor: solver.ShapeId,
) {
    if let .some(body) := world.body_behind(sensor) and let .some(other) := world.body_behind(visitor) {
        let units := world.units_per_meter;
        let from := solver.world_units(solver.body_position(world[body].id), units);
        let to := solver.world_units(solver.body_position(world[other].id), units);
        world.hit_tell(.{ kind, body, other, point = (from + to) * 0.5, normal = .{}, speed = 0.0 });
    }
};

const World.moves_collect := fn(world: *mut World($Layer, $Owner)) {
    let state := world.state;
    let units := world.units_per_meter;
    let events := solver.body_events(world.id);
    for event in lent(events.moveEvents, events.moveCount) {
        let .some(id) := world.known_at(solver.body_index(event.bodyId)) else {
            continue;
        };
        let body := state.bodies.get(id);
        let position := solver.world_units(event.transform.p, units);
        let rotation := solver.rotation_world(event.transform.q);
        if not are_finite(position, 1.0) or not solver.is_rotation_finite(rotation) {
            world.lost(body);
            continue;
        }
        // One that has arrived keeps the program's own numbers, so that they compare equal when they come again.
        if not (body.is_driven and body.is_at(position, rotation, terms.ARRIVE_SLACK)) {
            body.position = position;
            body.rotation = rotation;
        }
        if event.fellAsleep {
            body.velocity = .{};
            body.spin = UNSPUN;
        } else {
            body.velocity = solver.world_units(solver.body_velocity(body.id), units);
            body.spin = solver.spin_world(solver.body_spin(body.id));
        }
        if state.moved.push(id) is .error(_) {
            log.error("a physics step had no memory to tell all that moved", .{ told = state.moved.items.count });
            return;
        }
    }
};

/// A body the solver gave a place that is no number, from sizes, masses or forces too far apart. It is put back at rest
/// where it was last, or it would spoil all that it touches.
const World.lost := fn(world: *mut World($Layer, $Owner), held: *mut Body) {
    context.live.add(world.listed, REFUSED);
    if not held.was_lost {
        held.was_lost = true;
        context.live.failed(world.listed, "the solver lost a body's place");
        log.error("the solver lost a body's place, so it was put back at rest", .{ name = held.name.words() });
    }
    world.jump(held, held.position, held.rotation);
    held.rest();
    held.is_driven = false;
};

/// In metres per second squared, and in effect from the next step on. Sleeping bodies stay asleep.
pub const World.gravity_set := fn(world: *mut World($Layer, $Owner), gravity: Coordinates) {
    if not are_finite(gravity, 1.0) {
        world.number_refused("gravity");
        return;
    }
    world.state.gravity = gravity;
    solver.gravity_set(world.id, solver.metres(gravity, 1.0));
};

pub const World.gravity := fn(world: *World($Layer, $Owner)) -> Coordinates {
    return world.state.gravity;
};

/// In metres per second. Nothing below 0.
pub const World.hit_speed_set := fn(world: *mut World($Layer, $Owner), speed: f32) {
    if not math.is_finite(speed) {
        world.number_refused("hit speed");
        return;
    }
    solver.hit_speed_set(world.id, math.max(speed, 0.0));
};

// JOINTS

pub const World.join := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    other: BodyId,
    options: JointOptions,
    site: meta.Location = meta.caller(),
) -> Result(JointId, BodyError)
requires body != other
{
    let state := world.state;
    let first := world[body].id;
    let second := world[other].id;
    if not joint_is_whole(&options, world.units_per_meter) {
        context.live.add(world.listed, REFUSED);
        return .error(world.joint_refused(options.name, .number_out_of_bounds, site));
    }
    let id := switch solver.joint_create(world.id, first, second, &options, world.units_per_meter) {
        case .value(id): { id };
        case .error(.refused(reason)): { return .error(world.joint_refused(options.name, reason, site)); };
    };
    if not solver.joint_is_valid(id) {
        return .error(world.joint_refused(options.name, .solver_refused, site));
    }
    defer(.error) solver.joint_destroy(id);
    let joint := state.joints.insert(
        .{ id, kind = options.kind, name = terms.Name.of(options.name), body, other },
        site,
    )!;
    world.joint_link(joint, body);
    world.joint_link(joint, other);
    state.bodies.get(body).joints_count += 1;
    state.bodies.get(other).joints_count += 1;
    context.live.set(world.listed, JOINTS, state.joints.count);
    return joint;
};

/// Puts a new joint first in the list of the joints of `body`.
const World.joint_link := fn(world: *mut World($Layer, $Owner), joint: JointId, body: BodyId) {
    let state := world.state;
    let held := state.bodies.get(body);
    state.joints.get(joint).next_set(body, held.joint_first);
    held.joint_first = .some(joint);
};

/// Takes a joint out of the list of the joints of `body`, which it is in. The list is as long as the body's joints.
const World.joint_unlink := fn(world: *mut World($Layer, $Owner), joint: JointId, body: BodyId) {
    let state := world.state;
    let held := state.bodies.get(body);
    let mut at := held.joint_first;
    let mut before: ?JointId = .none;
    for _ in 0 .. held.joints_count {
        let .some(current) := at else {
            return;
        };
        let next := state.joints.get(current).next_after(body);
        if current == joint {
            if let .some(previous) := before {
                state.joints.get(previous).next_set(body, next);
            } else {
                held.joint_first = next;
            }
            return;
        }
        before = at;
        at = next;
    }
};

const World.joint_refused := fn(
    world: *World($Layer, $Owner),
    name: String,
    reason: terms.Refusal,
    site: meta.Location,
) -> BodyError {
    log.warn("a joint was refused", .{ name, reason, site });
    context.live.failed(world.listed, "a joint was refused");
    return .refused(reason);
};

const joint_is_whole := fn(options: *JointOptions, units: f32) -> b8 {
    return are_finite(options.anchor, units)
        and are_finite(options.anchor_other, units)
        and are_finite(options.axis, 1.0)
        and math.is_finite(options.lower / units)
        and math.is_finite(options.upper / units)
        and terms.is_amount(options.spring_hertz)
        and terms.is_amount(options.spring_damping)
        and math.is_finite(options.motor_speed / units)
        and terms.is_amount(options.motor_strength);
};

/// Wakes both bodies.
pub const World.unjoin := fn(world: *mut World($Layer, $Owner), joint: JointId, site: meta.Location = meta.caller()) {
    let state := world.state;
    let gone := *state.joints.get(joint);
    solver.joint_destroy(gone.id);
    world.joint_unlink(joint, gone.body);
    world.joint_unlink(joint, gone.other);
    state.bodies.get(gone.body).joints_count -= 1;
    state.bodies.get(gone.other).joints_count -= 1;
    state.joints.free(joint, site);
    context.live.set(world.listed, JOINTS, state.joints.count);
};

pub const World.holds := fn(world: *World($Layer, $Owner), joint: JointId) -> b8 {
    return world.state.joints.contains(joint);
};

/// What the joint bore in the last step, in newtons, for one that shall break.
pub const World.strain := fn(world: *World($Layer, $Owner), joint: JointId) -> f32 {
    let state: *State(Owner) = world.state;
    return math.length(solver.direction(solver.joint_force(state.joints.get(joint).id)));
};

// QUESTIONS

pub const Cast := struct {
    body: BodyId;
    point: Coordinates;
    normal: Coordinates;
    /// From the origin, in world units.
    distance: f32;
};

/// The first body along the way from `origin` to `origin + reach` in a layer of `meets`. Sensors are not struck.
pub const World.cast := fn(
    world: *World($Layer, $Owner),
    origin: Coordinates,
    reach: Coordinates,
    meets: flags.flags(Layer) = .all,
) -> ?Cast {
    if not are_finite(origin, world.units_per_meter) or not are_finite(reach, world.units_per_meter) {
        world.number_refused("the way of a cast");
        return .none;
    }
    let struck := solver.ray_closest(world.id, origin, reach, layer_bits(meets), world.units_per_meter)?;
    let body := world.known_at(solver.body_index(struck.body))?;
    return .some(
        .{ body, point = struck.point, normal = struck.normal, distance = struck.fraction * math.length(reach) },
    );
};

/// A body with a shape over `point`, the first the solver comes to when there are several.
pub const World.at := fn(
    world: *World($Layer, $Owner),
    point: Coordinates,
    meets: flags.flags(Layer) = .all,
) -> ?BodyId {
    if not are_finite(point, world.units_per_meter) {
        world.number_refused("the point asked for");
        return .none;
    }
    return world.known_at(solver.point_met(world.id, point, layer_bits(meets), world.units_per_meter)?);
};

/// Answers the rays of `world.Ground`, a `world.Caster`: any body but a sensor covers the ground under it.
pub const World.ground_rays_cast := fn(
    world: *World($Layer, $Owner),
    rays: Slice(*entities.GroundRay),
    shares: Slice(*mut f32),
)
requires not solver.IS_PLANAR and rays.count == shares.count
{
    for (index, ray) in rays |> iter.enumerate() {
        let reach := solver.narrowed(ray.direction);
        if let .some(struck) := world.cast(solver.narrowed(ray.origin), reach) {
            shares[index] = struck.distance / math.length(reach);
        }
    }
};

// TRIGGERS

pub const OCCUPANTS_MAX: u64 = 32;
/// Everyone can leave, come and stay in one update.
pub const TRIGGER_EVENTS_MAX: u64 = 3 * OCCUPANTS_MAX;

pub const Occupant := struct {
    body: BodyId;
    /// How many of its shapes are inside: it has left when the last one has.
    shapes_count: u32;
    is_new: b8;
};

pub const TriggerEvent := struct {
    kind: enum u8 { enter; stay; leave; };
    /// May be gone from the world, when it was removed inside.
    body: BodyId;
};

/// Who is inside a sensor, kept from step to step: one a zone, beside the world. Update it after every step, since each
/// tells once who came. It names bodies, so a save leaves it out: after a load the sensor is new, and tells a new
/// trigger of everyone inside.
pub const Trigger := struct {
    sensor: BodyId;
    /// The step whose hits were read last.
    step_read: u64 = 0;
    /// Whether one ever came for whom there was no room. Such a one is told of only once it comes again.
    is_overfull: b8 = false;
    occupants: list.Fixed(Occupant, OCCUPANTS_MAX) = .{};
    events: list.Fixed(TriggerEvent, TRIGGER_EVENTS_MAX) = .{};
};

/// Reads the last step's hits into `trigger`, once a step, and tells who left, who came and who stayed. `admits` is
/// asked when a body comes. The slice stands until the next update.
pub const World.trigger_update := fn(
    world: *World($Layer, $Owner),
    trigger: *mut Trigger,
    $admits: fn(body: BodyId) -> b8 = everyone,
) -> Slice(*TriggerEvent) {
    trigger.events.clear();
    let is_standing := world.contains(trigger.sensor);
    let mut place: u64 = 0;
    while place < trigger.occupants.view().count limit iterations OCCUPANTS_MAX {
        let occupant := &mut trigger.occupants[place];
        occupant.is_new = false;
        if is_standing and world.contains(occupant.body) {
            place += 1;
        } else {
            _ = trigger.events.push(.{ kind = .leave, body = occupant.body });
            _ = trigger.occupants.remove_swap(place);
        }
    }
    if not is_standing {
        return trigger.events.view();
    }
    if trigger.step_read != world.state.steps {
        trigger.step_read = world.state.steps;
        // The impacts of the step stand before the sensors' hits and concern no trigger.
        let sensors_first := world.state.sensors_first;
        for hit in world.hits()[sensors_first..] {
            if hit.body == trigger.sensor {
                switch hit.kind {
                    case .enter: { trigger.come(hit.other, admits) };
                    case .leave: { trigger.go(hit.other) };
                    case .impact: {};
                }
            }
        }
    }
    for occupant in trigger.occupants.view() {
        if not occupant.is_new {
            _ = trigger.events.push(.{ kind = .stay, body = occupant.body });
        }
    }
    return trigger.events.view();
};

const everyone := fn(_: BodyId) -> b8 {
    return true;
};

const Trigger.come := fn(trigger: *mut Trigger, body: BodyId, $admits: fn(body: BodyId) -> b8) {
    for occupant in trigger.occupants.view() {
        if occupant.body == body {
            occupant.shapes_count += 1;
            return;
        }
    }
    if not admits(body) {
        return;
    }
    if trigger.occupants.push(.{ body, shapes_count = 1, is_new = true }) is .error(_) {
        if not trigger.is_overfull {
            log.warn(
                "a trigger is full and leaves who comes unseen",
                .{ sensor = trigger.sensor, holds = OCCUPANTS_MAX },
            );
        }
        trigger.is_overfull = true;
        return;
    }
    _ = trigger.events.push(.{ kind = .enter, body });
};

const Trigger.go := fn(trigger: *mut Trigger, body: BodyId) {
    for (place, occupant) in trigger.occupants.view() |> iter.enumerate() {
        if occupant.body == body {
            occupant.shapes_count -= 1;
            if occupant.shapes_count == 0 {
                _ = trigger.events.push(.{ kind = .leave, body });
                _ = trigger.occupants.remove_swap(place);
            }
            return;
        }
    }
};

/// What a trigger is in `context.live`: `context.live.open(&physics.spatial.Trigger.KIND, "den")`.
pub const Trigger.KIND: live.Kind = .{
    name = "trigger",
    numbers = .{ .{ name = "occupants" }, .{ name = "events of the last update" } },
    states = .{ "open", "some went unseen" },
};
const OCCUPANTS: u64 = 0;
const TRIGGER_EVENTS: u64 = 1;
const OPEN: u64 = 0;
const UNSEEN: u64 = 1;

/// Writes the trigger into `object`, after its last update of a frame. Whoever holds
/// the trigger opens the object beside it, never in it, and closes it on the same thread where the trigger ends.
pub const Trigger.show := fn(trigger: *Trigger, object: live.Object) {
    context.live.state_set(object, if trigger.is_overfull { UNSEEN } else { OPEN });
    context.live.capacity_set(object, OCCUPANTS, OCCUPANTS_MAX);
    context.live.set(object, OCCUPANTS, trigger.occupants.view().count);
    context.live.set(object, TRIGGER_EVENTS, trigger.events.view().count);
};

// CHARACTERS

/// Moves a character's body by its input, before a step of `seconds` and after `follow` moved what it may stand on,
/// whose motion it shares. The body wants `gravity_scale = 0` and `is_upright = true`, since the character brings its
/// own fall. In the plane `input.move.y` is not read.
pub const World.walk := fn(
    world: *mut World($Layer, $Owner),
    body: BodyId,
    walker: *mut character.Character,
    input: character.Input,
    seconds: f32,
) {
    if seconds <= 0.0 {
        return;
    }
    if not math.is_finite(input.move) {
        world.refuse(body);
        return;
    }
    let move: f32x2 = if solver.IS_PLANAR { .{ input.move.x, 0.0 } } else { input.move };
    let motion := walker.step(
        .{ move, is_jump_pressed = input.is_jump_pressed, is_jump_held = input.is_jump_held },
        world.motion_of(body),
        world.ground_motion(body),
        seconds,
    );
    let velocity: f32x3 = .{ motion.along.x, motion.up * UPWARD, motion.along.y };
    world.velocity_set(body, solver.narrowed(velocity));
};

/// `Character.show` with what the body does now, after the step: a character that runs against a wall shows no speed.
pub const World.walker_show := fn(
    world: *World($Layer, $Owner),
    body: BodyId,
    walker: *character.Character,
    object: live.Object,
) {
    walker.show(world.motion_of(body), object);
};

/// Which way up is on `y`.
const UPWARD: f32 = -solver.widened(solver.DOWN).y;

const World.motion_of := fn(world: *World($Layer, $Owner), body: BodyId) -> character.Motion {
    return motion_from(world.velocity(body));
};

/// How the ground under a body moves where the body stands, so that a turning one carries it round.
const World.ground_motion := fn(world: *mut World($Layer, $Owner), body: BodyId) -> ?character.Motion {
    let ground := world.ground_of(body)?;
    let velocity := solver.body_point_velocity(world[ground].id, solver.body_position(world[body].id));
    return .some(motion_from(solver.world_units(velocity, world.units_per_meter)));
};

const motion_from := fn(velocity: Coordinates) -> character.Motion {
    let wide := solver.widened(velocity);
    return .{ along = .{ wide.x, wide.z }, up = wide.y * UPWARD };
};

// WATER

/// Pushes every dynamic body that is in one of `volumes`, before a step of `seconds`: up by the weight of what it
/// displaces, along with the flow, and against its spin.
pub const World.float := fn(world: *mut World($Layer, $Owner), volumes: Slice(*water.Volume), seconds: f32) {
    world.volumes_push(volumes, seconds, false, surface_still);
};

/// The same on a surface of the program's own, waves that are drawn too: `height_at` gives it over a point. A surface
/// that moves wakes what sleeps in it.
pub const World.float_on := fn(
    world: *mut World($Layer, $Owner),
    volumes: Slice(*water.Volume),
    seconds: f32,
    $height_at: fn(volume: *water.Volume, point: f32x3) -> f32,
) {
    world.volumes_push(volumes, seconds, true, height_at);
};

const surface_still := fn(volume: *water.Volume, _: f32x3) -> f32 {
    return volume.surface;
};

const World.volumes_push := fn(
    world: *mut World($Layer, $Owner),
    volumes: Slice(*water.Volume),
    seconds: f32,
    is_moving: b8,
    $height_at: fn(volume: *water.Volume, point: f32x3) -> f32,
) {
    if seconds <= 0.0 or volumes.count == 0 {
        return;
    }
    @trace("physics.float") {
        for (id, body) in world.state.bodies.walk() {
            if body.kind != .dynamic or body.is_sensor {
                continue;
            }
            let .some(reach) := body_reach(body) else {
                continue;
            };
            let place := solver.widened(body.position);
            // Made for the first volume the body is near, and for no body that no volume is near.
            let mut frame: ?water.Frame = .none;
            for volume in volumes {
                if not volume_is_near(volume, place, reach) {
                    continue;
                }
                if frame is .none {
                    frame = world.frame_of(body);
                }
                let .some(made) := frame else {
                    break;
                };
                world.volume_push(id, body, &made, volume, seconds, is_moving, height_at);
            }
        }
    }
};

/// How far from its place a body's outline reaches, in world units: a ball that holds the whole of it.
const body_reach := fn(body: *Body) -> ?f32 {
    let outline := body.outline?;
    return switch outline {
        case .box(size): { .some(math.length(size) * 0.5) };
        case .ball(ball): { .some(ball.radius) };
        case .capsule(capsule): { .some(capsule.length * 0.5 + capsule.radius) };
    };
};

/// Whether the ball of `reach` around `place` meets the box of `volume`, which a body outside of is not in. A little
/// more than the reach, for the place the body is kept at being the step's before. The plane leaves out its depth.
const volume_is_near := fn(volume: *water.Volume, place: f32x3, reach: f32) -> b8 {
    let slack := reach * 1.25;
    for axis in 0 .. 3 {
        if solver.IS_PLANAR and axis == 2 {
            break;
        }
        if place[axis] + slack < volume.min[axis] or place[axis] - slack > volume.max[axis] {
            return false;
        }
    }
    return true;
};

/// How much of a body is in the still water of `volume`, 0 to 1. `.none` for a chain, a mesh or a ground.
pub const World.submerged := fn(world: *World($Layer, $Owner), body: BodyId, volume: *water.Volume) -> ?f32 {
    let frame := world.frame_of(world[body])?;
    return .some(frame.submersion(volume, world.down(), fn[volume](_) volume.surface).fraction);
};

const World.frame_of := fn(world: *World($Layer, $Owner), body: *Body) -> ?water.Frame {
    let outline := body.outline?;
    return .some(
        .{
            position = solver.widened(solver.world_units(solver.body_position(body.id), world.units_per_meter)),
            axes = solver.axes(solver.body_rotation(body.id)),
            outline,
            is_planar = solver.IS_PLANAR,
        },
    );
};

const World.down := fn(world: *World($Layer, $Owner)) -> f32 {
    return if solver.widened(world.state.gravity).y < 0.0 { -1.0 } else { 1.0 };
};

const World.volume_push := fn(
    world: *mut World($Layer, $Owner),
    id: BodyId,
    body: *Body,
    frame: *water.Frame,
    volume: *water.Volume,
    seconds: f32,
    is_moving: b8,
    $height_at: fn(volume: *water.Volume, point: f32x3) -> f32,
) {
    let units := world.units_per_meter;
    let down := world.down();
    let time := world.state.seconds;
    let wind := volume.sea_wind(units);
    let under := frame.submersion(
        volume,
        down,
        fn[volume, down, time, units, wind](point: f32x3) -> f32 {
            let height := height_at(volume, point);
            if solver.IS_PLANAR {
                return height;
            }
            let .some(sea) := wind else {
                return height;
            };
            return height - down * volume.wave_height_in(sea, point, time, units);
        },
    );
    if under.fraction <= 0.0 {
        return;
    }
    let drift := if solver.IS_PLANAR { volume.flow } else { volume.drift() };
    // Still water leaves a sleeper asleep: it was at rest in it.
    let is_windy := not solver.IS_PLANAR and volume.wind != f32x3.{};
    let is_waking := is_moving or is_windy or volume.flow != f32x3.{};

    let mut size := frame.measure() * under.fraction;
    for _ in 0 .. solver.DIMENSIONS {
        size /= units;
    }
    let lift := world.state.gravity * -(volume.density * solver.DENSITY_SHARE * size);
    let push := lift + solver.narrowed(drift) * volume.linear_drag;
    if not are_finite(push, 1.0) or not math.is_finite(under.centre) or not math.is_finite(volume.angular_drag) {
        world.refuse(id);
        return;
    }
    let centre := solver.metres(solver.narrowed(under.centre), units);
    solver.body_force(body.id, solver.metres(lift, 1.0), centre, is_waking);

    // At most what stops it within the step: more would throw it back.
    let rate := math.min(volume.linear_drag * under.fraction, 1.0 / seconds);
    let velocity := solver.world_units(solver.body_velocity(body.id), units);
    let drag := (solver.narrowed(drift) - velocity) * (solver.body_mass(body.id) * rate);
    solver.body_force_centre(body.id, solver.metres(drag, units), is_waking);
    if solver.body_is_awake(body.id) {
        let slowed := solver.spin_world(solver.body_spin(body.id))
            * (1.0 / (1.0 + volume.angular_drag * under.fraction * seconds));
        solver.body_spin_set(body.id, solver.spin_native(slowed));
    }
};

// GOING BACK

/// A world at one moment. It goes back into the world it was taken of, in the run that took it. It is no save: a save
/// has a `Motion` for each body, and the program adds and joins the bodies again.
pub const Image := struct {
    bodies: arena.Snapshot;
    solver: solver.Image;
    /// Whose it is. No two objects of `context.live` ever have the same number, and beside it stands the solver's own
    /// for a registry that was full.
    owner: (live.Object, solver.WorldId);
    /// Set once both halves are there and of one moment.
    is_whole: b8 = false;
};

#resource.Release
pub const Image.destroy := fn(image: *mut Image) {
    image.bodies.destroy();
    solver.image_destroy(&mut image.solver);
    image.is_whole = false;
};

/// What `copy_restore` leaves as it is.
const Lasting := struct {
    body: BodyId;
    position: Coordinates;
    rotation: Rotation;
    motion: Motion;
};

// These make a world a `rewind.Kept`, so a history can hold one. A program that keeps a moment itself calls them too.
pub const World.Copy := Image;

/// Takes address space for the most the world can hold, `Options.image_bytes` of it; memory is used as copies are taken.
/// A world in space needs `Options.rewind_bytes`.
pub const World.copy_create := fn(
    world: *World($Layer, $Owner),
    memory: *mut arena.Arena,
) -> Result(Image, error.Error) {
    let mut image := solver.image_create(&world.kept, memory)!;
    defer(.error) solver.image_destroy(&mut image);
    return .value(
        .{
            bodies = arena.Snapshot.create_growing(world.memory.used_bytes, world.image_bytes)!,
            solver = image,
            owner = (world.listed, world.id),
        },
    );
};

pub const World.copy_destroy := fn(copy: *mut Image) {
    copy.destroy();
};

/// Between two steps. After an error the copy holds nothing, and the next one may be taken into it.
pub const World.copy_take := fn(world: *mut World($Layer, $Owner), copy: *mut Image) -> Result(void, error.Error) {
    if not world.owns(copy) {
        return .error(terms.Saving.other_world);
    }
    copy.is_whole = false;
    @trace("physics.copy_take") {
        copy.bodies.take(&world.memory)!;
        solver.image_take(&mut copy.solver, &mut world.kept, world.id)!;
    }
    copy.is_whole = true;
};

const World.owns := fn(world: *World($Layer, $Owner), copy: *Image) -> b8 {
    let (object, id) := copy.owner;
    return object == world.listed and id.index1 == world.id.index1 and id.generation == world.id.generation;
};

/// Whether `copy_restore` can go ahead. The world goes on as it is.
pub const World.copy_ready := fn(world: *mut World($Layer, $Owner), copy: *Image) -> Result(void, error.Error) {
    if not copy.is_whole or not world.owns(copy) {
        return .error(terms.Saving.other_world);
    }
    let mut lasting_count: u64 = 0;
    for held in world.state.bodies.slots.items {
        if held.live and held.value.is_lasting {
            lasting_count += 1;
        }
    }
    world.lasting.reserve(lasting_count)!;
    solver.image_ready(&copy.solver, &mut world.kept, world.id)!;
    world.memory.restore_ready(&copy.bodies).map_error(terms.not_ready)!;
};

/// Right after a `copy_ready` that went well. The world is as it was, to the last bit: the same steps from here give
/// the same again, and every handle from then names its body again. Those given out since name nothing. A lasting body
/// that is there now and was there then keeps its place and its motion, and is awake if they are others than then, as
/// is what touched it then. It never sleeps from here on for having slept now: a solver sends a whole island to sleep,
/// and that is the one of then.
pub const World.copy_restore := fn(world: *mut World($Layer, $Owner), copy: *Image) {
    let state := world.state;
    world.lasting.clear();
    @trace("physics.copy_restore") {
        for (slot, held) in state.bodies.slots.items |> iter.enumerate() {
            if held.live and held.value.is_lasting {
                let body: BodyId = .{ generation = held.generation, slot = convert.exact(u32, slot) };
                let (position, rotation) := (held.value.position, held.value.rotation);
                let pushed := world.lasting.push(.{ body, position, rotation, motion = world.motion(body) });
                assert pushed is .value(_);
            }
        }
        solver.image_restore(&copy.solver, &mut world.kept, world.id);
        world.memory.restore_readied(&copy.bodies);
        for lasted in world.lasting.items {
            if not state.bodies.contains(lasted.body) {
                continue;
            }
            let held := state.bodies.get(lasted.body);
            held.is_lasting = true;
            let then := world.motion(lasted.body);
            let is_moved := held.position != lasted.position or held.rotation != lasted.rotation;
            if is_moved or then.velocity != lasted.motion.velocity or then.spin != lasted.motion.spin {
                world.place(lasted.body, lasted.position, lasted.rotation);
                world.velocity_set(lasted.body, lasted.motion.velocity);
                world.spin_set(lasted.body, lasted.motion.spin);
            }
        }
    }
    _ = world.numbers_show();
};

/// Two worlds that go on alike have the same one. Two that differ may have the same one too, where they differ in what
/// is left out:
///
/// - The place and the motion of a lasting body, which `copy_restore` leaves alone, those of a body whose entity hangs
///   under a lasting one, which follow from it, and the contacts of both. While there is one, also which bodies are
///   awake, since a restore wakes what a lasting one touched.
/// - How long each body has been still, which decides when it sleeps. Neither solver tells it.
/// - In space, and in the plane while there is a lasting body or one under it: the impulses of a joint one by one, of
///   which only the sum is in it, and the order contacts and joints are solved in. Box2D's own digest has both, but it
///   takes in every body.
/// - The options of a joint but for its kind.
pub const World.digest := fn(world: *World($Layer, $Owner)) -> u64 {
    let state: *State(Owner) = world.state;
    let mut hasher := hash.Hasher.create(state.steps);
    let mut is_all_own := true;
    for held in state.bodies.slots.items {
        is_all_own = is_all_own and (not held.live or held.value.is_own());
    }
    if is_all_own and let .some(digest) := solver.world_digest(world.id) {
        hasher.write_word(digest);
    }
    value.digest(&mut hasher, &state.gravity);
    value.digest(&mut hasher, &state.seconds);
    value.digest(&mut hasher, &state.is_asking_anew);
    state.bodies.slots_digest(&mut hasher);
    for (slot, held) in state.bodies.slots.items |> iter.enumerate() {
        if held.live {
            held.value.digest(&mut hasher);
            if is_all_own {
                hasher.write_word(if solver.body_is_awake(held.value.id) { 1 } else { 0 });
            }
            world.contacts_digest(&held.value, &mut hasher);
            value.digest(&mut hasher, &state.passages[solver.body_index(held.value.id)].through);
            owner_digest(&mut hasher, &state.owners[slot]);
        }
    }
    state.joints.slots_digest(&mut hasher);
    for held in state.joints.slots.items {
        if held.live {
            let joint := &held.value;
            hasher.write_word(meta.enum_value(joint.kind));
            handle_digest(&mut hasher, joint.body);
            handle_digest(&mut hasher, joint.other);
            if world[joint.body].is_own() and world[joint.other].is_own() {
                let strain := (
                    solver.direction(solver.joint_force(joint.id)),
                    solver.spin_world(solver.joint_torque(joint.id)),
                );
                value.digest(&mut hasher, &strain);
            }
        }
    }
    for body in state.standing.items {
        // One that is gone reaches nothing, whichever it was.
        let there := if let .some(found) := *body and state.bodies.contains(found) { *body } else { .none };
        handle_digest(&mut hasher, there.or(.{ generation = 0, slot = 0 }));
    }
    return hasher.finish();
};

/// Whether its place goes back with the world.
const Body.is_own := fn(body: *Body) -> b8 {
    return not body.is_lasting and not body.is_hanging;
};

/// Both what the solver has and what this module goes by, which `follow` compares a new place with.
const Body.digest := fn(body: *Body, hasher: *mut hash.Hasher) {
    if body.is_own() {
        let place := (
            solver.world_units(solver.body_position(body.id), 1.0),
            solver.rotation_world(solver.body_rotation(body.id)),
            solver.world_units(solver.body_velocity(body.id), 1.0),
            solver.spin_world(solver.body_spin(body.id)),
        );
        value.digest(hasher, &place);
        let last := (body.position, body.rotation, body.is_driven);
        value.digest(hasher, &last);
    }
    let own := (body.kind, body.dropping, body.joints_count);
    value.digest(hasher, &own);
    let made := (body.surface, body.layers, body.meets, body.gravity_scale, body.is_sensor, body.is_quiet);
    value.digest(hasher, &made);
    let bound := (
        solver.body_linear_damping(body.id),
        solver.body_angular_damping(body.id),
        solver.body_is_bullet(body.id),
        solver.body_can_sleep(body.id),
        solver.body_locks(body.id).angularZ,
    );
    value.digest(hasher, &bound);
};

const World.contacts_digest := fn(world: *World($Layer, $Owner), held: *Body, hasher: *mut hash.Hasher) {
    if not held.is_own() {
        return;
    }
    let memory := context.temporary;
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    for contact in contacts_of(held, memory) {
        let index := solver.body_index(touching(contact, held).id);
        // Each is found from both sides and told once.
        if index > solver.body_index(held.id) and let .some(other) := world.known_at(index) and world[other].is_own() {
            hasher.write_word(index);
            solver.contact_digest(contact, hasher);
        }
    }
};

const handle_digest := fn(hasher: *mut hash.Hasher, body: BodyId) {
    hasher.write_word((u64.(body.generation) << 32) | body.slot);
};

const owner_digest := fn(hasher: *mut hash.Hasher, owner: *?$Owner)
requires value.is_plain_in_run(Owner)
{
    value.digest(hasher, owner);
};

/// An owner that is no plain value, a pointer, is another one in every run.
const owner_digest := fn(_: *mut hash.Hasher, _: *?$Owner)
requires not value.is_plain_in_run(Owner)
{};

// LOOKING AT IT

/// Adds the solver's picture to `shapes`, for a renderer or a test, and draws nothing. In space the solver gives no
/// shapes, so each body's own is given; a mesh and a ground show by `bounds`.
pub const World.draw := fn(
    world: *mut World($Layer, $Owner),
    shapes: *mut list.DynamicArray(terms.Drawn),
    picture: terms.Picture = .{},
    bounds: (Coordinates, Coordinates) = (solver.narrowed(FAR * -1.0), solver.narrowed(FAR)),
) -> Result(void, arena.OutOfMemory) {
    @trace("physics.draw") {
        let mut drawing: wiring.Drawing = .{ shapes, units = world.units_per_meter };
        let (from, to) := bounds;
        solver.world_draw(world.id, picture, solver.widened(from), solver.widened(to), &mut drawing);
        if drawing.is_full {
            return .error(.out_of_memory);
        }
        if picture.shapes and not solver.IS_DRAWING_SHAPES {
            for (_, body) in world.state.bodies.walk() {
                if let .some(frame) := world.frame_of(body) {
                    shapes.push(frame_drawn(&frame, body_color(body)))!;
                }
            }
        }
    }
};

/// Far enough for any world, and no infinity, which the solvers' boxes do not take.
const FAR: f32x3 = .{ 1e6, 1e6, 1e6 };

const frame_drawn := fn(frame: *water.Frame, color: u32) -> terms.Drawn {
    return switch frame.outline {
        case .box(size): { .box(.{ centre = frame.position, axes = frame.axes, size, color }) };
        case .ball(ball): { .ball(.{ centre = frame.position, radius = ball.radius, color }) };
        case .capsule(capsule): {
            .capsule(
                .{
                    from = frame.position - frame.axes[1] * (capsule.length * 0.5),
                    to = frame.position + frame.axes[1] * (capsule.length * 0.5),
                    radius = capsule.radius,
                    color,
                },
            )
        };
    };
};

/// The colours Box2D gives its own shapes.
const body_color := fn(body: *Body) -> u32 {
    if body.is_sensor {
        return 0xF5DEB3;
    }
    return switch body.kind {
        case .static: { 0x98FB98 };
        case .kinematic: { 0x4169E1 };
        case .dynamic: { if solver.body_is_awake(body.id) { 0xFFC0CB } else { 0x808080 } };
    };
};

pub const World.counters := fn(world: *World($Layer, $Owner)) -> terms.Counters {
    let told := solver.solver_counters(world.id);
    return .{
        bytes = solver.bytes_held(&world.kept, &told),
        bodies = count_of(told.bodyCount),
        bodies_awake = count_of(solver.bodies_awake(world.id)),
        shapes = count_of(told.shapeCount),
        contacts = count_of(told.contactCount),
        contacts_awake = count_of(told.awakeContactCount),
        joints = count_of(told.jointCount),
        islands = count_of(told.islandCount),
        tasks = count_of(told.taskCount),
        tree_height = count_of(told.treeHeight),
    };
};

const count_of := fn(count: c_int) -> u32 {
    return convert.exact(u32, s32.(count));
};

pub const World.profile := fn(world: *World($Layer, $Owner)) -> terms.Profile {
    let told := solver.solver_profile(world.id);
    return .{
        step = told.step,
        pairs = told.pairs,
        collide = told.collide,
        solve = told.solve,
        transforms = told.transforms,
        refit = told.refit,
        bullets = told.bullets,
        sleep = told.sleepIslands,
        sensors = told.sensors,
    };
};

/// How many steps were taken, and the seconds they add up to.
pub const World.elapsed := fn(world: *World($Layer, $Owner)) -> struct { steps: u64; seconds: f64; } {
    return .{ steps = world.state.steps, seconds = world.state.seconds };
};

/// Whether the two halves of the world agree. An `#invariant` of the program calls it.
pub const World.verify := fn(world: *mut World($Layer, $Owner)) -> Result(void, union { broken: String; }) {
    let state := world.state;
    let mut windows: u64 = 0;
    for (id, body) in state.bodies.walk() {
        if not solver.body_is_valid(body.id) {
            return .error(.broken("a body the solver does not have"));
        }
        let known := world.known_at(solver.body_index(body.id));
        if known is .none or known != .some(id) {
            return .error(.broken("a body its solver's index does not lead back to"));
        }
        if body.dropping > 0.0 {
            windows += 1;
        }
    }
    if windows != state.dropping.items.count {
        return .error(.broken("a count of drop windows that is off"));
    }
    for standing in state.standing.items {
        if let .some(body) := *standing and state.bodies.contains(body) and state.owners[body.slot] is .none {
            return .error(.broken("a body that stands for an entity and has no owner"));
        }
    }
    for (_, joint) in state.joints.walk() {
        if not solver.joint_is_valid(joint.id) {
            return .error(.broken("a joint the solver does not have"));
        }
    }
    if world.counters().bodies != convert.exact(u32, state.bodies.count) {
        return .error(.broken("a body of the solver that nothing here holds"));
    }
};

/// The counts, then a line a body and a line a joint.
pub const World.format := fn(
    world: *mut World($Layer, $Owner),
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    let state := world.state;
    let counters := world.counters();
    out.write(f"{solver.NAME}, step {state.steps}: {counters.bodies} bodies, {counters.bodies_awake} awake, ")!;
    out.write(f"{counters.contacts} contacts, {counters.joints} joints, {counters.bytes} bytes\n")!;
    for (id, body) in state.bodies.walk() {
        out.write(f"  {body.kind} '{body.name.words()}' {id} at {body.position}, turned {body.rotation}, ")!;
        let state_words := if solver.body_is_awake(body.id) { "awake" } else { "asleep" };
        out.write(f"moving {body.velocity}, {state_words}\n")!;
    }
    for (id, joint) in state.joints.walk() {
        out.write(f"  {joint.kind} '{joint.name.words()}' {id} from {joint.body} to {joint.other}\n")!;
    }
};

// ENTITIES

/// The bodies of a world of entities: an entity and its body are one thing in two modules, and this is the table
/// between them.
///
/// ```nya
/// let bodies := physics.spatial.Bodies(Monster, Layer).create(memory, .{})!;
/// _ = bodies.attach(&mut monsters, grik, .{ shape = .capsule(.{ radius = 0.3, length = 1.0 }) })!;
/// for hit in bodies.step(&mut monsters, tick.seconds) { ... }  // in place of `physics.step`
/// bodies.detach(monsters.flush());
/// ```
///
/// A save holds the entities and, for each that has a body, its `motion`, never a body. After a load the program
/// attaches each body again with that motion, and then makes the joints again, which no save holds either.
///
/// Within one run a `rewind.History` takes both back to one tick, with this in its `Rest`. It brings `physics` along,
/// so that world is not put there a second time. A `.lasting` entity's body keeps its place and motion, as the entity
/// does. A body attached since is gone, and its entity stays `.driven` until the tick that attached it runs again; the
/// program attaches one again that it attached outside a tick.
pub const Bodies := struct(Entity: type, Layer: type) {
    physics: *mut World(Layer, handle.Handle(Entity));
};

pub const Bodies.create := fn(
    memory: *mut arena.Arena,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Result(Bodies($Entity, $Layer), CreateError) {
    return .{ physics = World(Layer, handle.Handle(Entity)).create(memory, options, site)! };
};

#resource.Release
pub const Bodies.destroy := fn(bodies: *mut Bodies($Entity, $Layer), site: meta.Location = meta.caller()) {
    bodies.physics.destroy(site);
};

/// Gives `entity` a body where it stands; `options` says the rest. Its place and its owner are not read, nor is its
/// rotation where the entity has one. `motion` goes before the velocity and the spin of `options`: it is what a save
/// kept. From here on the entity is `.driven` unless the program moves the body, a `.kinematic` one. A body it had is
/// replaced.
pub const Bodies.attach := fn(
    bodies: *mut Bodies($Entity, $Layer),
    world: *mut entities.World(Entity),
    entity: handle.Handle(Entity),
    options: BodyOptions(Layer, handle.Handle(Entity)),
    motion: ?Motion = .none,
    site: meta.Location = meta.caller(),
) -> Result(BodyId, BodyError) {
    let physics := bodies.physics;
    let state := physics.state;
    let row := world[entity];
    let (position, rotation) := place_in(row, options.rotation);
    let mut placed := options;
    placed.position = position;
    placed.rotation = rotation;
    placed.owner = .some(entity);
    if let .some(kept) := motion {
        placed.velocity = kept.velocity;
        placed.spin = kept.spin;
    }
    while state.standing.items.count <= u64.(entity.slot) limit none {
        _ = state.standing.push(.none)!;
    }
    // Of whichever entity had the slot: one that is gone and was not detached leaves its body here.
    let before := state.standing[entity.slot];
    let is_replaced := if let .some(old) := before { physics.contains(old) } else { false };
    let body := physics.add(placed, site)!;
    if let .some(old) := before and is_replaced {
        physics.remove(old, site);
    }
    state.standing[entity.slot] = .some(body);
    if let .some(kept) := motion and not kept.is_awake {
        physics.awake_set(body, false);
    }
    let status := row.at(.status);
    state.bodies.get(body).is_lasting = .lasting in *status;
    state.bodies.get(body).is_hanging = hangs_on_lasting(world, entity);
    *status = if options.kind == .dynamic { status.with(.driven) } else { status.without(.driven) };
    return body;
};

pub const Bodies.get := fn(bodies: *Bodies($Entity, $Layer), entity: handle.Handle(Entity)) -> ?BodyId {
    let state: *State(handle.Handle(Entity)) = bodies.physics.state;
    if u64.(entity.slot) >= state.standing.items.count {
        return .none;
    }
    let body := state.standing[entity.slot]?;
    return if state.bodies.contains(body) and state.owners[body.slot] == .some(entity) { .some(body) } else { .none };
};

/// What a save keeps of an entity's body, `.none` for one without.
pub const Bodies.motion := fn(bodies: *Bodies($Entity, $Layer), entity: handle.Handle(Entity)) -> ?Motion {
    return .some(bodies.physics.motion(bodies.get(entity)?));
};

/// Takes the bodies of entities that are gone, `World.flush`'s own slice.
pub const Bodies.detach := fn(
    bodies: *mut Bodies($Entity, $Layer),
    gone: Slice(*handle.Handle(Entity)),
    site: meta.Location = meta.caller(),
) {
    for entity in gone {
        if let .some(body) := bodies.get(*entity) {
            bodies.physics.remove(body, site);
        }
    }
};

/// Hands every body its entity's place, steps, and hands the entities theirs back. An entity the program wrote since is
/// put where it was written, or swept there when its body is kinematic. A place that is not finite is refused, and the
/// body goes on from where it was.
pub const Bodies.step := fn(
    bodies: *mut Bodies($Entity, $Layer),
    world: *mut entities.World(Entity),
    seconds: f32,
) -> Slice(*Hit) {
    let physics := bodies.physics;
    @trace("physics.push") {
        for (id, body) in physics.bodies() {
            if let .some(entity) := bodies.entity_of(id) and let .some(row) := world.find(entity) {
                body.is_lasting = .lasting in *row.at(.status);
                body.is_hanging = hangs_on_lasting(world, entity);
                let (position, rotation) := place_in(row, body.rotation);
                physics.follow(id, position, rotation, seconds);
            }
        }
    }
    let hits := physics.step(seconds);
    @trace("physics.pull") {
        for id in physics.moved() {
            let body := physics[*id];
            // One still on its way is where the program said, a step early.
            if body.is_driven {
                continue;
            }
            if let .some(entity) := bodies.entity_of(*id) and let .some(row) := world.find(entity) {
                place_write(row, body);
            }
        }
    }
    return hits;
};

/// The entity whose place this body's is. Not the owner of a hitbox, which stands where a bone does.
const Bodies.entity_of := fn(bodies: *Bodies($Entity, $Layer), body: BodyId) -> ?handle.Handle(Entity) {
    let entity := bodies.physics.owner(body)?;
    let own := bodies.get(entity)?;
    return if own == body { .some(entity) } else { .none };
};

// A `rewind.Kept` as its world is.
pub const Bodies.Copy := Image;

pub const Bodies.copy_create := fn(
    bodies: *Bodies($Entity, $Layer),
    memory: *mut arena.Arena,
) -> Result(Image, error.Error) {
    return bodies.physics.copy_create(memory);
};

pub const Bodies.copy_destroy := fn(copy: *mut Image) {
    copy.destroy();
};

pub const Bodies.copy_take := fn(bodies: *mut Bodies($Entity, $Layer), copy: *mut Image) -> Result(void, error.Error) {
    return bodies.physics.copy_take(copy);
};

pub const Bodies.copy_ready := fn(bodies: *mut Bodies($Entity, $Layer), copy: *Image) -> Result(void, error.Error) {
    return bodies.physics.copy_ready(copy);
};

pub const Bodies.copy_restore := fn(bodies: *mut Bodies($Entity, $Layer), copy: *Image) {
    bodies.physics.copy_restore(copy);
};

pub const Bodies.digest := fn(bodies: *Bodies($Entity, $Layer)) -> u64 {
    return bodies.physics.digest();
};

const hangs_on_lasting := fn(world: *mut entities.World($Entity), entity: handle.Handle(Entity)) -> b8 {
    let mut above := world.parent(entity);
    while let .some(parent) := above limit none {
        if .lasting in *world[parent].at(.status) {
            return true;
        }
        above = world.parent(parent);
    }
    return false;
};

/// An entity's place as the solver has it. In the plane its `z` is the program's own, a depth to draw at. An entity
/// without a `rotation` says nothing about its turn, which is `turned` then.
const place_in := fn(row: entities.Row(*mut entities.World($Entity)), turned: Rotation) -> (Coordinates, Rotation) {
    let transform := row.transform();
    let is_turning := meta.fields_named(Entity, "rotation", math.Quaternion).count > 0;
    let rotation := if is_turning { solver.rotation_narrowed(transform.rotation) } else { turned };
    return (solver.narrowed(transform.position), rotation);
};

const place_write := fn(row: entities.Row(*mut entities.World($Entity)), body: *Body) {
    let position := row.at(.position);
    let place := solver.widened(body.position);
    *position = if solver.IS_PLANAR { f32x3.{ place.x, place.y, position.z } } else { place };
    unroll for rotation in meta.fields_named(Entity, "rotation", math.Quaternion) {
        *row.at(rotation) = solver.rotation_widened(body.rotation);
    }
};

// HELPERS

/// In the solver's metres, where a number that was finite in world units need not be.
const are_finite := fn(coordinates: Coordinates, units: f32) -> b8 {
    return math.is_finite(solver.widened(coordinates) / units);
};

const layer_bits := fn(layers: $Set) -> u64 {
    let mut bits: u64 = 0;
    for layer in layers {
        bits |= 1 << meta.enum_value(layer);
    }
    return bits;
};
