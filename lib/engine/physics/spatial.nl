//! Space, over Box3D: what `physics.spatial` is made of. `planar` states the same names over Box2D, and
//! `engine/physics/world` is written once over both. The first part says what the library's functions are called there;
//! the rest is where the two really differ.
scope spatial;

const arena := scope "std/arena";
const box3d := scope "box3d";
const c := scope "std/c";
const convert := scope "std/convert";
const hash := scope "std/hash";
const iter := scope "std/iter";
const math := scope "std/math";
const meta := scope "std/meta";
const raw := scope "std/os/raw";
const terms := scope "engine/physics/terms";
const value := scope "engine/world/value";
const water := scope "engine/physics/water";
const wiring := scope "engine/physics/wiring";

pub const IS_PLANAR := false;
pub const NAME := "spatial physics";

pub const UNITS_PER_METER: f32 = 1.0;
/// Metres per second squared. `y` is up.
pub const GRAVITY: Coordinates = .{ 0, -9.81, 0 };
pub const DOWN: Coordinates = .{ 0, -1, 0 };
pub const DENSITY: f32 = 1000.0;
/// What a cubic metre of this world holds of a cubic metre's density: all of it.
pub const DENSITY_SHARE: f32 = 1.0;
/// The power of the scale between a body's volume in world units and in cubic metres.
pub const DIMENSIONS: u64 = 3;

pub const Coordinates := f32x3;
pub const Rotation := math.Quaternion;
/// Radians per second about each axis of the world.
pub const Spin := f32x3;
pub const Plan := terms.Plan(Shape, Coordinates, Rotation, Spin);
pub const JointOptions := terms.JointOptions(Coordinates);

pub const UNTURNED := math.Quaternion.identity;
pub const UNSPUN: Spin = .{};

/// A body made here has one; the solver's own functions may give it more.
pub const SHAPES_MAX: u64 = 4;

pub const Shape := union {
    /// By its full size.
    box: Coordinates;
    ball: struct { radius: f32; };
    /// Upright; `length` is between the centres of its caps.
    capsule: struct { radius: f32; length: f32; };
    /// A level of triangles, solid from the side they are wound counterclockwise on, on a static body. Read when the
    /// body is made, not kept, and so is `ground`.
    mesh: struct { vertices: Slice(*Coordinates); indices: Slice(*u32); };
    /// Heights on a grid that starts at the body, on a static body.
    ground: Ground;
};

pub const Ground := struct {
    /// A row along `x` after another along `z`.
    heights: Slice(*f32);
    /// Points along `x`, and along `z`.
    columns: u64;
    rows: u64;
    /// The distance between two, along `x` and along `z`.
    cell: f32x2;
};

// WHAT BOX3D CALLS IT

pub const WorldId := box3d.b3WorldId;
pub const BodyId := box3d.b3BodyId;
pub const ShapeId := box3d.b3ShapeId;
pub const JointId := box3d.b3JointId;
pub const ContactData := box3d.b3ContactData;

pub const world_destroy := box3d.b3DestroyWorld;
pub const world_step := box3d.b3World_Step;
pub const gravity_set := box3d.b3World_SetGravity;
pub const hit_speed_set := box3d.b3World_SetHitEventThreshold;
pub const speed_max := box3d.b3World_GetMaximumLinearSpeed;
pub const recycling := box3d.b3World_GetContactRecycleDistance;
pub const recycling_set := box3d.b3World_SetContactRecycleDistance;
pub const bodies_awake := box3d.b3World_GetAwakeBodyCount;
pub const body_events := box3d.b3World_GetBodyEvents;
pub const contact_events := box3d.b3World_GetContactEvents;
pub const sensor_events := box3d.b3World_GetSensorEvents;
pub const solver_counters := box3d.b3World_GetCounters;
pub const solver_profile := box3d.b3World_GetProfile;

pub const body_is_valid := box3d.b3Body_IsValid;
pub const body_position := box3d.b3Body_GetPosition;
pub const body_rotation := box3d.b3Body_GetRotation;
pub const body_place_set := box3d.b3Body_SetTransform;
pub const body_velocity := box3d.b3Body_GetLinearVelocity;
pub const body_velocity_set := box3d.b3Body_SetLinearVelocity;
pub const body_spin := box3d.b3Body_GetAngularVelocity;
pub const body_spin_set := box3d.b3Body_SetAngularVelocity;
pub const body_force := box3d.b3Body_ApplyForce;
pub const body_force_centre := box3d.b3Body_ApplyForceToCenter;
pub const body_impulse_centre := box3d.b3Body_ApplyLinearImpulseToCenter;
pub const body_impulse := box3d.b3Body_ApplyLinearImpulse;
pub const body_spin_impulse := box3d.b3Body_ApplyAngularImpulse;
pub const body_mass := box3d.b3Body_GetMass;
pub const body_is_awake := box3d.b3Body_IsAwake;
pub const body_awake_set := box3d.b3Body_SetAwake;
pub const body_shapes := box3d.b3Body_GetShapes;
pub const body_contacts := box3d.b3Body_GetContactData;
pub const body_contacts_room := box3d.b3Body_GetContactCapacity;
pub const body_point_velocity := box3d.b3Body_GetWorldPointVelocity;
pub const body_linear_damping := box3d.b3Body_GetLinearDamping;
pub const body_angular_damping := box3d.b3Body_GetAngularDamping;
pub const body_is_bullet := box3d.b3Body_IsBullet;
pub const body_can_sleep := box3d.b3Body_IsSleepEnabled;
pub const body_locks := box3d.b3Body_GetMotionLocks;

