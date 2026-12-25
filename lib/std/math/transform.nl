//! Rotations and placements in three dimensions, in `f32`. `math.Quaternion` and `math.Transform` name them.
//!
//! ```nya
//! orientation = (Quaternion.about(.{ 0, 1, 0 }, angle) * orientation).normalize();
//! let forward := orientation.rotate(.{ 0, 0, -1 });
//! ```
//!
//! A rotation drifts from length 1 under products, so no type here insists on it: `normalize` ends the drift, and what
//! needs a unit quaternion checks for one.
scope transform;

const .{ io, iter, math, meta, text } := scope "std";
const error := scope "std/error";

/// A turn whose half has a smaller sine counts as none.
const TURN_LEAST: f32 = 1e-6;

/// How far a length may be from 1 where a unit quaternion is asked for.
const UNIT_TOLERANCE: f32 = 1e-3;

/// This near to straight up or down, in halves of a radian, yaw and roll turn about one axis.
const POLE: f32 = 1e-6;

/// Above this cosine the arc between two rotations is so flat that a straight blend follows it.
const STRAIGHT_COSINE: f32 = 0.99;

/// A rotation: the vector part in `x`, `y` and `z`, the scalar part in `w`. Laid out as an `f32x4`, so an upload copies
/// it, and yet no vector, so `*` is the rotations' product. `q` and `-q` are one rotation; `is_close` knows it.
pub const Quaternion := struct {
    lanes: f32x4;
};

/// The rotation that does nothing.
pub const Quaternion.identity := Quaternion.{ lanes = .{ 0, 0, 0, 1 } };

/// Right-handed about `axis`, of any length but zero.
pub const Quaternion.about := fn(axis: f32x3, angle: f32) -> Quaternion {
    let half := angle * 0.5;
    return .{ lanes = .{ math.normalize(axis) * math.sin(half), math.cos(half) } };
};

/// Radians about X, Y and Z: `pitch` tilts, `yaw` turns about the world's up and `roll` leans.
pub const Euler := struct {
    pitch: f32 = 0.0;
    yaw: f32 = 0.0;
    roll: f32 = 0.0;
};

/// Roll first, then pitch, then yaw: yaw turns about the world's up wherever the look goes, as a camera on a neck does.
pub const Quaternion.from_euler := fn(angles: Euler) -> Quaternion {
    let half: f32x3 = .{ angles.pitch * 0.5, angles.yaw * 0.5, angles.roll * 0.5 };
    let sine := math.sin(half);
    let cosine := math.cos(half);
    // The product yaw * pitch * roll written out, since most of its terms are zero.
    return .{
        lanes = .{
            cosine.y * sine.x * cosine.z + sine.y * cosine.x * sine.z,
            sine.y * cosine.x * cosine.z - cosine.y * sine.x * sine.z,
            cosine.y * cosine.x * sine.z - sine.y * sine.x * cosine.z,
            cosine.y * cosine.x * cosine.z + sine.y * sine.x * sine.z,
        },
    };
};

/// The angles `from_euler` makes this rotation from, yaw and roll in [-pi, pi). Straight up only the difference of yaw
/// and roll is known and straight down only their sum, and it is all given to yaw, so roll does not flip on the way
/// through a pole.
pub const Quaternion.to_euler := fn(rotation: Quaternion) -> Euler {
    // Written out as in `from_euler`, these four are the sine or cosine of half the sum or half the difference of yaw
    // and roll, times one length that depends on the pitch alone. No digit is lost near a pole, as by an arc sine.
    let q := rotation.normalize().lanes;
    let up := math.hypot(q.w + q.x, q.y - q.z);
    let down := math.hypot(q.w - q.x, q.y + q.z);
    let pitch := 2.0 * math.atan2(up, down) - math.pi / 2.0;
    let half_difference := math.atan2(q.y - q.z, q.w + q.x);
    let half_sum := math.atan2(q.y + q.z, q.w - q.x);
    if down < POLE {
        return .{ pitch, yaw = math.angle_wrap(2.0 * half_difference) };
    }
    if up < POLE {
        return .{ pitch, yaw = math.angle_wrap(2.0 * half_sum) };
    }
    return .{
        pitch,
        yaw = math.angle_wrap(half_sum + half_difference),
        roll = math.angle_wrap(half_sum - half_difference),
    };
};

