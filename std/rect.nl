//! Rectangles and circles on a surface that is laid out and pointed at: a screen, a page, a sheet of sprites. Both are
//! half open, a rectangle holding its near edges and not its far ones, so of two buttons side by side only one is ever
//! under the pointer. The closed shapes a space is measured with are `std/geometry`'s.
scope rect;

const math := scope "std/math";

/// By its corner of least `x` and `y`, the top left where y points down, and its size.
pub const Rect := struct {
    x: f32 = 0.0;
    y: f32 = 0.0;
    width: f32 = 0.0;
    height: f32 = 0.0;
};

/// Two opposite corners, in either order.
pub const Rect.from_corners := fn(first: f32x2, second: f32x2) -> Rect {
    let near := math.min(first, second);
    let far := math.max(first, second);
    return .{ x = near.x, y = near.y, width = far.x - near.x, height = far.y - near.y };
};

pub const Rect.from_center := fn(center: f32x2, size: f32x2) -> Rect {
    let near := center - size * 0.5;
    return .{ x = near.x, y = near.y, width = size.x, height = size.y };
};

/// The corner that is in it.
pub const Rect.near := fn(area: Rect) -> f32x2 {
    return .{ area.x, area.y };
};

/// The corner across, the first point past both far edges.
pub const Rect.far := fn(area: Rect) -> f32x2 {
    return .{ area.x + area.width, area.y + area.height };
};

pub const Rect.size := fn(area: Rect) -> f32x2 {
    return .{ area.width, area.height };
};

pub const Rect.center := fn(area: Rect) -> f32x2 {
    return area.near() + area.size() * 0.5;
};

/// No width or no height, or less. An empty rectangle holds nothing, overlaps nothing and is in nothing.
pub const Rect.is_empty := fn(area: Rect) -> b8 {
    // Asked for what holds, so a size that is a NaN is empty.
    return not (area.width > 0.0 and area.height > 0.0);
};

pub const Rect.area := fn(area: Rect) -> f32 {
    return if area.is_empty() { 0.0 } else { area.width * area.height };
};

pub const Rect.contains := fn(area: Rect, point: f32x2) -> b8 {
    let far := area.far();
    return point.x >= area.x and point.x < far.x and point.y >= area.y and point.y < far.y;
};

/// All of `inner`, whose far edges may lie on this one's.
pub const Rect.contains := fn(area: Rect, inner: Rect) -> b8 {
    let far := area.far();
    let inner_far := inner.far();
    return not inner.is_empty()
        and inner.x >= area.x
        and inner.y >= area.y
        and inner_far.x <= far.x
        and inner_far.y <= far.y;
};

/// Whether some point is in both. Edges that only touch share none.
pub const Rect.overlaps := fn(area: Rect, other: Rect) -> b8 {
    return not area.is_empty() and not other.is_empty() and not area.intersection(other).is_empty();
};

/// The part in both, empty where there is none.
pub const Rect.intersection := fn(area: Rect, other: Rect) -> Rect {
    let near := math.max(area.near(), other.near());
    let far := math.min(area.far(), other.far());
    // A negative size would hold the gap between the two, and `hull` or `expanded` would make a rectangle of it.
    return .{ x = near.x, y = near.y, width = math.max(far.x - near.x, 0.0), height = math.max(far.y - near.y, 0.0) };
};

/// The smallest rectangle around both. An empty one counts for nothing, so a bound grows in a loop from `.{}`.
pub const Rect.hull := fn(area: Rect, other: Rect) -> Rect {
    if other.is_empty() {
        return if area.is_empty() { .{} } else { area };
    }
    if area.is_empty() {
        return other;
    }
    if area.contains(other) {
        return area;
    }
    if other.contains(area) {
        return other;
    }
    let near := math.min(area.near(), other.near());
    let far := math.max(area.far(), other.far());
    return .{ x = near.x, y = near.y, width = extent_reaching(near.x, far.x), height = extent_reaching(near.y, far.y) };
};

/// The size that leads from `near` to `far` and, since `far - near` and the way back both round, not short of it.
const extent_reaching := fn(near: f32, far: f32) -> f32 {
    let mut extent := far - near;
    while near + extent < far limit iterations 4 {
        extent += math.max(extent * f32.epsilon, f32.from_bits(1));
    }
    return extent;
};

/// `amount` more on every side, or less where it is negative, which may empty it.
pub const Rect.expanded := fn(area: Rect, amount: f32) -> Rect {
    return .{
        x = area.x - amount,
        y = area.y - amount,
        width = area.width + amount * 2.0,
        height = area.height + amount * 2.0,
    };
};

pub const Rect.moved := fn(area: Rect, offset: f32x2) -> Rect {
    return .{ x = area.x + offset.x, y = area.y + offset.y, width = area.width, height = area.height };
};

/// `point` itself inside, and past an edge the nearest point of that edge.
pub const Rect.closest := fn(area: Rect, point: f32x2) -> f32x2
requires area.width >= 0.0 and area.height >= 0.0
{
    return math.clamp(point, area.near() ..= area.far());
};

/// Without its rim, so with a radius of zero nothing at all.
pub const Circle := struct {
    center: f32x2 = .{ 0.0, 0.0 };
    radius: f32 = 0.0;
};

pub const Circle.contains := fn(circle: Circle, point: f32x2) -> b8 {
    let offset := point - circle.center;
    return circle.radius > 0.0 and math.dot(offset, offset) < circle.radius * circle.radius;
};

pub const Circle.overlaps := fn(circle: Circle, other: Circle) -> b8 {
    let offset := other.center - circle.center;
    let reach := circle.radius + other.radius;
    return circle.radius > 0.0 and other.radius > 0.0 and math.dot(offset, offset) < reach * reach;
};

pub const Circle.overlaps := fn(circle: Circle, area: Rect) -> b8 {
    // A corner that is a NaN is nowhere, and nothing is nearest to it.
    let is_placed := math.all(math.lanes_less_equal(area.near(), area.far()));
    return is_placed and not area.is_empty() and circle.contains(area.closest(circle.center));
};

pub const Circle.bounds := fn(circle: Circle) -> Rect {
    return Rect.from_center(circle.center, .{ circle.radius * 2.0, circle.radius * 2.0 });
};
