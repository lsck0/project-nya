//! The plane, over Box2D: what `physics.planar` is made of. `spatial` states the same names over Box3D, and
//! `engine/physics/world` is written once over both. The first part says what the library's functions are called there;
//! the rest is where the two really differ.
scope planar;

const arena := scope "std/arena";
const box2d := scope "box2d";
const c := scope "std/c";
const convert := scope "std/convert";
const hash := scope "std/hash";
const iter := scope "std/iter";
const math := scope "std/math";
const meta := scope "std/meta";
const terms := scope "engine/physics/terms";
const value := scope "engine/world/value";
const water := scope "engine/physics/water";
const wiring := scope "engine/physics/wiring";

pub const IS_PLANAR := true;
pub const NAME := "planar physics";

/// World units, pixels, for a metre. Box2D is tuned for bodies of 0.1 to 10 metres.
pub const UNITS_PER_METER: f32 = 32.0;
/// Metres per second squared. `y` grows downward.
pub const GRAVITY: Coordinates = .{ 0, 9.81 };
pub const DOWN: Coordinates = .{ 0, 1 };
pub const DENSITY: f32 = 1.0;
/// What a square metre of the plane holds of a cubic metre's density.
pub const DENSITY_SHARE: f32 = 0.001;
/// The power of the scale between a body's area in world units and in square metres.
pub const DIMENSIONS: u64 = 2;

pub const Coordinates := f32x2;
/// Radians from `x` toward `y`, so clockwise on the screen.
pub const Rotation := f32;
/// Radians per second.
pub const Spin := f32;
pub const Plan := terms.Plan(Shape, Coordinates, Rotation, Spin);
pub const JointOptions := terms.JointOptions(Coordinates);

pub const UNTURNED: Rotation = 0.0;
pub const UNSPUN: Spin = 0.0;

pub const CHAIN_POINTS_MIN: u64 = 4;
pub const CHAIN_POINTS_MAX: u64 = 1024;
pub const SHAPES_MAX: u64 = CHAIN_POINTS_MAX;

pub const Shape := union {
    /// By its full size.
    box: Coordinates;
    ball: struct { radius: f32; };
    /// Upright; `length` is between the centres of its caps.
    capsule: struct { radius: f32; length: f32; };
    /// The ground as one line, solid from the side to the right of its run, on a static body. Its first and last point
    /// only shape the ends, so a body slides over every joint of it. Read when the body is made, not kept.
    chain: Slice(*Coordinates);
};

// WHAT BOX2D CALLS IT

pub const WorldId := box2d.b2WorldId;
pub const BodyId := box2d.b2BodyId;
pub const ShapeId := box2d.b2ShapeId;
pub const JointId := box2d.b2JointId;
pub const ContactData := box2d.b2ContactData;

pub const world_destroy := box2d.b2DestroyWorld;
pub const world_step := box2d.b2World_Step;
pub const gravity_set := box2d.b2World_SetGravity;
pub const hit_speed_set := box2d.b2World_SetHitEventThreshold;
pub const speed_max := box2d.b2World_GetMaximumLinearSpeed;
pub const recycling := box2d.b2World_GetContactRecycleDistance;
pub const recycling_set := box2d.b2World_SetContactRecycleDistance;
pub const bodies_awake := box2d.b2World_GetAwakeBodyCount;
pub const body_events := box2d.b2World_GetBodyEvents;
pub const contact_events := box2d.b2World_GetContactEvents;
pub const sensor_events := box2d.b2World_GetSensorEvents;
pub const solver_counters := box2d.b2World_GetCounters;
pub const solver_profile := box2d.b2World_GetProfile;