pub const shape_is_valid := box3d.b3Shape_IsValid;
pub const shape_body := box3d.b3Shape_GetBody;
pub const shape_friction_set := box3d.b3Shape_SetFriction;
pub const shape_presolve_set := box3d.b3Shape_EnablePreSolveEvents;
pub const shape_restitution_set := box3d.b3Shape_SetRestitution;
pub const shape_density_set := box3d.b3Shape_SetDensity;

pub const joint_is_valid := box3d.b3Joint_IsValid;
pub const joint_force := box3d.b3Joint_GetConstraintForce;
pub const joint_torque := box3d.b3Joint_GetConstraintTorque;

// UNITS

pub const metres := fn(vector: Coordinates, units: f32) -> box3d.b3Vec3 {
    return native(vector / units);
};

const native := fn(vector: Coordinates) -> box3d.b3Vec3 {
    return .{ x = vector.x, y = vector.y, z = vector.z };
};

pub const world_units := fn(vector: box3d.b3Vec3, units: f32) -> Coordinates {
    return direction(vector) * units;
};

pub const direction := fn(vector: box3d.b3Vec3) -> Coordinates {
    return .{ vector.x, vector.y, vector.z };
};

pub const spin_native := fn(spin: Spin) -> box3d.b3Vec3 {
    return native(spin);
};

pub const spin_world := fn(spin: box3d.b3Vec3) -> Spin {
    return direction(spin);
};

/// How much of an impulse on the spin is the scale: it is a mass times an area.
pub const spin_impulse_native := fn(impulse: Spin, units: f32) -> box3d.b3Vec3 {
    return native(impulse / (units * units));
};

/// Box3D takes unit rotations only.
pub const rotation_native := fn(rotation: Rotation) -> box3d.b3Quat {
    let lanes := rotation.normalize().lanes;
    return .{ v = .{ x = lanes.x, y = lanes.y, z = lanes.z }, s = lanes.w };
};

pub const rotation_world := fn(rotation: box3d.b3Quat) -> Rotation {
    return .{ lanes = .{ rotation.v.x, rotation.v.y, rotation.v.z, rotation.s } };
};

/// Whether it is a turn at all: four zeros are none.
pub const is_rotation_finite := fn(rotation: Rotation) -> b8 {
    return math.is_finite(rotation.lanes) and math.normalize_or(rotation.lanes, .{}) != f32x4.{};
};

/// The cosine of half the turn between two rotations, 1 where they are one.
pub const half_turn_cosine := fn(from: Rotation, to: Rotation) -> f32 {
    return math.abs(math.dot(from.normalize().lanes, to.normalize().lanes));
};

/// Whether two rotations are the same but for `slack` of a turn's sine and cosine. `q` and `-q` are one.
pub const is_rotation_near := fn(left: Rotation, right: Rotation, slack: f32) -> b8 {
    let sign: f32 = if math.dot(left.lanes, right.lanes) < 0.0 { -1.0 } else { 1.0 };
    let apart := math.abs(left.lanes - right.lanes * sign);
    return math.max(math.max(apart.x, apart.y), math.max(apart.z, apart.w)) <= slack;
};

/// In space, for what is written once for both.
pub const widened := fn(vector: Coordinates) -> f32x3 {
    return vector;
};

pub const narrowed := fn(vector: f32x3) -> Coordinates {
    return vector;
};

pub const rotation_widened := fn(rotation: Rotation) -> math.Quaternion {
    return rotation;
};

pub const rotation_narrowed := fn(rotation: math.Quaternion) -> Rotation {
    return rotation;
};

/// A body's own axes in the world, one a column.
pub const axes := fn(rotation: box3d.b3Quat) -> f32x3x3 {
    return rotation_world(rotation).to_matrix();
};

pub const outline := fn(shape: Shape) -> ?water.Outline {
    return switch shape {
        case .box(size): { .some(.box(size)) };
        case .ball(ball): { .some(.ball(.{ radius = ball.radius })) };
        case .capsule(capsule): { .some(.capsule(.{ radius = capsule.radius, length = capsule.length })) };
        case .mesh(_), .ground(_): { .none };
    };
};

/// Whether a body of that outline can be passed from one side, `through`. A mesh and a ground have none.
pub const may_pass := fn(found: ?water.Outline) -> b8 {
    return found is .some(_);
};

// THE WORLD

pub const WorldPlan := struct {
    /// Both in metres.
    gravity: Coordinates;
    hit_speed: f32;
    workers: u32;
    stage: *mut wiring.Stage;
};

/// `.none` when the process has as many worlds as Box3D was built for.
pub const world_create := fn(plan: WorldPlan) -> ?WorldId {
    let mut definition := box3d.b3DefaultWorldDef();
    definition.gravity = metres(plan.gravity, 1.0);
    definition.hitEventThreshold = plan.hit_speed;
    // The callbacks stand in for Box3D's own threads, which no simulation could order.
    definition.workerCount = plan.workers;
    definition.enqueueTask = .some(c.callback(task_begin, &plan.stage.stepper));
    definition.finishTask = .some(c.callback(task_end, &plan.stage.stepper));
    let world := box3d.b3CreateWorld(&definition);
    if not box3d.b3World_IsValid(world) {
        return .none;
    }
    box3d.b3World_SetPreSolveCallback(world, .some(c.callback(contact_solve, &plan.stage.context)), .none);
    return .some(world);
};

