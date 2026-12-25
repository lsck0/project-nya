//! Triangles made by a function: the solids a scene draws from, and the ones a program builds once for a mesh or anew
//! each frame. Three vertices a triangle, counterclockwise seen from the side it faces.
scope shape;

const .{ arena, convert, list, math } := scope "std";
const .{ Bounds, Vertex } := scope "engine/asset";

pub const Vertices := list.DynamicArray(Vertex);
pub const Built := Result(void, arena.OutOfMemory);

/// Facets around a cylinder or a cone, and around a sphere, whose seams a capsule shares.
pub const ROUND_SEGMENTS: u32 = 16;
pub const SPHERE_SEGMENTS: u32 = 24;
pub const SPHERE_RINGS: u32 = 12;

const WHITE: f32x4 = .{ 1, 1, 1, 1 };

pub const triangle := fn(out: *mut Vertices, a: f32x3, b: f32x3, c: f32x3, color: f32x4 = WHITE) -> Built {
    // A triangle of no area has no way to face and is lit as if it faced nowhere, which nobody sees.
    let normal := math.normalize_or(math.cross(b - a, c - a), .{ 0, 0, 0 });
    out.push(.{ position = a, normal, color })!;
    out.push(.{ position = b, normal, color })!;
    out.push(.{ position = c, normal, color })!;
    return .value;
};

/// `a` is the corner a picture on it has at its bottom left. One normal for all of it, or a cube's edges would round.
pub const quad := fn(out: *mut Vertices, a: f32x3, b: f32x3, c: f32x3, d: f32x3, color: f32x4 = WHITE) -> Built {
    let normal := math.normalize_or(math.cross(b - a, c - a), .{ 0, 0, 0 });
    let corners: Vertex[6] = .{
        .{ position = a, normal, color, uv = .{ 0, 1 } },
        .{ position = b, normal, color, uv = .{ 1, 1 } },
        .{ position = c, normal, color, uv = .{ 1, 0 } },
        .{ position = a, normal, color, uv = .{ 0, 1 } },
        .{ position = c, normal, color, uv = .{ 1, 0 } },
        .{ position = d, normal, color, uv = .{ 0, 0 } },
    };
    out.append(corners[..])!;
    return .value;
};

/// 1 along each side, around the origin.
pub const cube := fn(out: *mut Vertices) -> Built {
    return box(out, .{ 0, 0, 0 }, .{ 0.5, 0.5, 0.5 });
};

/// A box around `center` that reaches `half` along each axis from it, its sides on the axes.
pub const box := fn(out: *mut Vertices, center: f32x3, half: f32x3, color: f32x4 = WHITE) -> Built {
    // For each face its outward axis and its right; up is what stands square to both.
    const FACES: (f32x3, f32x3)[6] = .{
        (f32x3.{ 0, 0, 1 }, f32x3.{ 1, 0, 0 }),
        (f32x3.{ 0, 0, -1 }, f32x3.{ -1, 0, 0 }),
        (f32x3.{ 1, 0, 0 }, f32x3.{ 0, 0, -1 }),
        (f32x3.{ -1, 0, 0 }, f32x3.{ 0, 0, 1 }),
        (f32x3.{ 0, 1, 0 }, f32x3.{ 1, 0, 0 }),
        (f32x3.{ 0, -1, 0 }, f32x3.{ 1, 0, 0 }),
    };
    for (outward, right) in FACES {
        let up := math.cross(outward, right);
        quad(
            out,
            center + (outward - right - up) * half,
            center + (outward + right - up) * half,
            center + (outward + right + up) * half,
            center + (outward - right + up) * half,
            color,
        )!;
    }
    return .value;
};

/// Of radius 1 around the origin.
pub const sphere := fn(out: *mut Vertices) -> Built {
    for ring in 0 .. SPHERE_RINGS {
        for segment in 0 .. SPHERE_SEGMENTS {
            let a := on_sphere(ring, segment);
            let b := on_sphere(ring, segment + 1);
            let c := on_sphere(ring + 1, segment + 1);
            let d := on_sphere(ring + 1, segment);
            for corner in f32x3[6].{ a, b, c, a, c, d } {
                out.push(.{ position = corner, normal = corner })!;
            }
        }
    }
    return .value;
};

