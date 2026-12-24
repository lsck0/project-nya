//! Shapes in two and three dimensions and what is asked of them, indices that find one among thousands, curves, tiles
//! and ground.
//!
//! ```nya
//! const .{ Box3, Ray, Sphere } := scope "std/geometry";
//! let crate := Box3.from_center(position, .{ 0.5, 0.5, 0.5 });
//! if let .some(distance) := Ray(f32x3).{ origin = eye, direction = gaze }.entry(crate, 100.0) {
//!     look_at(eye + gaze * distance);
//! }
//! ```
//!
//! A shape is generic over its vector, `f32x2` and `f32x3` or their `f64` twins, and closed: a point on its surface is
//! in it, and two that touch overlap. A shape that holds no point is empty: nothing hits it, overlaps it or is near it.
//! The half open rectangles of a screen are `std/rect`'s.
//!
//! Nothing here traps on a number. What a NaN or an infinity spoils is empty, is missed, or is a NaN again.
scope geometry;

const .{ convert, math, meta, rect } := scope "std";

pub const height := scope "std/geometry/height";
pub const spatial := scope "std/geometry/spatial";
pub const spline := scope "std/geometry/spline";
pub const tile := scope "std/geometry/tile";

/// (1 + sqrt(5)) / 2. Steps of `golden_ratio - 1` around a circle put each next point furthest from those before it.
pub const golden_ratio := 1.61803398874989484820458683436563811772030917980576;

/// The direction given where there is no other.
const UP: f32x3 = .{ 0.0, 1.0, 0.0 };

// BOX

/// Every point from `low` to `high` on each axis. The default holds none, and is where `hull` starts a bound.
pub const Box := struct(V: type) {
    low: V = meta.zero(V) + V.Lane.infinity;
    high: V = meta.zero(V) - V.Lane.infinity;
};

pub const Box2 := Box(f32x2);
pub const Box3 := Box(f32x3);

pub const Box.from_center := fn(center: $V, half_size: V) -> Box(V) {
    return .{ low = center - half_size, high = center + half_size };
};

/// The smallest box around all of them but those with a NaN, the empty one for none.
pub const Box.from_points := fn(points: Slice(*$V)) -> Box(V) {
    let mut bounds: Box(V) = .{};
    for point in points {
        bounds = bounds.hull(Box(V).{ low = *point, high = *point });
    }
    return bounds;
};

/// With the far edges in it, which the rectangle leaves out.
pub const Box.from_rect := fn(area: rect.Rect) -> Box2 {
    return .{ low = area.near(), high = area.far() };
};

/// Holds no point: `low` past `high` on some axis, or a NaN in either.
pub const Box.is_empty := fn(box: Box($V)) -> b8 {
    // Asked for what holds, so a NaN is empty.
    return not math.all(math.lanes_less_equal(box.low, box.high));
};

pub const Box.center := fn(box: Box($V)) -> V {
    // Halved first, so that the sum of two far corners is no infinity.
    return box.low * 0.5 + box.high * 0.5;
};

pub const Box.size := fn(box: Box($V)) -> V {
    return box.high - box.low;
};

pub const Box.contains := fn(box: Box($V), point: V) -> b8 {
    return math.all(math.lanes_less_equal(box.low, point)) and math.all(math.lanes_less_equal(point, box.high));
};

pub const Box.overlaps := fn(box: Box($V), other: Box(V)) -> b8 {
    return not box.is_empty()
        and not other.is_empty()
        and math.all(math.lanes_less_equal(box.low, other.high))
        and math.all(math.lanes_less_equal(other.low, box.high));
};

/// The smallest box around both. An empty one counts for nothing.
pub const Box.hull := fn(box: Box($V), other: Box(V)) -> Box(V) {
    if other.is_empty() {
        return box;
    }
    if box.is_empty() {
        return other;
    }
    return .{ low = math.min(box.low, other.low), high = math.max(box.high, other.high) };
};

/// Its perimeter in two dimensions, its surface area in three, 0 when empty: how likely a random line is to meet it.
pub const Box.surface := fn(box: Box($V)) -> V.Lane {
    if box.is_empty() {
        return 0;
    }
    let size := box.size();
    let mut total: V.Lane = 0;
    for normal in 0 .. math.lanes_count(V) {
        let mut face: V.Lane = 1;
        for axis in 0 .. math.lanes_count(V) {
            if axis != normal {
                face *= size[axis];
            }
        }
        total += face;
    }
    return total * 2;
};

/// `point` itself inside, and else the nearest point of the surface. An empty box has none: ask `is_empty` first.
pub const Box.closest := fn(box: Box($V), point: V) -> V {
    return math.max(box.low, math.min(point, box.high));
};

/// From `point` to the box: 0 inside, an infinity to an empty box, and a NaN from a point with one.
pub const Box.distance_squared := fn(box: Box($V), point: V) -> V.Lane {
    if box.is_empty() {
        return V.Lane.infinity;
    }
    let mut outside := meta.zero(V);
    for axis in 0 .. math.lanes_count(V) {
        // On an infinite side the difference would be a NaN for a point that is in the box.
        if not (box.low[axis] <= point[axis] and point[axis] <= box.high[axis]) {
            outside[axis] = math.max(box.low[axis] - point[axis], point[axis] - box.high[axis]);
        }
    }
    return math.dot(outside, outside);
};

