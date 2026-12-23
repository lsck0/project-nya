//! What the shaders here share: the small functions `std/math` leaves out, hashes and noise, and the clouds, which the
//! sky draws and the ground is shaded by.
//!
//! Every function runs on the CPU too, so what a pixel shows can be asked in a test or a log.
scope shader;

const .{ gpu, math } := scope "std";
const .{ smoothstep } := scope "engine/gpu";

pub const floor_lanes := fn(value: f32x2) -> f32x2 {
    return .{ math.floor(value.x), math.floor(value.y) };
};

pub const fraction := fn(value: f32) -> f32 {
    return value - math.floor(value);
};

pub const fraction := fn(value: f32x3) -> f32x3 {
    return .{ fraction(value.x), fraction(value.y), fraction(value.z) };
};

pub const reflect := fn(incoming: f32x3, normal: f32x3) -> f32x3 {
    return incoming - normal * (2.0 * math.dot(incoming, normal));
};

/// A step at `edge` softened over one pixel of what `value` changes by. A fixed width is a blur up close and a sparkle
/// far away.
pub const crisp := fn(edge: f32, value: f32) -> f32 {
    let width := math.max(gpu.fwidth(value), 1e-4);
    return smoothstep(edge - width, edge + width, value);
};

/// What a target of colour alone and one that keeps the normals both take. The ink, the water and the smoke read the
/// second one's distance from the camera, 0 where nothing was drawn.
pub const Surface := struct {
    @gpu.target(0) color: f32x4;
    @gpu.target(1) normal_and_distance: f32x4;
};

/// One triangle that covers the target: its corners are vertices, so a draw of it binds `WHOLE_TARGET`.
pub const TargetVertex := struct {
    corner: f32x2;
};
pub const WHOLE_TARGET: TargetVertex[3] = .{
    .{ corner = .{ -1, -1 } },
    .{ corner = .{ 3, -1 } },
    .{ corner = .{ -1, 3 } },
};

pub const TargetPoint := struct {
    @gpu.position position: f32x4;
    /// 0 to 1 across and up.
    uv: f32x2;
};

@shader(.vertex)
pub const whole_target := fn(vertex: TargetVertex) -> TargetPoint {
    return .{ position = .{ vertex.corner, 0, 1 }, uv = vertex.corner * 0.5 + 0.5 };
};

/// The same at the far plane, so a sky fills what nothing else covers.
@shader(.vertex)
pub const whole_target_far := fn(vertex: TargetVertex) -> TargetPoint {
    return .{ position = .{ vertex.corner, 1, 1 }, uv = vertex.corner * 0.5 + 0.5 };
};

/// Without a sine, whose precision differs between devices.
pub const hash := fn(at: f32x2) -> f32 {
    let mut folded := fraction(f32x3.{ at.x, at.y, at.x } * 0.1031);
    folded += math.dot(folded, folded.yzx + 33.33);
    return fraction((folded.x + folded.y) * folded.z);
};

pub const noise := fn(at: f32x2) -> f32 {
    let cell := floor_lanes(at);
    let within := at - cell;
    let eased := within * within * (3.0 - 2.0 * within);
    let low := math.lerp(hash(cell), hash(cell + f32x2.{ 1, 0 }), eased.x);
    let high := math.lerp(hash(cell + f32x2.{ 0, 1 }), hash(cell + f32x2.{ 1, 1 }), eased.x);
    return math.lerp(low, high, eased.y);
};

pub const cloud_density := fn(at: f32x2) -> f32 {
    return noise(at) * 0.57 + noise(at * 2.03 + 17.1) * 0.29 + noise(at * 4.11 + 41.7) * 0.14;
};

/// How solid the clouds are at a place on their plane, 0 to 1.
pub const cloud_body := fn(at: f32x2, coverage: f32, softness: f32) -> f32 {
    let edge := 1.0 - coverage;
    return smoothstep(edge, edge + softness, cloud_density(at));
};