/// The unit axis and the angle in [0, pi] this rotation turns by; the X axis where it does nothing.
pub const Quaternion.to_axis_angle := fn(rotation: Quaternion) -> struct { axis: f32x3; angle: f32; } {
    let unit := rotation.normalize().lanes;
    // Of the two quaternions of one rotation, the one with `w` from 0 up turns the short way.
    let q := if unit.w < 0.0 { -unit } else { unit };
    let sine := math.length(q.xyz);
    if sine < TURN_LEAST {
        return .{ axis = .{ 1, 0, 0 }, angle = 0.0 };
    }
    return .{ axis = q.xyz / sine, angle = 2.0 * math.atan2(sine, q.w) };
};

/// The shortest turn that takes the direction `from` to the direction `onto`, neither of them zero.
pub const Quaternion.between := fn(from: f32x3, onto: f32x3) -> Quaternion {
    let start := math.normalize(from);
    let end := math.normalize(onto);
    // Twice the half turn, which the normalization undoes, so no angle is ever computed. The difference of two near
    // directions is exact, and so is the sum of two nearly opposite ones; either one crossed with `start` is the axis.
    if math.dot(start, end) >= 0.0 {
        let change := end - start;
        return Quaternion.{ lanes = .{ math.cross(start, change), 2.0 - 0.5 * math.dot(change, change) } }.normalize();
    }
    let sum := start + end;
    if math.length(sum) < 4.0 * f32.epsilon {
        // Straight back: every axis across is as short, so one far from `start` serves.
        let across: f32x3 = if math.abs(start.x) < 0.9 { .{ 1, 0, 0 } } else { .{ 0, 1, 0 } };
        return Quaternion.about(math.cross(start, across), math.pi);
    }
    return Quaternion.{ lanes = .{ math.cross(start, sum), 0.5 * math.dot(sum, sum) } }.normalize();
};

/// The rotation that aims -Z along `direction` and leaves Y as near to `up` as it can. Along `up` itself, or with none,
/// any roll serves.
pub const Quaternion.look := fn(direction: f32x3, up: f32x3) -> Quaternion {
    let backward := -math.normalize(direction);
    let .some(above) := math.perpendicular(math.normalize_or(up, backward), backward) else {
        return Quaternion.between(.{ 0, 0, 1 }, backward);
    };
    return Quaternion.from_matrix(.{ math.cross(above, backward), above, backward });
};

/// The rotation that takes +X along `x_axis` and +Y as near to `y_hint` as it can. Traps where the two are parallel or
/// one of them is zero.
pub const Quaternion.from_basis := fn(x_axis: f32x3, y_hint: f32x3) -> Quaternion {
    let x := math.normalize(x_axis);
    let .some(y) := math.perpendicular(math.normalize(y_hint), x) else {
        meta.trap(.predicate, "a basis from two parallel directions");
    };
    return Quaternion.from_matrix(.{ x, y, math.cross(x, y) });
};

/// Of a rotation matrix: one that also scales or shears, or mirrors, traps.
///
/// Shepperd's method, which divides by whichever component is large, so it stays accurate near a half turn.
pub const Quaternion.from_matrix := fn(matrix: f32x3x3) -> Quaternion
requires is_rotation(matrix)
{
    let x := matrix[0];
    let y := matrix[1];
    let z := matrix[2];
    let mut lanes: f32x4 = .{ 0, 0, 0, 0 };
    if x.x + y.y + z.z > 0.0 {
        lanes = .{ y.z - z.y, z.x - x.z, x.y - y.x, 1.0 + x.x + y.y + z.z };
    } else if x.x > y.y and x.x > z.z {
        lanes = .{ 1.0 + x.x - y.y - z.z, y.x + x.y, z.x + x.z, y.z - z.y };
    } else if y.y > z.z {
        lanes = .{ y.x + x.y, 1.0 + y.y - x.x - z.z, z.y + y.z, z.x - x.z };
    } else {
        lanes = .{ z.x + x.z, z.y + y.z, 1.0 + z.z - x.x - y.y, x.y - y.x };
    }
    // Each branch is the quaternion times four of its largest component.
    return Quaternion.{ lanes }.normalize();
};