/// How far apart the two are on each axis, 0 on one where they overlap, and an infinity on every one where either is
/// empty.
pub const Box.gap := fn(box: Box($V), other: Box(V)) -> V {
    if box.is_empty() or other.is_empty() {
        return meta.zero(V) + V.Lane.infinity;
    }
    let mut apart := meta.zero(V);
    for axis in 0 .. math.lanes_count(V) {
        if other.low[axis] > box.high[axis] {
            apart[axis] = other.low[axis] - box.high[axis];
        } else if box.low[axis] > other.high[axis] {
            apart[axis] = box.low[axis] - other.high[axis];
        }
    }
    return apart;
};

pub const Box.distance := fn(box: Box($V), other: Box(V)) -> V.Lane {
    return math.length(box.gap(other));
};

/// `amount` more at both ends of each axis, or less where it is negative, which may leave the empty box. An empty one
/// stays empty.
pub const Box.expanded := fn(box: Box($V), amount: V) -> Box(V) {
    let grown: Box(V) = .{ low = box.low - amount, high = box.high + amount };
    // Never the inverted box itself, which a later `expanded` would turn into one that holds something.
    return if box.is_empty() or grown.is_empty() { .{} } else { grown };
};

pub const Box.moved := fn(box: Box($V), offset: V) -> Box(V) {
    return .{ low = box.low + offset, high = box.high + offset };
};

/// Itself. With `overlaps` it is what an index of `spatial` asks of a region, so a shape with both can be a query.
pub const Box.bounds := fn(box: Box($V)) -> Box(V) {
    return box;
};

// SPHERE

/// Every point at most `radius` from the centre: a disc in two dimensions, and none for a radius below zero. A radius
/// whose square is past the lane type, from about 1.8e19 on in `f32`, holds everything.
pub const Sphere := struct(V: type) {
    center: V;
    radius: V.Lane;
};

pub const Sphere.contains := fn(sphere: Sphere($V), point: V) -> b8 {
    let offset := point - sphere.center;
    return sphere.radius >= 0 and math.dot(offset, offset) <= sphere.radius * sphere.radius;
};

pub const Sphere.overlaps := fn(sphere: Sphere($V), box: Box(V)) -> b8 {
    return sphere.radius >= 0
        and not box.is_empty()
        and box.distance_squared(sphere.center) <= sphere.radius * sphere.radius;
};

pub const Sphere.bounds := fn(sphere: Sphere($V)) -> Box(V) {
    return Box.from_center(sphere.center, meta.zero(V) + sphere.radius);
};

// ELLIPSOID

/// A sphere stretched along the axes, y being up. One with a radius of zero or below has no surface to ask about.
pub const Ellipsoid := struct {
    center: f32x3;
    radii: f32x3;
};

/// The point of the surface that lies in `direction` from the centre: the topmost for a direction of zero.
pub const Ellipsoid.surface := fn(ellipsoid: Ellipsoid, direction: f32x3) -> f32x3 {
    return ellipsoid.center + math.normalize_or(direction / ellipsoid.radii, UP) * ellipsoid.radii;
};

/// Which way the surface faces at one of its points, and up at the centre, which is none.
pub const Ellipsoid.normal := fn(ellipsoid: Ellipsoid, surface: f32x3) -> f32x3 {
    // Divided twice and not by the square, which is an infinity or zero long before the radius is.
    return math.normalize_or((surface - ellipsoid.center) / ellipsoid.radii / ellipsoid.radii, UP);
};

/// The upper surface over a point of the ground: its height, and its slope along x in radians. Past the rim, and
/// where there is no surface at all, it is level and as high as the centre.
pub const Ellipsoid.top := fn(ellipsoid: Ellipsoid, ground: struct { x: f32; z: f32; }) -> struct {
    height: f32;
    slope: f32;
} {
    let radii := ellipsoid.radii;
    let along := (ground.x - ellipsoid.center.x) / radii.x;
    let across := (ground.z - ellipsoid.center.z) / radii.z;
    let inside := 1.0 - along * along - across * across;
    // Asked for what holds, so a NaN is past the rim.
    if not (math.all(math.lanes_greater(radii, f32x3.{ 0.0, 0.0, 0.0 })) and inside >= 0.0) {
        return .{ height = ellipsoid.center.y, slope = 0.0 };
    }
    let rise := math.sqrt(inside);
    return .{ height = ellipsoid.center.y + radii.y * rise, slope = math.atan2(-radii.y * along / radii.x, rise) };
};

// RAY

/// Distances along a ray count in lengths of `direction`, which need not be 1: with a velocity they are times.
pub const Ray := struct(V: type) {
    origin: V;
    direction: V;
};

pub const Ray.at := fn(ray: Ray($V), distance: V.Lane) -> V {
    return ray.origin + ray.direction * distance;
};