pub const body_is_valid := box2d.b2Body_IsValid;
pub const body_position := box2d.b2Body_GetPosition;
pub const body_rotation := box2d.b2Body_GetRotation;
pub const body_place_set := box2d.b2Body_SetTransform;
pub const body_velocity := box2d.b2Body_GetLinearVelocity;
pub const body_velocity_set := box2d.b2Body_SetLinearVelocity;
pub const body_spin := box2d.b2Body_GetAngularVelocity;
pub const body_spin_set := box2d.b2Body_SetAngularVelocity;
pub const body_force := box2d.b2Body_ApplyForce;
pub const body_force_centre := box2d.b2Body_ApplyForceToCenter;
pub const body_impulse_centre := box2d.b2Body_ApplyLinearImpulseToCenter;
pub const body_impulse := box2d.b2Body_ApplyLinearImpulse;
pub const body_spin_impulse := box2d.b2Body_ApplyAngularImpulse;
pub const body_mass := box2d.b2Body_GetMass;
pub const body_is_awake := box2d.b2Body_IsAwake;
pub const body_awake_set := box2d.b2Body_SetAwake;
pub const body_shapes := box2d.b2Body_GetShapes;
pub const body_contacts := box2d.b2Body_GetContactData;
pub const body_contacts_room := box2d.b2Body_GetContactCapacity;
pub const body_point_velocity := box2d.b2Body_GetWorldPointVelocity;
pub const body_linear_damping := box2d.b2Body_GetLinearDamping;
pub const body_angular_damping := box2d.b2Body_GetAngularDamping;
pub const body_is_bullet := box2d.b2Body_IsBullet;
pub const body_can_sleep := box2d.b2Body_IsSleepEnabled;
pub const body_locks := box2d.b2Body_GetMotionLocks;

pub const shape_is_valid := box2d.b2Shape_IsValid;
pub const shape_body := box2d.b2Shape_GetBody;
pub const shape_friction_set := box2d.b2Shape_SetFriction;
pub const shape_presolve_set := box2d.b2Shape_EnablePreSolveEvents;
pub const shape_restitution_set := box2d.b2Shape_SetRestitution;
pub const shape_density_set := box2d.b2Shape_SetDensity;

pub const joint_is_valid := box2d.b2Joint_IsValid;
pub const joint_force := box2d.b2Joint_GetConstraintForce;
pub const joint_torque := box2d.b2Joint_GetConstraintTorque;

// UNITS

pub const metres := fn(vector: Coordinates, units: f32) -> box2d.b2Vec2 {
    return .{ x = vector.x / units, y = vector.y / units };
};

pub const world_units := fn(vector: box2d.b2Vec2, units: f32) -> Coordinates {
    return Coordinates.{ vector.x, vector.y } * units;
};

pub const direction := fn(vector: box2d.b2Vec2) -> Coordinates {
    return .{ vector.x, vector.y };
};

pub const spin_native := fn(spin: Spin) -> f32 {
    return spin;
};

pub const spin_world := fn(spin: f32) -> Spin {
    return spin;
};

/// How much of an impulse on the spin is the scale: it is a mass times an area.
pub const spin_impulse_native := fn(impulse: Spin, units: f32) -> f32 {
    return impulse / (units * units);
};

pub const rotation_native := fn(rotation: Rotation) -> box2d.b2Rot {
    return .{ c = math.cos(rotation), s = math.sin(rotation) };
};

pub const rotation_world := fn(rotation: box2d.b2Rot) -> Rotation {
    return math.atan2(rotation.s, rotation.c);
};

pub const is_rotation_finite := fn(rotation: Rotation) -> b8 {
    return math.is_finite(rotation);
};

/// The cosine of half the turn between two rotations, 1 where they are one.
pub const half_turn_cosine := fn(from: Rotation, to: Rotation) -> f32 {
    return math.abs(math.cos((to - from) * 0.5));
};

/// Whether two rotations are the same but for `slack` of a turn's sine and cosine.
pub const is_rotation_near := fn(left: Rotation, right: Rotation, slack: f32) -> b8 {
    return math.abs(math.angle_distance(left, right)) <= slack;
};

/// In space, for what is written once for both.
pub const widened := fn(vector: Coordinates) -> f32x3 {
    return .{ vector.x, vector.y, 0.0 };
};

pub const narrowed := fn(vector: f32x3) -> Coordinates {
    return vector.xy;
};

/// As a turn of space, about the axis that points into the screen.
pub const rotation_widened := fn(rotation: Rotation) -> math.Quaternion {
    return math.Quaternion.about(.{ 0, 0, 1 }, rotation);
};

pub const rotation_narrowed := fn(rotation: math.Quaternion) -> Rotation {
    return rotation.to_euler().roll;
};