@c_export("nya_physics_spatial_task_begin")
const task_begin := fn(run: c_fn(fn(argument: ?*mut u8)), argument: ?*mut u8, _: ?*mut u8, _: *u8) -> ?*mut u8 {
    if let .some(stage) := context.physics.stage {
        return stage.task_begin(run, argument);
    }
    run(argument);
    return .none;
};

@c_export("nya_physics_spatial_task_end")
const task_end := fn(task: ?*mut u8, _: ?*mut u8) {
    if let .some(stage) := context.physics.stage {
        stage.task_end(task);
    }
};

/// Box3D asks before it solves a contact of a dynamic body and before a fast one stops at it, on any worker.
@c_export("nya_physics_spatial_contact_solve")
const contact_solve := fn(
    first: box3d.b3ShapeId,
    second: box3d.b3ShapeId,
    _: box3d.b3Vec3,
    normal: box3d.b3Vec3,
    _: ?*mut u8,
) -> b8 {
    return contact_holds(first, second, normal);
};

const contact_holds := fn(first: box3d.b3ShapeId, second: box3d.b3ShapeId, normal: box3d.b3Vec3) -> b8 {
    let body := box3d.b3Shape_GetBody(first);
    let other := box3d.b3Shape_GetBody(second);
    let passage := wiring.passage_of(body_index(body));
    let other_passage := wiring.passage_of(body_index(other));
    let toward := widened(direction(normal));
    return passage.holds(&other_passage, widened(direction(box3d.b3Body_GetLinearVelocity(other))), toward)
        and other_passage.holds(&passage, widened(direction(box3d.b3Body_GetLinearVelocity(body))), -toward);
};

/// From 0. Box3D fills its lowest free index first, so a table over it stays dense.
pub const body_index := fn(body: BodyId) -> u64 {
    return convert.exact(u64, body.index1) - 1;
};

// BODIES

/// What of a shape has to outlive its making: Box3D reads a mesh and a ground where they are.
pub const Geometry := struct {
    mesh: ?*mut box3d.b3MeshData = .none;
    ground: ?*mut box3d.b3HeightFieldData = .none;
};

pub const body_create := fn(
    world: WorldId,
    plan: *Plan,
    units: f32,
) -> Result(struct { id: BodyId; geometry: Geometry; }, union { refused: terms.Refusal; }) {
    let mut definition := box3d.b3DefaultBodyDef();
    definition.type = kind_native(plan.kind);
    definition.position = metres(plan.position, units);
    definition.rotation = rotation_native(plan.rotation);
    definition.linearVelocity = metres(plan.velocity, units);
    definition.angularVelocity = native(plan.spin);
    definition.linearDamping = plan.linear_damping;
    definition.angularDamping = plan.angular_damping;
    definition.gravityScale = plan.gravity_scale;
    definition.isBullet = plan.is_bullet;
    definition.enableSleep = not plan.is_sleepless;
    definition.motionLocks.angularX = plan.is_upright;
    definition.motionLocks.angularY = plan.is_upright;
    definition.motionLocks.angularZ = plan.is_upright;
    definition.name = .some(plan.name);
    let id := box3d.b3CreateBody(world, &definition);
    if not box3d.b3Body_IsValid(id) {
        return .error(.refused(.solver_refused));
    }
    defer(.error) box3d.b3DestroyBody(id);
    let geometry := shape_create(id, plan, units)!;
    return .value(.{ id, geometry });
};

const shape_check := fn(shape: ShapeId) -> Result(void, union { refused: terms.Refusal; }) {
    if not box3d.b3Shape_IsValid(shape) {
        return .error(.refused(.solver_refused));
    }
};

const shape_create := fn(body: BodyId, plan: *Plan, units: f32) -> Result(Geometry, union { refused: terms.Refusal; }) {
    let mut definition := box3d.b3DefaultShapeDef();
    definition.name = .some(plan.name);
    definition.density = plan.surface.density;
    definition.baseMaterial.friction = plan.surface.friction;
    definition.baseMaterial.restitution = plan.surface.restitution;
    definition.filter.categoryBits = plan.layers;
    definition.filter.maskBits = plan.meets;
    definition.isSensor = plan.is_sensor;
    // On every shape, since a sensor hears only of those that have it on too.
    definition.enableSensorEvents = true;
    definition.enableContactEvents = true;
    definition.enableHitEvents = not plan.is_quiet;
    // Only where the body may be passed from one side, which a contact is asked about by `contact_solve`. A contact keeps
    // what its shapes had when it began, so `World` makes the contacts of a body anew where it changes that.
    definition.enablePreSolveEvents = plan.is_passable;
    switch plan.shape {
        case .box(size): {
            let sides := size / units;
            if not (terms.is_size(sides.x) and terms.is_size(sides.y) and terms.is_size(sides.z)) {
                return .error(.refused(.size_out_of_bounds));
            }
            let half := size * (0.5 / units);
            // The shape copies it, with the arrays that hang off `base`.
            let box := box3d.b3MakeBoxHull(half.x, half.y, half.z);
            shape_check(box3d.b3CreateHullShape(body, &definition, &box.base))!;
        };
        case .ball(ball): {
            if not terms.is_size(ball.radius * 2.0 / units) {
                return .error(.refused(.size_out_of_bounds));
            }
            let sphere: box3d.b3Sphere = .{ center = native(.{}), radius = ball.radius / units };
            shape_check(box3d.b3CreateSphereShape(body, &definition, &sphere))!;
        };
        case .capsule(capsule): {
            let thickness := capsule.radius * 2.0 / units;
            let length := capsule.length / units;
            if not (terms.is_size(thickness) and terms.is_size(length) and terms.is_size(length + thickness)) {
                return .error(.refused(.size_out_of_bounds));
            }
            let half: Coordinates = .{ 0.0, capsule.length * 0.5 / units, 0.0 };
            let upright: box3d.b3Capsule = .{
                center1 = native(-half),
                center2 = native(half),
                radius = capsule.radius / units,
            };
            shape_check(box3d.b3CreateCapsuleShape(body, &definition, &upright))!;
        };
        case .mesh(mesh): {
            if plan.kind != .static {
                return .error(.refused(.needs_static));
            }
            let made := mesh_create(mesh.vertices, mesh.indices, units)!;
            defer(.error) box3d.b3DestroyMesh(made);
            shape_check(box3d.b3CreateMeshShape(body, &definition, made, native(.{ 1, 1, 1 })))!;
            return .value(.{ mesh = .some(made) });
        };
        case .ground(ground): {
            if plan.kind != .static {
                return .error(.refused(.needs_static));
            }
            let made := ground_create(ground, units)!;
            defer(.error) box3d.b3DestroyHeightField(made);
            shape_check(box3d.b3CreateHeightFieldShape(body, &definition, made))!;
            return .value(.{ ground = .some(made) });
        };
    }
    return .value(.{});
};

