//! Which spheres a view sees. A frame has one frustum per pass, the camera's and each shadow cascade's, and an object
//! keeps the set of passes that see it, so it is tested once however many passes draw it.
scope cull;

const .{ math } := scope "std";
const .{ Bounds } := scope "engine/asset";

/// Six planes, inward, as rows of eight lanes, so one sphere is tested against all of them at once. The two spare lanes
/// always pass.
pub const Frustum := struct {
    x: f32x8;
    y: f32x8;
    z: f32x8;
    offset: f32x8;
};

/// The lanes of `Frustum`.
pub const Plane := enum {
    left;
    right;
    bottom;
    top;
    near;
    far;
};

/// From rows of the matrix, Gribb and Hartmann. The near plane is the third row alone, since depth starts at 0.
pub const Frustum.from_matrix := fn(view_projection: f32x4x4) -> Frustum {
    let rows := math.transpose(view_projection);
    let mut planes: f32x4[6] = .{
        rows[3] + rows[0],
        rows[3] - rows[0],
        rows[3] + rows[1],
        rows[3] - rows[1],
        rows[2],
        rows[3] - rows[2],
    };
    let mut frustum: Frustum = .{
        x = .{ 0, 0, 0, 0, 0, 0, 0, 0 },
        y = .{ 0, 0, 0, 0, 0, 0, 0, 0 },
        z = .{ 0, 0, 0, 0, 0, 0, 0, 0 },
        offset = .{ 0, 0, 0, 0, 0, 0, f32.maximum, f32.maximum },
    };
    for lane in 0 .. 6 {
        let length := math.length(planes[lane].xyz);
        // A plane without a normal comes of a flat matrix, and passes everything rather than dividing by nothing.
        let plane: f32x4 = if length > 0.0 { planes[lane] / length } else { .{ 0, 0, 0, f32.maximum } };
        frustum.x[lane] = plane.x;
        frustum.y[lane] = plane.y;
        frustum.z[lane] = plane.z;
        frustum.offset[lane] = plane.w;
    }
    return frustum;
};

/// Lets everything through the near plane. A cascade needs it: what stands between the light and its volume still casts
/// into it.
pub const Frustum.near_open := fn(frustum: *mut Frustum) {
    frustum.x[4] = 0.0;
    frustum.y[4] = 0.0;
    frustum.z[4] = 0.0;
    frustum.offset[4] = f32.maximum;
};

const Frustum.distances := fn(frustum: *Frustum, center: f32x3) -> f32x8 {
    return frustum.x * center.x + frustum.y * center.y + frustum.z * center.z + frustum.offset;
};

/// May say yes to a sphere just past a corner, never no to one in view.
pub const Frustum.sees := fn(frustum: *Frustum, center: f32x3, radius: f32) -> b8 {
    return not math.any(math.lanes_less(frustum.distances(center), splat(-radius)));
};

/// The first plane the sphere is wholly behind, which is the answer to why something was not drawn.
pub const Frustum.rejecting := fn(frustum: *Frustum, center: f32x3, radius: f32) -> ?Plane {
    let distances := frustum.distances(center);
    const ORDER: Plane[6] = .{ .left, .right, .bottom, .top, .near, .far };
    for lane in 0 .. 6 {
        if distances[lane] < -radius {
            return .some(ORDER[lane]);
        }
    }
    return .none;
};

/// Whether something travelling along `travel` left the sphere behind for good: it lies past a plane that faces along
/// the travel, so a scatterer may drop it.
pub const Frustum.is_behind := fn(frustum: *Frustum, center: f32x3, radius: f32, travel: f32x3) -> b8
requires radius >= 0.0
{
    let distances := frustum.distances(center);
    let facing := frustum.x * travel.x + frustum.y * travel.y + frustum.z * travel.z;
    for lane in 0 .. 6 {
        if facing[lane] > 0.0 and distances[lane] < -radius {
            return true;
        }
    }
    return false;
};

const splat := fn(value: f32) -> f32x8 {
    return .{ value, value, value, value, value, value, value, value };
};

/// A set of passes: bit 0 is the camera, bit n the shadow cascade n - 1.
pub const Passes := struct {
    bits: u8 = 0;
};

pub const Passes.camera: Passes = .{ bits = 1 };

pub const Passes.has := fn(passes: Passes, pass: u32) -> b8 {
    return ((passes.bits >> pass) & 1) != 0;
};

pub const Passes.add := fn(passes: *mut Passes, pass: u32) {
    passes.bits = passes.bits | (u8.(1) << pass);
};

pub const Passes.remove := fn(passes: *mut Passes, pass: u32) {
    passes.bits = passes.bits & ~(u8.(1) << pass);
};

pub const Passes.is_empty := fn(passes: Passes) -> b8 {
    return passes.bits == 0;
};

pub const Sphere := struct {
    center: f32x3;
    radius: f32;
};

/// Around the box once scaled, turned and moved. Loose for a long thin one, which is the safe direction.
pub const Bounds.sphere := fn(bounds: *Bounds, placed: *math.Transform) -> Sphere {
    let middle := (bounds.low + bounds.high) * 0.5 * placed.scale;
    let half := (bounds.high - bounds.low) * 0.5 * placed.scale;
    return .{ center = placed.position + placed.rotation.rotate(middle), radius = math.length(half) };
};

/// Around a posed skeleton: the box of its bones' origins, padded by how far the rest pose reaches from the model's
/// origin, since a palette entry carries that origin along. `.none` without a bone.
pub const skinned_sphere := fn(palette: Slice(*f32x4x4), model: f32x4x4, rest: Bounds) -> ?Sphere {
    if palette.count == 0 {
        return .none;
    }
    // A bone's origin is the last column of its matrix, and the last column of a product is the model times it.
    let mut low := (model * palette[0][3]).xyz;
    let mut high := low;
    for bone in palette {
        let origin := (model * (*bone)[3]).xyz;
        low = math.min(low, origin);
        high = math.max(high, origin);
    }
    let corner := math.max(math.abs(rest.low), math.abs(rest.high));
    let scale := math.max(math.length(model[0].xyz), math.max(math.length(model[1].xyz), math.length(model[2].xyz)));
    return .some(
        .{ center = (low + high) * 0.5, radius = math.length((high - low) * 0.5) + math.length(corner) * scale },
    );
};