/// A body's own axes in the world, one a column.
pub const axes := fn(rotation: box2d.b2Rot) -> f32x3x3 {
    return .{ .{ rotation.c, rotation.s, 0 }, .{ -rotation.s, rotation.c, 0 }, .{ 0, 0, 1 } };
};

pub const outline := fn(shape: Shape) -> ?water.Outline {
    return switch shape {
        case .box(size): { .some(.box(.{ size.x, size.y, 0.0 })) };
        case .ball(ball): { .some(.ball(.{ radius = ball.radius })) };
        case .capsule(capsule): { .some(.capsule(.{ radius = capsule.radius, length = capsule.length })) };
        case .chain(_): { .none };
    };
};

/// Whether a body of that outline can be passed from one side, `through`. A chain can, though it has none.
pub const may_pass := fn(_: ?water.Outline) -> b8 {
    return true;
};

// THE WORLD

pub const WorldPlan := struct {
    /// Both in metres.
    gravity: Coordinates;
    hit_speed: f32;
    workers: u32;
    stage: *mut wiring.Stage;
};

/// `.none` when the process has as many worlds as Box2D was built for.
pub const world_create := fn(plan: WorldPlan) -> ?WorldId {
    let mut definition := box2d.b2DefaultWorldDef();
    definition.gravity = metres(plan.gravity, 1.0);
    definition.hitEventThreshold = plan.hit_speed;
    // The callbacks stand in for Box2D's own threads, which no simulation could order.
    definition.workerCount = c_int.(convert.exact(s32, plan.workers));
    definition.enqueueTask = .some(c.callback(task_begin, &plan.stage.stepper));
    definition.finishTask = .some(c.callback(task_end, &plan.stage.stepper));
    let world := box2d.b2CreateWorld(&definition);
    if not box2d.b2World_IsValid(world) {
        return .none;
    }
    box2d.b2World_SetPreSolveCallback(
        world,
        c.callback(contact_solve, &plan.stage.context),
        c.callback(contact_sweep, &plan.stage.context),
        .none,
    );
    return .some(world);
};

@c_export("nya_physics_planar_task_begin")
const task_begin := fn(run: c_fn(fn(argument: ?*mut u8)), argument: ?*mut u8, _: ?*mut u8) -> ?*mut u8 {
    if let .some(stage) := context.physics.stage {
        return stage.task_begin(run, argument);
    }
    run(argument);
    return .none;
};

@c_export("nya_physics_planar_task_end")
const task_end := fn(task: ?*mut u8, _: ?*mut u8) {
    if let .some(stage) := context.physics.stage {
        stage.task_end(task);
    }
};

/// Box2D asks before it solves a contact of a dynamic body, on any worker. It empties the manifold of one to let by.
@c_export("nya_physics_planar_contact_solve")
const contact_solve := fn(
    first: box2d.b2ShapeId,
    second: box2d.b2ShapeId,
    manifold: *mut box2d.b2Manifold,
    _: ?*mut u8,
) {
    if not contact_holds(first, second, manifold.normal) {
        manifold.pointCount = 0;
    }
};

/// The same for a fast body's sweep, or it would stop short of a ledge that it may pass.
@c_export("nya_physics_planar_contact_sweep")
const contact_sweep := fn(
    first: box2d.b2ShapeId,
    second: box2d.b2ShapeId,
    _: box2d.b2Vec2,
    normal: box2d.b2Vec2,
    _: ?*mut u8,
) -> b8 {
    return contact_holds(first, second, normal);
};

const contact_holds := fn(first: box2d.b2ShapeId, second: box2d.b2ShapeId, normal: box2d.b2Vec2) -> b8 {
    let body := box2d.b2Shape_GetBody(first);
    let other := box2d.b2Shape_GetBody(second);
    let passage := wiring.passage_of(body_index(body));
    let other_passage := wiring.passage_of(body_index(other));
    let toward := widened(direction(normal));
    return passage.holds(&other_passage, widened(direction(box2d.b2Body_GetLinearVelocity(other))), toward)
        and other_passage.holds(&passage, widened(direction(box2d.b2Body_GetLinearVelocity(body))), -toward);
};