/// Box3D counts in 32 bits with a sign.
const POINTS_MAX: u64 = 0x7FFFFFFF;

const mesh_create := fn(
    vertices: Slice(*Coordinates),
    indices: Slice(*u32),
    units: f32,
) -> Result(*mut box3d.b3MeshData, union { refused: terms.Refusal; }) {
    if vertices.count < 3 or indices.count < 3 or math.max(vertices.count, indices.count) > POINTS_MAX {
        return .error(.refused(.points_out_of_bounds));
    }
    if indices.count % 3 != 0 {
        return .error(.refused(.triangles_broken));
    }
    let memory := arena.scratch(context.allocator);
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    // Each is written whole before the call that reads it, and an early return leaves the call out.
    let points := memory.push_uninitialized(box3d.b3Vec3, vertices.count).or_error(.refused(.solver_refused))!;
    for (index, vertex) in vertices |> iter.enumerate() {
        if not math.is_finite(*vertex) {
            return .error(.refused(.number_out_of_bounds));
        }
        if not terms.is_near(*vertex / units) {
            return .error(.refused(.size_out_of_bounds));
        }
        points[index] = metres(*vertex, units);
    }
    let corners := memory.push_uninitialized(s32, indices.count).or_error(.refused(.solver_refused))!;
    for (index, corner) in indices |> iter.enumerate() {
        if u64.(*corner) >= vertices.count {
            return .error(.refused(.triangles_broken));
        }
        corners[index] = convert.exact(s32, *corner);
    }
    let mut definition := meta.zero(box3d.b3MeshDef);
    definition.vertices = .some(points.start);
    definition.indices = .some(corners.start);
    definition.vertexCount = c_int.(convert.exact(s32, vertices.count));
    definition.triangleCount = c_int.(convert.exact(s32, indices.count / 3));
    // Far quicker to build than by surface area, and no slower to ask.
    definition.useMedianSplit = true;
    let mut flat: s32[8] = .{};
    return box3d.b3CreateMesh(&definition, &mut flat[0], 8).or_error(.refused(.solver_refused));
};

/// Below this a ground is level, and is given this much of a range, which its heights are divided by.
const RANGE_MIN: f32 = 1e-4;

const ground_create := fn(
    ground: Ground,
    units: f32,
) -> Result(*mut box3d.b3HeightFieldData, union { refused: terms.Refusal; }) {
    let count := ground.heights.count;
    let has_sides := ground.columns >= 2 and ground.rows >= 2 and count <= POINTS_MAX;
    // Divided, since the product of two numbers from a file may not fit.
    if not has_sides or count % ground.columns != 0 or count / ground.columns != ground.rows {
        return .error(.refused(.points_out_of_bounds));
    }
    let cell := ground.cell / units;
    let corner: f32x3 = .{
        cell.x * convert.exact(f32, ground.columns - 1),
        0.0,
        cell.y * convert.exact(f32, ground.rows - 1),
    };
    if not terms.is_size(cell.x) or not terms.is_size(cell.y) or not terms.is_near(corner) {
        return .error(.refused(.size_out_of_bounds));
    }
    let memory := arena.scratch(context.allocator);
    let mark := memory.scope_begin();
    defer memory.scope_end(mark);
    let heights := memory.push_uninitialized(f32, ground.heights.count).or_error(.refused(.solver_refused))!;
    let mut lowest := ground.heights[0] / units;
    let mut highest := lowest;
    for (index, height) in ground.heights |> iter.enumerate() {
        if not math.is_finite(*height) {
            return .error(.refused(.number_out_of_bounds));
        }
        heights[index] = *height / units;
        if not terms.is_near(.{ 0.0, heights[index], 0.0 }) {
            return .error(.refused(.size_out_of_bounds));
        }
        lowest = math.min(lowest, heights[index]);
        highest = math.max(highest, heights[index]);
    }
    if highest - lowest < RANGE_MIN {
        highest = lowest + RANGE_MIN;
    }
    let mut definition := meta.zero(box3d.b3HeightFieldDef);
    definition.heights = .some(heights.start);
    definition.scale = .{ x = ground.cell.x / units, y = 1.0, z = ground.cell.y / units };
    definition.countX = c_int.(convert.exact(s32, ground.columns));
    definition.countZ = c_int.(convert.exact(s32, ground.rows));
    // Box3D keeps a height in 16 bits of this range, so the range is the data's own.
    definition.globalMinimumHeight = lowest;
    definition.globalMaximumHeight = highest;
    return box3d.b3CreateHeightField(&definition).or_error(.refused(.solver_refused));
};