const on_sphere := fn(ring: u32, segment: u32) -> f32x3 {
    let down := math.pi * convert.exact(f32, ring) / convert.exact(f32, SPHERE_RINGS);
    let turn := math.tau * convert.exact(f32, segment) / convert.exact(f32, SPHERE_SEGMENTS);
    return .{ math.sin(down) * math.cos(turn), math.cos(down), math.sin(down) * math.sin(turn) };
};

pub const Round := struct {
    from: f32x3;
    to: f32x3;
    /// At `from` and at `to`; one of them 0 makes a cone.
    radius_from: f32;
    radius_to: f32;
    segments: u32 = ROUND_SEGMENTS;
    has_caps: b8 = true;
    color: f32x4 = WHITE;
} requires radius_from >= 0.0 and radius_to >= 0.0 and segments >= 3;

/// Smooth around, its caps flat. Nothing at all between two points that are one.
pub const round := fn(out: *mut Vertices, body: Round) -> Built {
    let axis := body.to - body.from;
    let length := math.length(axis);
    if length <= 0.0 {
        return .value;
    }
    let up := axis / length;
    // Only has to stand off the axis, so an upright one takes x.
    let other: f32x3 = if math.abs(up.y) < 0.9 { .{ 0, 1, 0 } } else { .{ 1, 0, 0 } };
    let across := math.normalize(math.cross(up, other));
    let along := math.cross(up, across);
    // A side that narrows faces a little along the axis.
    let lean := up * (body.radius_from - body.radius_to);
    let color := body.color;
    for segment in 0 .. body.segments {
        let turn := math.tau / convert.exact(f32, body.segments);
        let start := turn * convert.exact(f32, segment);
        // The last facet ends on the first one's numbers, or a seam shows.
        let end := turn * convert.exact(f32, (segment + 1) % body.segments);
        let out_start := across * math.cos(start) + along * math.sin(start);
        let out_end := across * math.cos(end) + along * math.sin(end);
        let normal_start := math.normalize(out_start * length + lean);
        let normal_end := math.normalize(out_end * length + lean);
        let low_start: Vertex = .{ position = body.from + out_start * body.radius_from, normal = normal_start, color };
        let low_end: Vertex = .{ position = body.from + out_end * body.radius_from, normal = normal_end, color };
        let high_start: Vertex = .{ position = body.to + out_start * body.radius_to, normal = normal_start, color };
        let high_end: Vertex = .{ position = body.to + out_end * body.radius_to, normal = normal_end, color };
        for corner in Vertex[6].{ low_start, low_end, high_end, low_start, high_end, high_start } {
            out.push(corner)!;
        }
        if body.has_caps and body.radius_to > 0.0 {
            triangle(out, body.to, high_start.position, high_end.position, color)!;
        }
        if body.has_caps and body.radius_from > 0.0 {
            triangle(out, body.from, low_end.position, low_start.position, color)!;
        }
    }
    return .value;
};

/// A convex outline in the frame's xy plane, counterclockwise, pushed out to either side along z.
pub const prism := fn(
    out: *mut Vertices,
    frame: math.Transform,
    outline: Slice(*f32x2),
    half_thickness: f32,
    color: f32x4 = WHITE,
) -> Built
requires is_convex(outline)
{
    let front := fn(frame: math.Transform, corner: f32x2, depth: f32) -> f32x3 {
        return frame.point(.{ corner, depth });
    };
    for index in 0 .. outline.count {
        let here := outline[index];
        let next := outline[(index + 1) % outline.count];
        quad(
            out,
            front(frame, here, half_thickness),
            front(frame, here, -half_thickness),
            front(frame, next, -half_thickness),
            front(frame, next, half_thickness),
            color,
        )!;
        if index >= 1 and index + 1 < outline.count {
            let first := outline[0];
            triangle(
                out,
                front(frame, first, half_thickness),
                front(frame, here, half_thickness),
                front(frame, next, half_thickness),
                color,
            )!;
            triangle(
                out,
                front(frame, first, -half_thickness),
                front(frame, next, -half_thickness),
                front(frame, here, -half_thickness),
                color,
            )!;
        }
    }
    return .value;
};