/// From 0. Box2D fills its lowest free index first, so a table over it stays dense.
pub const body_index := fn(body: BodyId) -> u64 {
    return convert.exact(u64, body.index1) - 1;
};

// BODIES

/// What of a shape has to outlive its making. Box2D copies all of it.
pub const Geometry := struct {};

pub const body_create := fn(
    world: WorldId,
    plan: *Plan,
    units: f32,
) -> Result(struct { id: BodyId; geometry: Geometry; }, union { refused: terms.Refusal; }) {
    let mut definition := box2d.b2DefaultBodyDef();
    definition.type = kind_native(plan.kind);
    definition.position = metres(plan.position, units);
    definition.rotation = rotation_native(plan.rotation);
    definition.linearVelocity = metres(plan.velocity, units);
    definition.angularVelocity = plan.spin;
    definition.linearDamping = plan.linear_damping;
    definition.angularDamping = plan.angular_damping;
    definition.gravityScale = plan.gravity_scale;
    definition.isBullet = plan.is_bullet;
    definition.enableSleep = not plan.is_sleepless;
    definition.motionLocks.angularZ = plan.is_upright;
    definition.name = .some(plan.name);
    let id := box2d.b2CreateBody(world, &definition);
    if not box2d.b2Body_IsValid(id) {
        return .error(.refused(.solver_refused));
    }
    defer(.error) box2d.b2DestroyBody(id);
    shape_create(id, plan, units)!;
    return .value(.{ id, geometry = .{} });
};

const shape_check := fn(shape: ShapeId) -> Result(void, union { refused: terms.Refusal; }) {
    if not box2d.b2Shape_IsValid(shape) {
        return .error(.refused(.solver_refused));
    }
};

const shape_create := fn(body: BodyId, plan: *Plan, units: f32) -> Result(void, union { refused: terms.Refusal; }) {
    let mut definition := box2d.b2DefaultShapeDef();
    definition.density = plan.surface.density;
    definition.material.friction = plan.surface.friction;
    definition.material.restitution = plan.surface.restitution;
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
            if not terms.is_size(size.x / units) or not terms.is_size(size.y / units) {
                return .error(.refused(.size_out_of_bounds));
            }
            let box := box2d.b2MakeBox(size.x * 0.5 / units, size.y * 0.5 / units);
            shape_check(box2d.b2CreatePolygonShape(body, &definition, &box))!;
        };
        case .ball(ball): {
            if not terms.is_size(ball.radius * 2.0 / units) {
                return .error(.refused(.size_out_of_bounds));
            }
            let circle: box2d.b2Circle = .{ center = .{ x = 0.0, y = 0.0 }, radius = ball.radius / units };
            shape_check(box2d.b2CreateCircleShape(body, &definition, &circle))!;
        };
        case .capsule(capsule): {
            let thickness := capsule.radius * 2.0 / units;
            let length := capsule.length / units;
            if not (terms.is_size(thickness) and terms.is_size(length) and terms.is_size(length + thickness)) {
                return .error(.refused(.size_out_of_bounds));
            }
            let half := capsule.length * 0.5 / units;
            let upright: box2d.b2Capsule = .{
                center1 = .{ x = 0.0, y = -half },
                center2 = .{ x = 0.0, y = half },
                radius = capsule.radius / units,
            };
            shape_check(box2d.b2CreateCapsuleShape(body, &definition, &upright))!;
        };
        case .chain(points): {
            return chain_create(body, plan, points, units);
        };
    }
};