/// The shapes go first, since they read the geometry.
pub const body_destroy := fn(body: BodyId, geometry: Geometry) {
    box3d.b3DestroyBody(body);
    if let .some(mesh) := geometry.mesh {
        box3d.b3DestroyMesh(mesh);
    }
    if let .some(ground) := geometry.ground {
        box3d.b3DestroyHeightField(ground);
    }
};

const kind_native := fn(kind: terms.Kind) -> box3d.b3BodyType {
    return switch kind {
        case .static: { box3d.b3_staticBody };
        case .kinematic: { box3d.b3_kinematicBody };
        case .dynamic: { box3d.b3_dynamicBody };
    };
};

pub const body_kind_set := fn(body: BodyId, kind: terms.Kind) {
    box3d.b3Body_SetType(body, kind_native(kind));
};

/// Sends a body to where it shall be at the end of the next step.
pub const body_drive := fn(body: BodyId, position: Coordinates, rotation: Rotation, seconds: f32, units: f32) {
    let target: box3d.b3Transform = .{ p = metres(position, units), q = rotation_native(rotation) };
    box3d.b3Body_SetTargetTransform(body, target, seconds, true);
};

pub const shape_filter_set := fn(shape: ShapeId, layers: u64, meets: u64) {
    let mut filter := box3d.b3Shape_GetFilter(shape);
    filter.categoryBits = layers;
    filter.maskBits = meets;
    box3d.b3Shape_SetFilter(shape, filter, true);
};

/// Whether the contact stands on something below: a normal of it, turned by `sign` to point from the body to what it
/// touches, points at least `least` along `down`. A mesh or a ground gives a normal for each triangle met.
pub const contact_is_ground := fn(contact: *ContactData, sign: f32, down: Coordinates, least: f32) -> b8 {
    let .some(manifolds) := contact.manifolds else {
        return false;
    };
    for index in 0 .. convert.exact(u64, s32.(contact.manifoldCount)) {
        let manifold := meta.element(manifolds, index);
        if manifold.pointCount > 0 and math.dot(direction(manifold.normal), down) * sign >= least {
            return true;
        }
    }
    return false;
};

/// What a step begins its solving with: the impulses of the last one.
pub const contact_digest := fn(contact: *ContactData, hasher: *mut hash.Hasher) {
    let .some(manifolds) := contact.manifolds else {
        return;
    };
    for place in 0 .. convert.exact(u64, s32.(contact.manifoldCount)) {
        let manifold := meta.element(manifolds, place);
        let whole := (
            direction(manifold.normal),
            manifold.twistImpulse,
            direction(manifold.frictionImpulse),
            direction(manifold.rollingImpulse),
            s32.(manifold.pointCount),
        );
        value.digest(hasher, &whole);
        for index in 0 .. convert.exact(u64, s32.(manifold.pointCount)) {
            let point := &manifold.points[index];
            let told := (point.featureId, s32.(point.triangleIndex), point.normalImpulse, point.separation);
            value.digest(hasher, &told);
        }
    }
};

// QUERIES

pub const Struck := struct {
    body: BodyId;
    point: Coordinates;
    normal: Coordinates;
    fraction: f32;
};

pub const ray_closest := fn(
    world: WorldId,
    origin: Coordinates,
    reach: Coordinates,
    meets: u64,
    units: f32,
) -> ?Struck {
    let mut filter := box3d.b3DefaultQueryFilter();
    filter.categoryBits = u64.maximum;
    filter.maskBits = meets;
    let result := box3d.b3World_CastRayClosest(world, metres(origin, units), metres(reach, units), filter);
    if not box3d.b3Shape_IsValid(result.shapeId) {
        return .none;
    }
    return .some(
        .{
            body = box3d.b3Shape_GetBody(result.shapeId),
            point = world_units(result.point, units),
            normal = direction(result.normal),
            fraction = result.fraction,
        },
    );
};

/// The solver's index of a body with a shape over `point`.
pub const point_met := fn(world: WorldId, point: Coordinates, meets: u64, units: f32) -> ?u64 {
    let mut filter := box3d.b3DefaultQueryFilter();
    filter.categoryBits = u64.maximum;
    filter.maskBits = meets;
    let mut query: wiring.Query = .{ point = widened(point / units) };
    let at := metres(point, units);
    let probe: box3d.b3ShapeProxy = .{ points = &at, count = 1, radius = 0.0 };
    with context.physics = .{ query = .some(&mut query) } {
        _ = box3d.b3World_OverlapShape(world, native(.{}), &probe, filter, c.callback(shape_met, context), .none);
    }
    return query.body;
};

/// Box3D has measured the shape against the point already. False ends the search.
@c_export("nya_physics_spatial_shape_met")
const shape_met := fn(shape: box3d.b3ShapeId, _: ?*mut u8) -> b8 {
    if let .some(query) := context.physics.query {
        query.body = .some(body_index(box3d.b3Shape_GetBody(shape)));
    }
    return false;
};

