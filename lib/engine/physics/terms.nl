//! What the plane and space have in common below any solver: the words both use, and the numbers behind them.
scope terms;

const math := scope "std/math";

/// The impacts one step reports. Sensor events are all told, since who is inside is counted from them.
pub const HITS_MAX: u64 = 256;
/// How much of a contact's normal has to point against gravity for its surface to be ground: 45 degrees.
pub const GROUND_NORMAL_MIN: f32 = 0.7;
/// The bytes kept of a body's or a joint's name.
pub const NAME_BYTES_MAX: u64 = 31;

/// How far a place the program hands over may be from the last one synced and still count as the same, as a share of
/// its size: a few steps of `f32` at that size.
pub const WRITE_SLACK: f32 = 0x1p-21;
/// The same for a swept body that has arrived. The solver integrates to its target, so it lands a little beside it.
pub const ARRIVE_SLACK: f32 = 0x1p-17;
/// The cosine of half the furthest turn one step sweeps, 22.5 degrees. A longer one is past the solver's cap.
pub const SWEEP_HALF_TURN_COSINE: f32 = 0.98078528;
/// The share of the solver's top speed one step may sweep at.
pub const SWEEP_SPEED_SHARE: f32 = 0.5;

pub const Kind := enum u8 {
    /// Never moves by itself, and is met by dynamic bodies only.
    static;
    /// Moved by the program, and pushes dynamic bodies out of its way.
    kinematic;
    /// Moved by the solver.
    dynamic;
};

/// How a body feels to what touches it.
pub const Surface := struct {
    /// Kilograms per cubic metre in space, per square metre in the plane.
    density: f32;
    friction: f32 = 0.6;
    /// How much of a bounce comes back, 0 none and 1 all.
    restitution: f32 = 0.05;
};

/// Whether a solver can take it.
pub const Surface.is_whole := fn(surface: *Surface) -> b8 {
    return is_amount(surface.density) and is_amount(surface.friction) and is_amount(surface.restitution);
};

/// Finite and not below 0.
pub const is_amount := fn(value: f32) -> b8 {
    return math.is_finite(value) and value >= 0.0;
};

/// The least a shape measures, in metres. Both solvers let shapes overlap by 5 millimetres, so a smaller one is a point
/// to them, and far below a thousandth of this Box2D divides by an area that is 0.
pub const SIZE_MIN: f32 = 1e-3;
/// The most a shape measures, in metres. Box3D sums an inertia with the fifth power of the size in 32 bits: a moving
/// box of 2 kilometres is still right, and one of 20 gives a place that is no number to itself and to what it touches.
pub const SIZE_MAX: f32 = 2e3;
/// How far the points of a chain, a mesh or a ground lie from their body at most, in metres, what both solvers call
/// huge. A step of `f32` out there is wider than the overlap they work with.
pub const REACH_MAX: f32 = 1e5;
/// The world units a metre may be.
pub const UNITS_MIN: f32 = 1e-3;
pub const UNITS_MAX: f32 = 1e6;

/// Whether a shape may measure that many metres.
pub const is_size := fn(metres: f32) -> b8 {
    return math.is_finite(metres) and metres >= SIZE_MIN and metres <= SIZE_MAX;
};

/// Whether a point of a surface may lie there, in metres from its body.
pub const is_near := fn(metres: f32x3) -> b8 {
    let far := math.abs(metres);
    return math.is_finite(metres) and math.max(far.x, math.max(far.y, far.z)) <= REACH_MAX;
};

pub const JointKind := enum u8 {
    /// Turns about `axis` at `anchor`, a door. `lower` and `upper` are radians.
    hinge;
    /// Moves along `axis`, a lift. `lower` and `upper` are distances.
    slider;
    /// Keeps `anchor` and `anchor_other` apart by what they are apart at the start, a rope or a rod.
    distance;
    /// Holds both as one, with a spring softly.
    weld;
    /// Turns every way about `anchor`, a shoulder; `upper` opens its cone. In space only.
    ball;
};

pub const HitKind := enum u8 {
    /// Two bodies met faster than the threshold.
    impact;
    /// `other` came into the sensor `body`.
    enter;
    /// `other` left the sensor `body`.
    leave;
};

/// A name held in place, for the solver's own reports and for this module's.
pub const Name := struct {
    bytes: u8[32];
    count: u8 = 0;
};

/// Keeps the end of a longer one, which is the part that tells two paths apart, from a character's start.
pub const Name.of := fn(words: String) -> Name {
    let mut kept: Name = .{ bytes = .{} };
    let mut first := if words.count > NAME_BYTES_MAX { words.count - NAME_BYTES_MAX } else { 0 };
    while first > 0 and first < words.count and (words.bytes()[first] & 0xC0) == 0x80 limit iterations 4 {
        first += 1;
    }
    for byte in words.bytes()[first .. words.count] {
        kept.bytes[kept.count] = *byte;
        kept.count += 1;
    }
    return kept;
};

pub const Name.words := fn(name: *Name) -> String {
    return .{ start = &name.bytes[0], count = name.count };
};

/// For C: the byte after the words is always zero.
pub const Name.start := fn(name: *Name) -> *u8 {
    return &name.bytes[0];
};

/// What a solver holds, as it stands between two steps.
pub const Counters := struct {
    bytes: u64 = 0;
    bodies: u32 = 0;
    bodies_awake: u32 = 0;
    shapes: u32 = 0;
    contacts: u32 = 0;
    contacts_awake: u32 = 0;
    joints: u32 = 0;
    islands: u32 = 0;
    tasks: u32 = 0;
    tree_height: u32 = 0;
};