/// Where the ray is inside the box, no further than `within`. A start inside is an entry at 0. `.none` for an empty box
/// and for a direction that is not finite.
pub const Ray.span := fn(ray: Ray($V), box: Box(V), within: V.Lane) -> ?struct { enter: V.Lane; leave: V.Lane; } {
    if box.is_empty() or not math.is_finite(ray.direction) {
        return .none;
    }
    let mut enter: V.Lane = 0;
    let mut leave := within;
    for axis in 0 .. math.lanes_count(V) {
        let below := box.low[axis] - ray.origin[axis];
        let above := box.high[axis] - ray.origin[axis];
        if ray.direction[axis] == 0 {
            // Never moving on this axis, it is between the two planes always or never.
            if not (below <= 0 and above >= 0) {
                return .none;
            }
            continue;
        }
        let first := below / ray.direction[axis];
        let second := above / ray.direction[axis];
        enter = math.max(enter, math.min(first, second));
        leave = math.min(leave, math.max(first, second));
        // Both are an infinity where the box is further off than the lane type counts.
        if not (enter <= leave and enter < V.Lane.infinity) {
            return .none;
        }
    }
    return .some(.{ enter, leave });
};

/// How far to the box, 0 from inside it, or `.none` where the ray misses it or meets it past `within`.
pub const Ray.entry := fn(ray: Ray($V), box: Box(V), within: V.Lane = V.Lane.infinity) -> ?V.Lane {
    let .some(span) := ray.span(box, within) else {
        return .none;
    };
    return .some(span.enter);
};

/// In `f64` throughout, so a start far away sees the sphere as well as `f32` can place the ray, and a radius past
/// 1.8e19 is still one.
pub const Ray.entry := fn(ray: Ray($V), sphere: Sphere(V), within: V.Lane = V.Lane.infinity) -> ?V.Lane {
    if not (sphere.radius >= 0) {
        return .none;
    }
    let mut offset_square: f64 = 0.0;
    let mut speed_square: f64 = 0.0;
    let mut approach: f64 = 0.0;
    for axis in 0 .. math.lanes_count(V) {
        let offset := convert.round_nearest(f64, ray.origin[axis]) - convert.round_nearest(f64, sphere.center[axis]);
        let speed := convert.round_nearest(f64, ray.direction[axis]);
        offset_square += offset * offset;
        speed_square += speed * speed;
        approach -= offset * speed;
    }
    let radius_square := convert.round_nearest(f64, sphere.radius) * convert.round_nearest(f64, sphere.radius);
    let outside := offset_square - radius_square;
    if outside <= 0.0 {
        return .some(0);
    }
    if not (approach > 0.0 and speed_square > 0.0) {
        return .none;
    }
    // How near the ray comes to the centre, measured at that place. As the difference of two squares it would cancel
    // for a far start, and hit spheres it misses.
    let mut miss_square: f64 = 0.0;
    for axis in 0 .. math.lanes_count(V) {
        let offset := convert.round_nearest(f64, ray.origin[axis]) - convert.round_nearest(f64, sphere.center[axis]);
        let nearest := offset + convert.round_nearest(f64, ray.direction[axis]) * (approach / speed_square);
        miss_square += nearest * nearest;
    }
    if not (miss_square <= radius_square) {
        return .none;
    }
    // The near root as the quotient whose sum does not cancel.
    let near_root := outside / (approach + math.sqrt(speed_square * (radius_square - miss_square)));
    let distance := convert.round_nearest(V.Lane, near_root);
    return if distance <= within and distance < V.Lane.infinity { .some(distance) } else { .none };
};

// ICOSAHEDRON

/// The corners of the regular icosahedron, on three golden rectangles, each sqrt(1 + golden_ratio^2) from the centre.
pub const ICOSAHEDRON_CORNERS: f32x3[12] = .{
    .{ -1, golden_ratio, 0 },
    .{ 1, golden_ratio, 0 },
    .{ -1, -golden_ratio, 0 },
    .{ 1, -golden_ratio, 0 },
    .{ 0, -1, golden_ratio },
    .{ 0, 1, golden_ratio },
    .{ 0, -1, -golden_ratio },
    .{ 0, 1, -golden_ratio },
    .{ golden_ratio, 0, -1 },
    .{ golden_ratio, 0, 1 },
    .{ -golden_ratio, 0, -1 },
    .{ -golden_ratio, 0, 1 },
};

/// Three corners each, counter-clockwise from outside.
pub const ICOSAHEDRON_FACES: u32[20][3] = .{
    .{ 0, 11, 5 },
    .{ 0, 5, 1 },
    .{ 0, 1, 7 },
    .{ 0, 7, 10 },
    .{ 0, 10, 11 },
    .{ 1, 5, 9 },
    .{ 5, 11, 4 },
    .{ 11, 10, 2 },
    .{ 10, 7, 6 },
    .{ 7, 1, 8 },
    .{ 3, 9, 4 },
    .{ 3, 4, 2 },
    .{ 3, 2, 6 },
    .{ 3, 6, 8 },
    .{ 3, 8, 9 },
    .{ 4, 9, 5 },
    .{ 2, 4, 11 },
    .{ 6, 2, 10 },
    .{ 8, 6, 7 },
    .{ 9, 8, 1 },
};