// JOINTS

pub const joint_create := fn(
    world: WorldId,
    body: BodyId,
    other: BodyId,
    options: *JointOptions,
    units: f32,
) -> Result(JointId, union { refused: terms.Refusal; }) {
    // A hinge turns about the frame's z, a slider moves along its x and a ball's cone opens on its z.
    let way := math.normalize_or(options.axis, .{});
    let has_axis := way != Coordinates.{};
    if not has_axis and (options.kind == .hinge or options.kind == .slider) {
        return .error(.refused(.needs_axis));
    }
    let own: Coordinates = if options.kind == .slider { .{ 1, 0, 0 } } else { .{ 0, 0, 1 } };
    let frame := if has_axis { math.Quaternion.between(own, way) } else { UNTURNED };
    let anchor_other := if options.kind == .distance { options.anchor_other } else { options.anchor };
    let mut base := box3d.b3DefaultRevoluteJointDef().base;
    base.bodyIdA = body;
    base.bodyIdB = other;
    base.localFrameA = frame_in(body, options.anchor, frame, units);
    base.localFrameB = frame_in(other, anchor_other, frame, units);
    base.collideConnected = options.is_colliding;

    let is_sprung := options.spring_hertz > 0.0;
    let is_driven := options.motor_strength > 0.0;
    switch options.kind {
        case .hinge: {
            let mut definition := box3d.b3DefaultRevoluteJointDef();
            definition.base = base;
            definition.enableSpring = is_sprung;
            definition.hertz = options.spring_hertz;
            definition.dampingRatio = options.spring_damping;
            definition.enableLimit = options.is_limited;
            definition.lowerAngle = options.lower;
            definition.upperAngle = options.upper;
            definition.enableMotor = is_driven;
            definition.motorSpeed = options.motor_speed;
            definition.maxMotorTorque = options.motor_strength;
            return box3d.b3CreateRevoluteJoint(world, &definition);
        };
        case .slider: {
            let mut definition := box3d.b3DefaultPrismaticJointDef();
            definition.base = base;
            definition.enableSpring = is_sprung;
            definition.hertz = options.spring_hertz;
            definition.dampingRatio = options.spring_damping;
            definition.enableLimit = options.is_limited;
            definition.lowerTranslation = options.lower / units;
            definition.upperTranslation = options.upper / units;
            definition.enableMotor = is_driven;
            definition.motorSpeed = options.motor_speed / units;
            definition.maxMotorForce = options.motor_strength;
            return box3d.b3CreatePrismaticJoint(world, &definition);
        };
        case .distance: {
            let mut definition := box3d.b3DefaultDistanceJointDef();
            definition.base = base;
            definition.length = math.distance(options.anchor, options.anchor_other) / units;
            definition.enableSpring = is_sprung;
            definition.hertz = options.spring_hertz;
            definition.dampingRatio = options.spring_damping;
            definition.enableLimit = options.is_limited;
            definition.minLength = options.lower / units;
            definition.maxLength = options.upper / units;
            return box3d.b3CreateDistanceJoint(world, &definition);
        };
        case .weld: {
            let mut definition := box3d.b3DefaultWeldJointDef();
            definition.base = base;
            definition.linearHertz = options.spring_hertz;
            definition.angularHertz = options.spring_hertz;
            definition.linearDampingRatio = options.spring_damping;
            definition.angularDampingRatio = options.spring_damping;
            return box3d.b3CreateWeldJoint(world, &definition);
        };
        case .ball: {
            let mut definition := box3d.b3DefaultSphericalJointDef();
            definition.base = base;
            definition.enableSpring = is_sprung;
            definition.hertz = options.spring_hertz;
            definition.dampingRatio = options.spring_damping;
            definition.enableConeLimit = options.is_limited;
            definition.coneAngle = options.upper;
            return box3d.b3CreateSphericalJoint(world, &definition);
        };
    }
};

/// A frame of the world as `body` sees it.
const frame_in := fn(body: BodyId, anchor: Coordinates, frame: Rotation, units: f32) -> box3d.b3Transform {
    let turned := rotation_world(box3d.b3Body_GetRotation(body));
    return .{
        p = box3d.b3Body_GetLocalPoint(body, metres(anchor, units)),
        q = rotation_native(turned.conjugate() * frame),
    };
};

/// Wakes what it held.
pub const joint_destroy := fn(joint: JointId) {
    box3d.b3DestroyJoint(joint, true);
};

// STATE

/// Box3D's public headers offer no image of a world, so the world is copied byte for byte, as nyangine does: its memory
/// is one arena, and beside it stands only the world's place in Box3D's own table. The bytes are good in the process
/// that wrote them.
pub const Image := struct {
    solver: arena.Snapshot;
    entry: Slice(*mut u8);
};

/// Where Box3D keeps what an image holds. Empty for a world that is made without one.
pub const Kept := struct {
    solver: ?*mut wiring.SolverMemory = .none;
    entry: Slice(*mut u8) = .{};
};