const is_rotation := fn(matrix: f32x3x3) -> b8 {
    let x := matrix[0];
    let y := matrix[1];
    return math.is_unit(x) and math.is_unit(y) and math.abs(math.dot(x, y)) <= UNIT_TOLERANCE
        and math.distance(matrix[2], math.cross(x, y)) <= 3.0 * UNIT_TOLERANCE;
};

/// First `right`, then `left`, as their matrices multiply.
@precedence(.multiply)
pub const Quaternion.(_ * _) := fn(left: Quaternion, right: Quaternion) -> Quaternion {
    let a := left.lanes;
    let b := right.lanes;
    let vector := b.xyz * a.w + a.xyz * b.w + math.cross(a.xyz, b.xyz);
    return .{ lanes = .{ vector, a.w * b.w - math.dot(a.xyz, b.xyz) } };
};

/// The same rotation, not the same lanes: equal up to sign and to `tolerance`, a distance of the cosine from 1.
pub const Quaternion.is_close := fn(left: Quaternion, right: Quaternion, tolerance: f32 = 1e-6) -> b8 {
    return math.abs(math.dot(left.normalize().lanes, right.normalize().lanes)) >= 1.0 - tolerance;
};

/// The rotation back, of a unit quaternion; `inverse` takes any.
pub const Quaternion.conjugate := fn(rotation: Quaternion) -> Quaternion {
    return .{ lanes = .{ -rotation.lanes.xyz, rotation.lanes.w } };
};

/// The quaternion that makes the identity with this one, whatever its length, where an `f32` holds it: that of one
/// shorter than about 3e-39 is infinite. Traps on the zero quaternion.
pub const Quaternion.inverse := fn(rotation: Quaternion) -> Quaternion {
    let mut largest: f32 = 0.0;
    for lane in 0 .. math.lanes_count(f32x4) {
        largest = math.max(largest, math.abs(rotation.lanes[lane]));
    }
    // In two divisions, since the length's square may pass the range where the length does not.
    let back := rotation.normalize().conjugate().lanes;
    return .{ lanes = back / math.length(rotation.lanes / largest) / largest };
};

pub const Quaternion.length := fn(rotation: Quaternion) -> f32 {
    return math.length(rotation.lanes);
};

/// The same rotation with length 1. Traps on a quaternion that is zero, infinite or a NaN, since it is no rotation.
pub const Quaternion.normalize := fn(rotation: Quaternion) -> Quaternion {
    return .{ lanes = math.normalize(rotation.lanes) };
};

pub const Quaternion.is_unit := fn(rotation: Quaternion) -> b8 {
    return math.is_unit(rotation.lanes, UNIT_TOLERANCE);
};

/// The angle of the shortest turn from one to the other, in [0, pi].
pub const Quaternion.angle_to := fn(from: Quaternion, onto: Quaternion) -> f32 {
    let cosine := math.abs(math.dot(from.normalize().lanes, onto.normalize().lanes));
    return 2.0 * math.acos(math.min(cosine, 1.0));
};

pub const Quaternion.rotate := fn(rotation: Quaternion, vector: f32x3) -> f32x3
requires rotation.is_unit()
{
    let axis := rotation.lanes.xyz;
    let across := math.cross(axis, vector) + vector * rotation.lanes.w;
    return vector + math.cross(axis, across) * 2.0;
};

/// The blend straight across, normalized, the short way round: cheap, and faster in the middle of the turn than at its
/// ends. For poses blended every frame; `slerp` for a path that is seen.
pub const Quaternion.nlerp := fn(start: Quaternion, end: Quaternion, t: f32) -> Quaternion {
    let onto := if math.dot(start.lanes, end.lanes) < 0.0 { -end.lanes } else { end.lanes };
    return Quaternion.{ lanes = math.lerp(start.lanes, onto, t) }.normalize();
};