const chain_create := fn(
    body: BodyId,
    plan: *Plan,
    points: Slice(*Coordinates),
    units: f32,
) -> Result(void, union { refused: terms.Refusal; }) {
    if plan.kind != .static {
        return .error(.refused(.needs_static));
    }
    if plan.is_sensor {
        return .error(.refused(.needs_volume));
    }
    if points.count < CHAIN_POINTS_MIN or points.count > CHAIN_POINTS_MAX {
        return .error(.refused(.points_out_of_bounds));
    }
    let mut placed: box2d.b2Vec2[CHAIN_POINTS_MAX] = .{};
    for (index, point) in points |> iter.enumerate() {
        if not math.is_finite(*point) {
            return .error(.refused(.number_out_of_bounds));
        }
        if not terms.is_near(widened(*point / units)) {
            return .error(.refused(.size_out_of_bounds));
        }
        placed[index] = metres(*point, units);
    }
    let mut material := box2d.b2DefaultSurfaceMaterial();
    material.friction = plan.surface.friction;
    material.restitution = plan.surface.restitution;
    let mut definition := box2d.b2DefaultChainDef();
    definition.ghost1 = placed[0];
    definition.points = &placed[1];
    definition.pointCount = c_int.(convert.exact(s32, points.count - 2));
    definition.ghost2 = placed[points.count - 1];
    definition.materials = &material;
    definition.materialCount = 1;
    definition.filter.categoryBits = plan.layers;
    definition.filter.maskBits = plan.meets;
    definition.isLoop = false;
    definition.enableSensorEvents = true;
    if not box2d.b2Chain_IsValid(box2d.b2CreateChain(body, &definition)) {
        return .error(.refused(.solver_refused));
    }
};

pub const body_destroy := fn(body: BodyId, _: Geometry) {
    box2d.b2DestroyBody(body);
};

const kind_native := fn(kind: terms.Kind) -> box2d.b2BodyType {
    return switch kind {
        case .static: { box2d.b2_staticBody };
        case .kinematic: { box2d.b2_kinematicBody };
        case .dynamic: { box2d.b2_dynamicBody };
    };
};

pub const body_kind_set := fn(body: BodyId, kind: terms.Kind) {
    box2d.b2Body_SetType(body, kind_native(kind));
};

/// Sends a body to where it shall be at the end of the next step.
pub const body_drive := fn(body: BodyId, position: Coordinates, rotation: Rotation, seconds: f32, units: f32) {
    let target: box2d.b2Transform = .{ p = metres(position, units), q = rotation_native(rotation) };
    box2d.b2Body_SetTargetTransform(body, target, seconds, true);
};

pub const shape_filter_set := fn(shape: ShapeId, layers: u64, meets: u64) {
    let mut filter := box2d.b2Shape_GetFilter(shape);
    filter.categoryBits = layers;
    filter.maskBits = meets;
    box2d.b2Shape_SetFilter(shape, filter);
};

/// Whether the contact stands on something below: its normal, turned by `sign` to point from the body to what it
/// touches, points at least `least` along `down`.
pub const contact_is_ground := fn(contact: *ContactData, sign: f32, down: Coordinates, least: f32) -> b8 {
    let manifold := &contact.manifold;
    return manifold.pointCount > 0 and math.dot(direction(manifold.normal), down) * sign >= least;
};