/// Gives Box3D `rewind_bytes` of memory of its own, which it takes for the whole process. So no other world may live
/// yet, and none may be made while this one lives: it would stand in memory that goes when this one does.
pub const kept_create := fn(
    rewind_bytes: u64,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(Kept, terms.Saving) {
    if rewind_bytes == 0 {
        return if has_kept_world() { .error(.several_worlds) } else { .value(.{}) };
    }
    if box3d.b3GetWorldCount() > 0 {
        return .error(.several_worlds);
    }
    let solver := wiring.SolverMemory.create(rewind_bytes, memory, site)!;
    box3d.b3SetAllocator(
        .some(c.callback(memory_take, &solver.context)),
        .some(c.callback(memory_give, &solver.context)),
    );
    return .{ solver = .some(solver), entry = .{ start = meta.dangling(*mut u8), count = entry_bytes() } };
};

/// Whether a world made with `rewind_bytes` lives. Box3D does not tell whose allocator it uses, so `kept_world` marks
/// that world by its user data, and as it is made alone it is the first of the table. How often that place was used is
/// part of its id and told by nobody, so each number is tried.
const has_kept_world := fn() -> b8 {
    if box3d.b3GetWorldCount() == 0 {
        return false;
    }
    for generation in 0 .. 65536 {
        let first: WorldId = .{ index1 = 1, generation = convert.exact(u16, generation) };
        if box3d.b3World_IsValid(first) {
            return box3d.b3World_GetUserData(first) is .some(_);
        }
    }
    return false;
};

/// The size of a world in Box3D's table, which it exports no type of: the distance between two made side by side.
const entry_bytes := fn() -> u64 {
    let definition := box3d.b3DefaultWorldDef();
    let first := box3d.b3CreateWorld(&definition);
    defer box3d.b3DestroyWorld(first);
    let second := box3d.b3CreateWorld(&definition);
    defer box3d.b3DestroyWorld(second);
    let from := meta.address(b3GetWorldFromId(first));
    let to := meta.address(b3GetWorldFromId(second));
    meta.check(second.index1 == first.index1 + 1 and to > from, .assert, "Box3D's first two worlds stand apart");
    return to - from;
};

/// Exported by the archive and named in no header.
@c_import(.{ library = "box3d" })
const b3GetWorldFromId: fn(world: box3d.b3WorldId) -> *mut u8;

pub const kept_world := fn(kept: *mut Kept, world: WorldId) {
    if let .some(solver) := kept.solver {
        assert world.index1 == 1;
        kept.entry.start = b3GetWorldFromId(world);
        box3d.b3World_SetUserData(world, .some(raw.typed(u8, solver)));
    }
};

/// Box3D gives no digest of a world, so `World.digest` has only what it reads itself.
pub const world_digest := fn(_: WorldId) -> ?u64 {
    return .none;
};

/// What the solver holds in memory. Box3D's own count is one for the process and stands outside a world's image, so it
/// is wrong from the first `image_restore` on: a kept world tells what its arena uses, and another one that count.
/// After a kept world that was restored, the count stays off by what its restores left, too high or too low down to 0.
pub const bytes_held := fn(kept: *Kept, counters: *box3d.b3Counters) -> u64 {
    return if let .some(solver) := kept.solver {
        solver.memory.used_bytes
    } else {
        convert.saturate(u64, s64.(counters.byteCount))
    };
};

/// After the world is gone.
pub const kept_destroy := fn(kept: *mut Kept, site: meta.Location) {
    if let .some(solver) := kept.solver {
        box3d.b3SetAllocator(.none, .none);
        solver.destroy(site);
        kept.solver = .none;
    }
};

@c_export("nya_physics_spatial_memory_take")
const memory_take := fn(size_bytes: u64, alignment: s32) -> ?*mut u8 {
    let .some(solver) := context.physics.memory else {
        return .none;
    };
    assert alignment <= wiring.ALIGNMENT_MAX;
    return .some(solver.take(size_bytes));
};

@c_export("nya_physics_spatial_memory_give")
const memory_give := fn(freed: ?*mut u8, size_bytes: u64) {
    if let .some(first) := freed and let .some(solver) := context.physics.memory {
        solver.give(first, size_bytes);
    }
};

pub const image_create := fn(kept: *Kept, memory: *mut arena.Arena) -> Result(Image, terms.Saving) {
    let .some(solver) := kept.solver else {
        return .error(.not_kept);
    };
    // Pushed first: a snapshot holds address space that a failure after it would have to give back.
    let entry := memory.push_slice(u8, kept.entry.count)!;
    return .{ solver = arena.Snapshot.create_growing(solver.memory.used_bytes, solver.memory.capacity_bytes)!, entry };
};

pub const image_destroy := fn(image: *mut Image) {
    image.solver.destroy();
};

/// The solver of a world that is alone in its memory.
const Kept.alone := fn(kept: *mut Kept) -> Result(*mut wiring.SolverMemory, terms.Saving) {
    let solver := kept.solver.or_error(.not_kept)!;
    if box3d.b3GetWorldCount() != 1 {
        return .error(.several_worlds);
    }
    return solver;
};

pub const image_take := fn(image: *mut Image, kept: *mut Kept, _: WorldId) -> Result(void, terms.Saving) {
    let solver := kept.alone()!;
    image.solver.take(&solver.memory)!;
    raw.copy(image.entry.start, kept.entry.start, kept.entry.count);
};

/// All that can keep `image_restore` from it. The world is as it was.
pub const image_ready := fn(image: *Image, kept: *mut Kept, _: WorldId) -> Result(void, terms.Saving) {
    let solver := kept.alone()!;
    solver.memory.restore_ready(&image.solver).map_error(terms.not_ready)!;
};

/// Right after an `image_ready` that went well.
pub const image_restore := fn(image: *Image, kept: *mut Kept, _: WorldId) {
    if let .some(solver) := kept.solver {
        solver.memory.restore_readied(&image.solver);
        raw.copy(kept.entry.start, image.entry.start, kept.entry.count);
    }
};

// PICTURE

/// Box3D would call back to build a model of each shape first, so the world gives the shapes from its own bodies.
pub const IS_DRAWING_SHAPES := false;

pub const world_draw := fn(
    world: WorldId,
    picture: terms.Picture,
    from: f32x3,
    to: f32x3,
    drawing: *mut wiring.Drawing,
) {
    let mut asked := box3d.b3DefaultDebugDraw();
    asked.drawingBounds = .{ lowerBound = metres(from, drawing.units), upperBound = metres(to, drawing.units) };
    asked.drawShapes = false;
    asked.drawJoints = picture.joints;
    asked.drawBounds = picture.bounds;
    asked.drawMass = picture.mass;
    asked.drawBodyNames = picture.names;
    asked.drawContacts = picture.contacts;
    asked.drawContactNormals = picture.contact_normals;
    asked.drawContactForces = picture.contact_forces;
    asked.drawIslands = picture.islands;
    with context.physics = .{ drawing = .some(drawing) } {
        asked.DrawSegmentFcn = .some(c.callback(segment_drawn, context));
        asked.DrawTransformFcn = .some(c.callback(axes_drawn, context));
        asked.DrawPointFcn = .some(c.callback(point_drawn, context));
        asked.DrawSphereFcn = .some(c.callback(sphere_drawn, context));
        asked.DrawCapsuleFcn = .some(c.callback(capsule_drawn, context));
        asked.DrawBoundsFcn = .some(c.callback(bounds_drawn, context));
        asked.DrawBoxFcn = .some(c.callback(box_drawn, context));
        asked.DrawStringFcn = .some(c.callback(words_drawn, context));
        box3d.b3World_Draw(world, &mut asked, u64.maximum);
    }
};

/// A point of the solver in the picture.
const seen := fn(point: box3d.b3Vec3) -> f32x3 {
    return world_units(point, wiring.drawing_units());
};

@c_export("nya_physics_spatial_segment_drawn")
const segment_drawn := fn(from: box3d.b3Vec3, to: box3d.b3Vec3, color: box3d.b3HexColor, _: ?*mut u8) {
    wiring.draw(.segment(.{ from = seen(from), to = seen(to), color = wiring.color_of(color) }));
};

@c_export("nya_physics_spatial_axes_drawn")
const axes_drawn := fn(place: box3d.b3Transform, _: ?*mut u8) {
    wiring.draw(.axes(.{ at = seen(place.p), axes = axes(place.q) }));
};

@c_export("nya_physics_spatial_point_drawn")
const point_drawn := fn(at: box3d.b3Vec3, pixels: f32, color: box3d.b3HexColor, _: ?*mut u8) {
    wiring.draw(.point(.{ at = seen(at), pixels, color = wiring.color_of(color) }));
};

@c_export("nya_physics_spatial_sphere_drawn")
const sphere_drawn := fn(centre: box3d.b3Vec3, radius: f32, color: box3d.b3HexColor, _: f32, _: ?*mut u8) {
    wiring.draw(
        .ball(.{ centre = seen(centre), radius = radius * wiring.drawing_units(), color = wiring.color_of(color) }),
    );
};

@c_export("nya_physics_spatial_capsule_drawn")
const capsule_drawn := fn(
    from: box3d.b3Vec3,
    to: box3d.b3Vec3,
    radius: f32,
    color: box3d.b3HexColor,
    _: f32,
    _: ?*mut u8,
) {
    wiring.draw(
        .capsule(
            .{
                from = seen(from),
                to = seen(to),
                radius = radius * wiring.drawing_units(),
                color = wiring.color_of(color),
            },
        ),
    );
};

@c_export("nya_physics_spatial_bounds_drawn")
const bounds_drawn := fn(bounds: box3d.b3AABB, color: box3d.b3HexColor, _: ?*mut u8) {
    let low := seen(bounds.lowerBound);
    let high := seen(bounds.upperBound);
    wiring.draw(
        .box(
            .{
                centre = (low + high) * 0.5,
                axes = math.identity(f32x3x3),
                size = high - low,
                color = wiring.color_of(color),
            },
        ),
    );
};

/// Box3D gives half the size of a box.
@c_export("nya_physics_spatial_box_drawn")
const box_drawn := fn(half: box3d.b3Vec3, place: box3d.b3Transform, color: box3d.b3HexColor, _: ?*mut u8) {
    wiring.draw(
        .box(
            .{ centre = seen(place.p), axes = axes(place.q), size = seen(half) * 2.0, color = wiring.color_of(color) },
        ),
    );
};

@c_export("nya_physics_spatial_words_drawn")
const words_drawn := fn(at: box3d.b3Vec3, words: *u8, color: box3d.b3HexColor, _: ?*mut u8) {
    wiring.draw_words(seen(at), words, wiring.color_of(color));
};

// WORDS

#program.Startup
const words_begin := fn() {
    let words := wiring.words_begin();
    box3d.b3SetLogFcn(.some(c.callback(solver_logged, &words.context)));
    box3d.b3SetAssertFcn(.some(c.callback(solver_asserted, &words.context)));
};

@c_export("nya_physics_spatial_logged")
const solver_logged := fn(words: *u8) {
    wiring.solver_logged(words);
};

@c_export("nya_physics_spatial_asserted")
const solver_asserted := fn(condition: *u8, file: *u8, line: c_int) -> c_int {
    wiring.solver_asserted(condition, file, line);
    return 1;
};