/// Along the arc at an even speed, the short way round.
pub const Quaternion.slerp := fn(start: Quaternion, end: Quaternion, t: f32) -> Quaternion
requires start.is_unit() and end.is_unit()
{
    let cosine_signed := math.dot(start.lanes, end.lanes);
    let onto := if cosine_signed < 0.0 { -end.lanes } else { end.lanes };
    let cosine := math.abs(cosine_signed);
    if cosine > STRAIGHT_COSINE {
        return start.nlerp(.{ lanes = onto }, t);
    }
    let angle := math.acos(cosine);
    let blend := start.lanes * math.sin((1.0 - t) * angle) + onto * math.sin(t * angle);
    return .{ lanes = blend / math.sin(angle) };
};

/// A follower's rotation `seconds` later, closing in on `target` at `rate` per second, at any frame rate.
pub const Quaternion.damp := fn(current: Quaternion, target: Quaternion, rate: f32, seconds: f32) -> Quaternion {
    return current.slerp(target, math.damp_share(rate, seconds));
};

pub const Quaternion.to_matrix := fn(rotation: Quaternion) -> f32x3x3 {
    return rotation.normalize().to_matrix_unit();
};

/// `to_matrix` for a rotation that is a unit quaternion already, which `rotate` and `slerp` also require: it does not
/// normalize.
pub const Quaternion.to_matrix_unit := fn(rotation: Quaternion) -> f32x3x3
requires rotation.is_unit()
{
    let q := rotation.lanes;
    let square := q.xyz * q.xyz * 2.0;
    let mixed := q.xxy * q.yzz * 2.0;
    let turned := q.xyz * q.w * 2.0;
    return .{
        f32x3.{ 1.0 - (square.y + square.z), mixed.x + turned.z, mixed.y - turned.y },
        f32x3.{ mixed.x - turned.z, 1.0 - (square.x + square.z), mixed.z + turned.x },
        f32x3.{ mixed.y + turned.y, mixed.z - turned.x, 1.0 - (square.x + square.y) },
    };
};

/// `(x, y, z, w)`, each with the hole's options. `{q:?}` prints the fields.
pub const Quaternion.format := fn(
    rotation: *Quaternion,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    let lanes: f32[4] = .{ rotation.lanes };
    for (index, lane) in lanes[..] |> iter.enumerate() {
        out.write(if index == 0 { "(" } else { ", " })!;
        lane.format(out, options)!;
    }
    out.write(")")!;
};

/// A placement: scaled, then rotated, then moved, as `math.model` builds its matrix.
///
/// ```nya
/// let head := body.pivoted(neck, nod * body.rotation);
/// let eye := head.point(eye_in_head);
/// ```
pub const Transform := struct {
    position: f32x3 = .{ 0, 0, 0 };
    rotation: Quaternion = Quaternion.identity;
    scale: f32x3 = .{ 1, 1, 1 };
};

/// Where a point of the placed thing's own space stands.
pub const Transform.point := fn(transform: Transform, local: f32x3) -> f32x3 {
    return transform.position + transform.offset(local);
};

/// An offset scaled and turned but not moved: where a point stands from the transform's position.
pub const Transform.offset := fn(transform: Transform, local: f32x3) -> f32x3 {
    return transform.rotation.rotate(transform.scale * local);
};

pub const Transform.to_matrix := fn(transform: Transform) -> f32x4x4 {
    return math.model(transform.position, transform.rotation.to_matrix(), transform.scale);
};

/// Turned to `rotation` about `pivot`, a point of its own space that stays where it is, as a head turns on its neck.
pub const Transform.pivoted := fn(transform: Transform, pivot: f32x3, rotation: Quaternion) -> Transform {
    return .{
        position = transform.point(pivot) - rotation.rotate(transform.scale * pivot),
        rotation,
        scale = transform.scale,
    };
};

/// `child`, placed in `parent`'s space, in the world. Exact where the parent's scale is even or runs along the child's
/// own axes. Another one shears the child, which a transform cannot hold, and the scales are only multiplied.
@precedence(.multiply)
pub const Transform.(_ * _) := fn(parent: Transform, child: Transform) -> Transform {
    return .{
        position = parent.point(child.position),
        rotation = parent.rotation * child.rotation,
        scale = parent.scale * child.scale,
    };
};