/// Whether every turn along it is to the left and it goes round once, which is what a fan of triangles cuts cleanly. A
/// pentagram turns left all the way, and twice around. One with a NaN passes: its sphere is one too, and the scene leaves
/// it out.
pub const is_convex := fn(outline: Slice(*f32x2)) -> b8 {
    if outline.count < 3 {
        return false;
    }
    let mut turned: f32 = 0.0;
    for index in 0 .. outline.count {
        let into := outline[(index + 1) % outline.count] - outline[index];
        let onward := outline[(index + 2) % outline.count] - outline[(index + 1) % outline.count];
        let turn := into.x * onward.y - into.y * onward.x;
        if turn < 0.0 {
            return false;
        }
        turned += math.atan2(turn, math.dot(into, onward));
    }
    return not (turned >= 1.5 * math.tau);
};

pub const ICOSAHEDRON_CORNERS: u32 = 12;

const GOLDEN: f32 = 1.6180339887;
const ICOSAHEDRON_CORNER: f32x3[12] = .{
    .{ -1, GOLDEN, 0 },
    .{ 1, GOLDEN, 0 },
    .{ -1, -GOLDEN, 0 },
    .{ 1, -GOLDEN, 0 },
    .{ 0, -1, GOLDEN },
    .{ 0, 1, GOLDEN },
    .{ 0, -1, -GOLDEN },
    .{ 0, 1, -GOLDEN },
    .{ GOLDEN, 0, -1 },
    .{ GOLDEN, 0, 1 },
    .{ -GOLDEN, 0, -1 },
    .{ -GOLDEN, 0, 1 },
};
const ICOSAHEDRON_FACE: u32x3[20] = .{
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

/// Twenty faces, each corner as far from the middle as its share says: a rock.
pub const icosahedron := fn(
    out: *mut Vertices,
    frame: math.Transform,
    shares: ?f32[ICOSAHEDRON_CORNERS] = .none,
    color: f32x4 = WHITE,
) -> Built {
    let mut corners: f32x3[12] = ICOSAHEDRON_CORNER;
    for index in 0 .. 12 {
        let share := if let .some(given) := shares { given[index] } else { 1.0 };
        corners[index] = frame.point(math.normalize(corners[index]) * share);
    }
    for face in ICOSAHEDRON_FACE {
        let a := corners[face.x];
        let b := corners[face.y];
        let c := corners[face.z];
        // Uneven corners can tip a face over, so it is wound by where it lies from the middle.
        let is_out := math.dot(math.cross(b - a, c - a), (a + b + c) / 3.0 - frame.position) > 0.0;
        triangle(out, a, if is_out { b } else { c }, if is_out { c } else { b }, color)!;
    }
    return .value;
};

/// A strip from one point to another whose face turns to the eye: a tracer, a drop of rain. Nothing where the eye looks
/// along it.
pub const streak := fn(
    out: *mut Vertices,
    eye: f32x3,
    from: f32x3,
    to: f32x3,
    thickness: f32,
    color: f32x4 = WHITE,
) -> Built {
    let square := math.cross(eye - from, to - from);
    let span := math.length(square);
    if span > 0.0 {
        let side := square * (0.5 * thickness / span);
        quad(out, from - side, to - side, to + side, from + side, color)!;
    }
    return .value;
};

/// Ground from a grid of points, row by row. Each cell is cut along the diagonal whose ends differ less in height, so a
/// saddle does not fold the wrong way. Faces look up where rows step along x and columns along z.
pub const ground := fn(out: *mut Vertices, grid: Slice(*Vertex), columns: u64) -> Built
requires columns >= 2 and grid.count >= columns * 2 and grid.count % columns == 0
{
    for row in 0 .. grid.count / columns - 1 {
        for column in 0 .. columns - 1 {
            let a := grid[row * columns + column];
            let b := grid[row * columns + column + 1];
            let c := grid[(row + 1) * columns + column + 1];
            let d := grid[(row + 1) * columns + column];
            let cuts_from_a := math.abs(a.position.y - c.position.y) <= math.abs(b.position.y - d.position.y);
            let corners: Vertex[6] = if cuts_from_a { .{ a, b, c, a, c, d } } else { .{ a, b, d, b, c, d } };
            out.append(corners[..])!;
        }
    }
    return .value;
};

/// Stands a mesh of these bounds `height` tall with its feet at `at`.
pub const Bounds.standing := fn(bounds: *Bounds, height: f32, at: f32x3) -> math.Transform
requires bounds.high.y > bounds.low.y
{
    let scale := height / (bounds.high.y - bounds.low.y);
    let middle := (bounds.low + bounds.high) * 0.5;
    return .{ position = at - f32x3.{ middle.x, bounds.low.y, middle.z } * scale, scale = .{ scale, scale, scale } };
};