/// Where the last step went, in milliseconds, by the solver's own clock. It is measured, so a replay gives others, and
/// nothing a tick computes may read it.
pub const Profile := struct {
    step: f32 = 0.0;
    pairs: f32 = 0.0;
    collide: f32 = 0.0;
    solve: f32 = 0.0;
    transforms: f32 = 0.0;
    refit: f32 = 0.0;
    bullets: f32 = 0.0;
    sleep: f32 = 0.0;
    sensors: f32 = 0.0;
};

/// Which parts of the solver's picture `World.draw` gives.
pub const Picture := struct {
    shapes: b8 = true;
    joints: b8 = true;
    bounds: b8 = false;
    mass: b8 = false;
    names: b8 = false;
    contacts: b8 = false;
    contact_normals: b8 = false;
    contact_forces: b8 = false;
    islands: b8 = false;
};

// BETWEEN THE WORLD AND A SOLVER

/// Why a body, a shape or a joint was not made.
pub const Refusal := enum u8 {
    /// A box, a ball, a capsule or the cell of a ground that measures less than `SIZE_MIN` or more than `SIZE_MAX`, or
    /// a point of a surface further away than `REACH_MAX`.
    size_out_of_bounds;
    /// A number that is not finite, in metres too, or a density, a friction, a bounce or a damping below 0.
    number_out_of_bounds;
    /// A chain of fewer than 4 or more than 1024 points, a mesh of fewer than 3, a ground of fewer than 2 by 2, or more
    /// points than the solver counts.
    points_out_of_bounds;
    /// Indices that are no whole number of triangles, or that name no vertex.
    triangles_broken;
    /// A chain, a mesh or a ground on a body that moves: a surface has no volume and so no mass.
    needs_static;
    /// A sensor that is a chain, which Box2D has not.
    needs_volume;
    /// A mesh or a ground to pass from one side: Box3D does not ask about their contacts.
    needs_solid;
    /// A hinge or a slider in space, or a slider in the plane, without an axis.
    needs_axis;
    /// A ball joint in the plane, where a hinge is all it could be.
    not_in_plane;
    /// The solver would not build it.
    solver_refused;
};

/// All a solver needs to make a body, in world units.
pub const Plan := struct(Shape: type, Coordinates: type, Rotation: type, Spin: type) {
    kind: Kind;
    shape: Shape;
    surface: Surface;
    position: Coordinates;
    rotation: Rotation;
    velocity: Coordinates;
    spin: Spin;
    linear_damping: f32;
    angular_damping: f32;
    gravity_scale: f32;
    is_bullet: b8;
    is_sleepless: b8;
    is_upright: b8;
    is_sensor: b8;
    is_quiet: b8;
    /// Whether another body may pass this one from one side, `wiring.Passage.through`. Only then are its contacts put to
    /// the veto in the middle of a step, a call from the solver's C into nya for each contact each step; for a body
    /// solid from every side it only ever answers yes. `World` turns it on again when the body is given a way through.
    is_passable: b8 = true;
    layers: u64;
    meets: u64;
    name: *u8;
};

/// How a joint is made. The bodies start at rest in it wherever they stand.
pub const JointOptions := struct(Coordinates: type) {
    kind: JointKind;
    /// In the world.
    anchor: Coordinates;
    /// The other end of a `distance`; the rest read `anchor` alone.
    anchor_other: Coordinates = .{};
    /// A slider's way, and in space a hinge's axis and the middle of a ball's cone.
    axis: Coordinates = .{};
    is_limited: b8 = false;
    lower: f32 = 0.0;
    upper: f32 = 0.0;
    /// 0 for a joint without a spring.
    spring_hertz: f32 = 0.0;
    /// 1 stops without a swing.
    spring_damping: f32 = 0.0;
    motor_speed: f32 = 0.0;
    /// The torque or force the motor has, 0 for a joint without one.
    motor_strength: f32 = 0.0;
    /// Whether the two bodies still push each other.
    is_colliding: b8 = false;
    name: String = "";
};

/// One shape of a debug picture, in world units. In the plane `z` is 0.
pub const Drawn := union {
    segment: struct { from: f32x3; to: f32x3; color: u32; };
    point: struct { at: f32x3; pixels: f32; color: u32; };
    ball: struct { centre: f32x3; radius: f32; color: u32; };
    capsule: struct { from: f32x3; to: f32x3; radius: f32; color: u32; };
    /// By its full sizes and its own axes.
    box: struct { centre: f32x3; axes: f32x3x3; size: f32x3; color: u32; };
    /// A body's or a joint's own axes, red, green and blue by convention.
    axes: struct { at: f32x3; axes: f32x3x3; };
    words: struct { at: f32x3; name: Name; color: u32; };
};

pub const Saving := union {
    /// The world was made without `rewind_bytes`.
    not_kept;
    /// In space, another world stands in the same memory, so a restore would turn that one back too.
    several_worlds;
    /// The image is another world's, or none was taken into it.
    other_world;
    out_of_memory;
};

/// What an arena says before it is put back, in the words of a world.
pub const not_ready := fn(failure: union { other_arena; out_of_memory; }) -> Saving {
    return switch failure {
        case .other_arena: { .other_world };
        case .out_of_memory: { .out_of_memory };
    };
};