/// What a step begins its solving with: the impulses of the last one.
pub const contact_digest := fn(contact: *ContactData, hasher: *mut hash.Hasher) {
    let manifold := &contact.manifold;
    let whole := (direction(manifold.normal), manifold.rollingImpulse, s32.(manifold.pointCount));
    value.digest(hasher, &whole);
    for index in 0 .. convert.exact(u64, s32.(manifold.pointCount)) {
        let point := &manifold.points[index];
        let told := (point.id, point.normalImpulse, point.tangentImpulse, point.separation);
        value.digest(hasher, &told);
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
    let mut filter := box2d.b2DefaultQueryFilter();
    filter.categoryBits = u64.maximum;
    filter.maskBits = meets;
    let result := box2d.b2World_CastRayClosest(world, metres(origin, units), metres(reach, units), filter);
    if not result.hit {
        return .none;
    }
    return .some(
        .{
            body = box2d.b2Shape_GetBody(result.shapeId),
            point = world_units(result.point, units),
            normal = direction(result.normal),
            fraction = result.fraction,
        },
    );
};

/// The solver's index of a body with a shape over `point`.
pub const point_met := fn(world: WorldId, point: Coordinates, meets: u64, units: f32) -> ?u64 {
    let mut filter := box2d.b2DefaultQueryFilter();
    filter.categoryBits = u64.maximum;
    filter.maskBits = meets;
    let mut query: wiring.Query = .{ point = widened(point / units) };
    let nothing: box2d.b2Vec2 = .{ x = 0.0, y = 0.0 };
    with context.physics = .{ query = .some(&mut query) } {
        _ = box2d.b2World_OverlapAABB(
            world,
            metres(point, units),
            .{ lowerBound = nothing, upperBound = nothing },
            filter,
            c.callback(shape_met, context),
            .none,
        );
    }
    return query.body;
};

/// The tree only knows boxes, so each shape it names is asked itself. False ends the search.
@c_export("nya_physics_planar_shape_met")
const shape_met := fn(shape: box2d.b2ShapeId, _: ?*mut u8) -> b8 {
    let .some(query) := context.physics.query else {
        return false;
    };
    if not box2d.b2Shape_TestPoint(shape, .{ x = query.point.x, y = query.point.y }) {
        return true;
    }
    query.body = .some(body_index(box2d.b2Shape_GetBody(shape)));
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
    // A slider moves along the frame's own x; the rest do not mind how it is turned.
    let mut frame: box2d.b2Rot = .{ c = 1.0, s = 0.0 };
    if options.kind == .slider {
        let way := math.normalize_or(options.axis, .{});
        if way == Coordinates.{} {
            return .error(.refused(.needs_axis));
        }
        frame = .{ c = way.x, s = way.y };
    }
    let anchor_other := if options.kind == .distance { options.anchor_other } else { options.anchor };
    let mut base := box2d.b2DefaultRevoluteJointDef().base;
    base.bodyIdA = body;
    base.bodyIdB = other;
    base.localFrameA = frame_in(body, options.anchor, frame, units);
    base.localFrameB = frame_in(other, anchor_other, frame, units);
    base.collideConnected = options.is_colliding;

    let is_sprung := options.spring_hertz > 0.0;
    let is_driven := options.motor_strength > 0.0;
    switch options.kind {
        case .hinge: {
            let mut definition := box2d.b2DefaultRevoluteJointDef();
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
            return box2d.b2CreateRevoluteJoint(world, &definition);
        };
        case .slider: {
            let mut definition := box2d.b2DefaultPrismaticJointDef();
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
            return box2d.b2CreatePrismaticJoint(world, &definition);
        };
        case .distance: {
            let mut definition := box2d.b2DefaultDistanceJointDef();
            definition.base = base;
            definition.length = math.distance(options.anchor, options.anchor_other) / units;
            definition.enableSpring = is_sprung;
            definition.hertz = options.spring_hertz;
            definition.dampingRatio = options.spring_damping;
            definition.enableLimit = options.is_limited;
            definition.minLength = options.lower / units;
            definition.maxLength = options.upper / units;
            return box2d.b2CreateDistanceJoint(world, &definition);
        };
        case .weld: {
            let mut definition := box2d.b2DefaultWeldJointDef();
            definition.base = base;
            definition.linearHertz = options.spring_hertz;
            definition.angularHertz = options.spring_hertz;
            definition.linearDampingRatio = options.spring_damping;
            definition.angularDampingRatio = options.spring_damping;
            return box2d.b2CreateWeldJoint(world, &definition);
        };
        case .ball: {
            return .error(.refused(.not_in_plane));
        };
    }
};

/// A frame of the world as `body` sees it.
const frame_in := fn(body: BodyId, anchor: Coordinates, frame: box2d.b2Rot, units: f32) -> box2d.b2Transform {
    let turned := box2d.b2Body_GetRotation(body);
    return .{
        p = box2d.b2Body_GetLocalPoint(body, metres(anchor, units)),
        q = .{ c = turned.c * frame.c + turned.s * frame.s, s = turned.c * frame.s - turned.s * frame.c },
    };
};

/// Wakes what it held.
pub const joint_destroy := box2d.b2DestroyJoint;

// STATE

/// The whole of one world as Box2D writes it: read back into the same world, every id held then is valid again.
pub const Image := struct {
    memory: *mut arena.Arena;
    /// Room for the largest so far.
    room: Slice(*mut u8) = .{};
    /// How much of it the image takes, 0 for none.
    count: u64 = 0;
};

pub const Kept := struct {};

/// Box2D writes an image of a world itself, so nothing has to be arranged before one is made.
pub const kept_create := fn(_: u64, _: *mut arena.Arena, _: meta.Location) -> Result(Kept, terms.Saving) {
    return .{};
};

/// Box2D's own digest: places, motion, contact and joint impulses, and the order it solves in.
pub const world_digest := fn(world: WorldId) -> ?u64 {
    return .some(box2d.b2World_GetStateHash(world));
};

/// What the solver holds in memory. Box2D counts for the whole process.
pub const bytes_held := fn(_: *Kept, counters: *box2d.b2Counters) -> u64 {
    return convert.saturate(u64, s64.(counters.byteCount));
};

pub const kept_world := fn(_: *mut Kept, _: WorldId) {};
pub const kept_destroy := fn(_: *mut Kept, _: meta.Location) {};

pub const image_create := fn(_: *Kept, memory: *mut arena.Arena) -> Result(Image, terms.Saving) {
    return .{ memory };
};

pub const image_destroy := fn(_: *mut Image) {};

pub const image_take := fn(image: *mut Image, _: *mut Kept, world: WorldId) -> Result(void, terms.Saving) {
    let needed := convert.exact(u64, s32.(box2d.b2World_GetSnapshot(world, .none, 0)));
    image.count = 0;
    if needed > image.room.count {
        // At least double, so a world that grows leaves less behind in the arena than the image itself takes.
        image.room = image.memory.push_uninitialized(u8, math.max(needed, image.room.count * 2))!;
    }
    let written := box2d.b2World_GetSnapshot(world, .some(image.room.start), c_int.(convert.exact(s32, needed)));
    assert convert.exact(u64, s32.(written)) == needed;
    image.count = needed;
};

/// All that can keep `image_restore` from it.
pub const image_ready := fn(image: *Image, _: *mut Kept, _: WorldId) -> Result(void, terms.Saving) {
    if image.count == 0 {
        return .error(.other_world);
    }
};

pub const image_restore := fn(image: *Image, _: *mut Kept, world: WorldId) {
    let is_back := box2d.b2World_Restore(world, image.room.start, c_int.(convert.exact(s32, image.count)));
    meta.check(is_back, .assert, "Box2D refused an image that it wrote of this world");
};

// PICTURE

/// Box2D gives every shape itself, chains included.
pub const IS_DRAWING_SHAPES := true;

pub const world_draw := fn(
    world: WorldId,
    picture: terms.Picture,
    from: f32x3,
    to: f32x3,
    drawing: *mut wiring.Drawing,
) {
    let mut asked := box2d.b2DefaultDebugDraw();
    asked.drawingBounds = .{ lowerBound = metres(from.xy, drawing.units), upperBound = metres(to.xy, drawing.units) };
    asked.drawShapes = picture.shapes;
    asked.drawJoints = picture.joints;
    asked.drawBounds = picture.bounds;
    asked.drawMass = picture.mass;
    asked.drawBodyNames = picture.names;
    asked.drawContacts = picture.contacts;
    asked.drawContactNormals = picture.contact_normals;
    asked.drawContactForces = picture.contact_forces;
    asked.drawIslands = picture.islands;
    with context.physics = .{ drawing = .some(drawing) } {
        asked.DrawPolygonFcn = .some(c.callback(polygon_drawn, context));
        asked.DrawSolidPolygonFcn = .some(c.callback(solid_polygon_drawn, context));
        asked.DrawCircleFcn = .some(c.callback(circle_drawn, context));
        asked.DrawSolidCircleFcn = .some(c.callback(solid_circle_drawn, context));
        asked.DrawSolidCapsuleFcn = .some(c.callback(capsule_drawn, context));
        asked.DrawLineFcn = .some(c.callback(line_drawn, context));
        asked.DrawTransformFcn = .some(c.callback(axes_drawn, context));
        asked.DrawPointFcn = .some(c.callback(point_drawn, context));
        asked.DrawStringFcn = .some(c.callback(words_drawn, context));
        asked.DrawBoundsFcn = .some(c.callback(bounds_drawn, context));
        box2d.b2World_Draw(world, &mut asked);
    }
};

/// A point of the solver in the picture.
const seen := fn(point: box2d.b2Vec2) -> f32x3 {
    return widened(world_units(point, wiring.drawing_units()));
};

const placed_in := fn(place: box2d.b2Transform, point: box2d.b2Vec2) -> box2d.b2Vec2 {
    return .{
        x = place.p.x + place.q.c * point.x - place.q.s * point.y,
        y = place.p.y + place.q.s * point.x + place.q.c * point.y,
    };
};

@c_export("nya_physics_planar_polygon_drawn")
const polygon_drawn := fn(
    place: box2d.b2Transform,
    corners: *box2d.b2Vec2,
    count: c_int,
    color: box2d.b2HexColor,
    _: ?*mut u8,
) {
    let corners_count := convert.exact(u64, s32.(count));
    for index in 0 .. corners_count {
        let from := seen(placed_in(place, *meta.element(corners, index)));
        let to := seen(placed_in(place, *meta.element(corners, (index + 1) % corners_count)));
        wiring.draw(.segment(.{ from, to, color = wiring.color_of(color) }));
    }
};

@c_export("nya_physics_planar_solid_polygon_drawn")
const solid_polygon_drawn := fn(
    place: box2d.b2Transform,
    corners: *box2d.b2Vec2,
    count: c_int,
    _: f32,
    color: box2d.b2HexColor,
    nothing: ?*mut u8,
) {
    polygon_drawn(place, corners, count, color, nothing);
};

@c_export("nya_physics_planar_circle_drawn")
const circle_drawn := fn(centre: box2d.b2Vec2, radius: f32, color: box2d.b2HexColor, _: ?*mut u8) {
    wiring.draw(
        .ball(.{ centre = seen(centre), radius = radius * wiring.drawing_units(), color = wiring.color_of(color) }),
    );
};

/// The solid one is turned with its body, which the line from its centre shows.
@c_export("nya_physics_planar_solid_circle_drawn")
const solid_circle_drawn := fn(
    place: box2d.b2Transform,
    centre: box2d.b2Vec2,
    radius: f32,
    color: box2d.b2HexColor,
    nothing: ?*mut u8,
) {
    let from := placed_in(place, centre);
    let to: box2d.b2Vec2 = .{ x = from.x + place.q.c * radius, y = from.y + place.q.s * radius };
    circle_drawn(from, radius, color, nothing);
    line_drawn(from, to, color, nothing);
};

@c_export("nya_physics_planar_capsule_drawn")
const capsule_drawn := fn(from: box2d.b2Vec2, to: box2d.b2Vec2, radius: f32, color: box2d.b2HexColor, _: ?*mut u8) {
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

@c_export("nya_physics_planar_line_drawn")
const line_drawn := fn(from: box2d.b2Vec2, to: box2d.b2Vec2, color: box2d.b2HexColor, _: ?*mut u8) {
    wiring.draw(.segment(.{ from = seen(from), to = seen(to), color = wiring.color_of(color) }));
};

@c_export("nya_physics_planar_axes_drawn")
const axes_drawn := fn(place: box2d.b2Transform, _: ?*mut u8) {
    wiring.draw(.axes(.{ at = seen(place.p), axes = axes(place.q) }));
};

@c_export("nya_physics_planar_point_drawn")
const point_drawn := fn(at: box2d.b2Vec2, pixels: f32, color: box2d.b2HexColor, _: ?*mut u8) {
    wiring.draw(.point(.{ at = seen(at), pixels, color = wiring.color_of(color) }));
};

@c_export("nya_physics_planar_words_drawn")
const words_drawn := fn(at: box2d.b2Vec2, words: *u8, color: box2d.b2HexColor, _: ?*mut u8) {
    wiring.draw_words(seen(at), words, wiring.color_of(color));
};

@c_export("nya_physics_planar_bounds_drawn")
const bounds_drawn := fn(bounds: box2d.b2AABB, color: box2d.b2HexColor, _: ?*mut u8) {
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

// WORDS

#program.Startup
const words_begin := fn() {
    let words := wiring.words_begin();
    box2d.b2SetLogFcn(.some(c.callback(solver_logged, &words.context)));
    box2d.b2SetAssertFcn(.some(c.callback(solver_asserted, &words.context)));
};

@c_export("nya_physics_planar_logged")
const solver_logged := fn(words: *u8) {
    wiring.solver_logged(words);
};

@c_export("nya_physics_planar_asserted")
const solver_asserted := fn(condition: *u8, file: *u8, line: c_int) -> c_int {
    wiring.solver_asserted(condition, file, line);
    return 1;
};
