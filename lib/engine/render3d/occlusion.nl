//! Walls hide what stands behind them: a small depth picture of the biggest occluders, drawn on the CPU, that a sphere
//! is tested against before anything is recorded for it.
//!
//! It errs toward drawing. An occluder claims only the pixels it covers whole, at the farthest depth it has there; a
//! sphere is hidden only where every pixel of its box holds a nearer claim.
scope occlusion;

const .{ convert, math, meta } := scope "std";

pub const WIDTH: s32 = 160;
pub const HEIGHT: s32 = 90;

/// The side of a tile, whose farthest claim lets a test skip its pixels.
const TILE: s32 = 10;
const TILES_WIDE: s32 = 16;
const TILES_HIGH: s32 = 9;

/// A sphere over more pixels than this is taken as visible, since a thing that near is rarely hidden and the scan is
/// what a test costs.
const QUERY_PIXELS_MAX: s32 = 1440;

const EPSILON: f32 = 1e-6;

/// How a scene fared since `begin`.
pub const Statistics := struct {
    /// Quads submitted, and those that claimed a pixel.
    occluders: u32 = 0;
    occluders_drawn: u32 = 0;
    tests: u32 = 0;
    hidden: u32 = 0;
    /// Tests given up for covering too many pixels.
    abandoned: u32 = 0;
};

/// 58 KiB, so it lives in an arena of the level, not on a stack.
pub const Occlusion := struct {
    view_projection: f32x4x4;
    /// The nearest claim of each pixel, row 0 at the top; 1 is the far plane, nothing claimed.
    depth: f32[WIDTH * HEIGHT];
    farthest: f32[TILES_WIDE * TILES_HIGH];
    /// Of any claim; what is nearer than it is visible without a scan.
    nearest_claim: f32;
    /// Which corner of a box is nearest the eye: bit 0 takes the high x, bit 1 the high y, bit 2 the high z.
    nearest_corner: u32;
    statistics: Statistics;
};

const Projected := struct {
    x: f32;
    y: f32;
    depth: f32;
};

const Pixels := struct {
    left: s32;
    right: s32;
    top: s32;
    bottom: s32;
};

const position := fn(x: s32, y: s32, width: s32) -> u32 {
    return convert.exact(u32, y * width + x);
};

/// Forgets the last scene. Everything is visible until an occluder is drawn.
pub const Occlusion.begin := fn(occlusion: *mut Occlusion, view_projection: f32x4x4) {
    for claim in occlusion.depth[..] {
        *claim = 1.0;
    }
    for claim in occlusion.farthest[..] {
        *claim = 1.0;
    }
    let rows := math.transpose(view_projection);
    // Depth falls toward the eye along the row of w, or of z where w is constant, as under an orthographic lens.
    let slope := if math.length(rows[3].xyz) > 0.0 { rows[3].xyz } else { rows[2].xyz };
    let mut corner: u32 = 0;
    for axis in u32.(0) .. 3 {
        if slope[axis] < 0.0 {
            corner = corner | (u32.(1) << axis);
        }
    }
    occlusion.view_projection = view_projection;
    occlusion.nearest_claim = 1.0;
    occlusion.nearest_corner = corner;
    occlusion.statistics = .{};
};

/// `.none` behind the eye.
const project := fn(clip: f32x4) -> ?Projected {
    if clip.w <= EPSILON {
        return .none;
    }
    let inverse := 1.0 / clip.w;
    return .some(
        .{
            x = (clip.x * inverse * 0.5 + 0.5) * convert.exact(f32, WIDTH),
            y = (0.5 - clip.y * inverse * 0.5) * convert.exact(f32, HEIGHT),
            depth = clip.z * inverse,
        },
    );
};

/// Clamped while still a float, since a corner grazing the eye's plane projects past any integer.
const pixel := fn(coordinate: f32, range: RangeInclusive(f32)) -> s32 {
    return convert.saturate(s32, math.clamp(coordinate, range));
};

/// Twice the signed area of the triangle, which is also which side of the edge `(from, onto)` the point is on.
const edge := fn(from: Projected, onto: Projected, x: f32, y: f32) -> f32 {
    return (onto.x - from.x) * (y - from.y) - (onto.y - from.y) * (x - from.x);
};

/// Claims what the convex quad `a`, `b`, `c`, `d` covers. Either winding serves. One with a corner behind the eye is
/// left out whole.
pub const Occlusion.quad := fn(occlusion: *mut Occlusion, a: f32x3, b: f32x3, c: f32x3, d: f32x3) {
    occlusion.statistics.occluders += 1;
    let corners: f32x3[4] = .{ a, b, c, d };
    let mut points: Projected[4] = meta.zero(Projected[4]);
    for corner in 0 .. 4 {
        let .some(projected) := project(occlusion.view_projection * f32x4.{ corners[corner], 1 }) else {
            return;
        };
        points[corner] = projected;
    }
    if occlusion.convex(points) {
        occlusion.statistics.occluders_drawn += 1;
    }
};

/// The faces of a box as its corners' numbers, whose bits choose the high x, y and z.
const FACES: u8[4][6] = .{
    .{ 0, 2, 6, 4 },
    .{ 1, 5, 7, 3 },
    .{ 0, 4, 5, 1 },
    .{ 2, 3, 7, 6 },
    .{ 0, 1, 3, 2 },
    .{ 4, 6, 7, 5 },
};

/// Claims a box along the world's axes: the faces that turn to `eye`, three at most.
pub const Occlusion.box := fn(occlusion: *mut Occlusion, low: f32x3, high: f32x3, eye: f32x3) {
    let outside: f32[6] = .{
        low.x - eye.x,
        eye.x - high.x,
        low.y - eye.y,
        eye.y - high.y,
        low.z - eye.z,
        eye.z - high.z,
    };
    for face in 0 .. 6 {
        if outside[face] <= 0.0 {
            continue;
        }
        let corners := FACES[face];
        occlusion.quad(
            box_corner(low, high, corners[0]),
            box_corner(low, high, corners[1]),
            box_corner(low, high, corners[2]),
            box_corner(low, high, corners[3]),
        );
    }
};

const box_corner := fn(low: f32x3, high: f32x3, corner: u32) -> f32x3 {
    return .{
        if (corner & 1) != 0 { high.x } else { low.x },
        if (corner & 2) != 0 { high.y } else { low.y },
        if (corner & 4) != 0 { high.z } else { low.z },
    };
};

/// Whether any pixel was claimed.
const Occlusion.convex := fn(occlusion: *mut Occlusion, submitted: Projected[4]) -> b8 {
    let mut points := submitted;
    let mut area: f32 = 0.0;
    for corner in 0 .. 4 {
        let next := (corner + 1) % 4;
        area += points[corner].x * points[next].y - points[next].x * points[corner].y;
    }
    if area < 0.0 {
        points = .{ points[3], points[2], points[1], points[0] };
    }
    // Three corners that span a triangle give the plane its depth.
    let mut second: u32 = 1;
    let mut plane := edge(points[0], points[1], points[2].x, points[2].y);
    if math.abs(plane) <= EPSILON {
        second = 2;
        plane = edge(points[0], points[2], points[3].x, points[3].y);
    }
    if math.abs(plane) <= EPSILON {
        return false;
    }
    let covering: Covering = .{ points, first = points[0], middle = points[second], last = points[second + 1], plane };

    let mut low: f32x2 = .{ covering.first.x, covering.first.y };
    let mut high := low;
    for point in points[..] {
        low = math.min(low, f32x2.{ point.x, point.y });
        high = math.max(high, f32x2.{ point.x, point.y });
    }
    let covered := pixels_of(low, high, 0.0);
    if covered.left >= covered.right or covered.top >= covered.bottom {
        return false;
    }

    let mut claimed := false;
    let mut nearest_claim := occlusion.nearest_claim;
    // The corners of a row of pixels are the corners of the row above or below, so each lattice point is worked out once,
    // and a row of them is kept while the row of pixels between it and the next is read.
    let mut above := meta.zero(Row);
    let mut below := meta.zero(Row);
    covering.row_fill(&mut above, covered.top, covered.left, covered.right);
    for y in covered.top .. covered.bottom {
        covering.row_fill(&mut below, y + 1, covered.left, covered.right);
        for x in covered.left .. covered.right {
            let column := convert.exact(u64, x - covered.left);
            // All four corners inside, or the pixel is not covered whole.
            let is_covered := above.is_inside[column] and above.is_inside[column + 1] and below.is_inside[column]
                and below.is_inside[column + 1];
            if not is_covered {
                continue;
            }
            let farthest := math.max(
                math.max(math.max(above.depth[column], above.depth[column + 1]), below.depth[column]),
                below.depth[column + 1],
            );
            let claim := &mut occlusion.depth[position(x, y, WIDTH)];
            *claim = math.min(*claim, farthest);
            nearest_claim = math.min(nearest_claim, farthest);
            claimed = true;
        }
        above = below;
    }
    occlusion.nearest_claim = nearest_claim;
    if claimed {
        occlusion.tiles_refit(covered);
    }
    return claimed;
};

/// A quad with the corners in order and the three that give its plane its depth.
const Covering := struct {
    points: Projected[4];
    first: Projected;
    middle: Projected;
    last: Projected;
    /// Twice the area of the triangle of those three.
    plane: f32;
};

/// The corners of the pixels along one line of the picture, from `left` to `right`: whether the quad covers each, and
/// how deep its plane is there.
const Row := struct {
    is_inside: b8[WIDTH + 1];
    depth: f32[WIDTH + 1];
};

/// A point is inside where it is on no outer side of any edge.
const Covering.row_fill := fn(covering: *Covering, row: *mut Row, y: s32, left: s32, right: s32) {
    let at_y := convert.exact(f32, y);
    for x in left ..= right {
        let column := convert.exact(u64, x - left);
        let at_x := convert.exact(f32, x);
        row.is_inside[column] = false;
        for side in 0 .. 4 {
            if edge(covering.points[side], covering.points[(side + 1) % 4], at_x, at_y) < 0.0 {
                break;
            }
            if side == 3 {
                row.is_inside[column] = true;
            }
        }
        if row.is_inside[column] {
            row.depth[column] = (edge(covering.middle, covering.last, at_x, at_y) * covering.first.depth
                + edge(covering.last, covering.first, at_x, at_y) * covering.middle.depth
                + edge(covering.first, covering.middle, at_x, at_y) * covering.last.depth) / covering.plane;
        }
    }
};

/// The pixels between two corners, kept `margin` past the picture so what lies outside still reads as outside.
const pixels_of := fn(low: f32x2, high: f32x2, margin: f32) -> Pixels {
    let across := -margin ..= convert.exact(f32, WIDTH) + margin;
    let down := -margin ..= convert.exact(f32, HEIGHT) + margin;
    return .{
        left = pixel(math.floor(low.x), across),
        right = pixel(math.ceil(high.x), across),
        top = pixel(math.floor(low.y), down),
        bottom = pixel(math.ceil(high.y), down),
    };
};

const Occlusion.tiles_refit := fn(occlusion: *mut Occlusion, touched: Pixels) {
    for tile_y in math.div_floor(touched.top, TILE) .. math.div_floor(touched.bottom - 1, TILE) + 1 {
        for tile_x in math.div_floor(touched.left, TILE) .. math.div_floor(touched.right - 1, TILE) + 1 {
            let mut farthest: f32 = 0.0;
            for y in tile_y * TILE .. (tile_y + 1) * TILE {
                for x in tile_x * TILE .. (tile_x + 1) * TILE {
                    farthest = math.max(farthest, occlusion.depth[position(x, y, WIDTH)]);
                }
            }
            occlusion.farthest[position(tile_x, tile_y, TILES_WIDE)] = farthest;
        }
    }
};

pub const Occlusion.hides := fn(occlusion: *mut Occlusion, center: f32x3, radius: f32) -> b8 {
    occlusion.statistics.tests += 1;
    let matrix := occlusion.view_projection;
    // Projection is linear in clip space, so the centre is projected once and each corner of the sphere's box is it
    // plus or minus the matrix's columns.
    let middle := matrix * f32x4.{ center, 1 };
    let right := matrix[0] * radius;
    let above := matrix[1] * radius;
    let toward := matrix[2] * radius;

    let mut low: f32x2 = .{ 0, 0 };
    let mut high: f32x2 = .{ 0, 0 };
    let mut nearest: f32 = 1.0;
    for step in u32.(0) .. 8 {
        let corner := step ^ occlusion.nearest_corner;
        let clip := middle
            + (if (corner & 1) != 0 { right } else { -right })
            + (if (corner & 2) != 0 { above } else { -above })
            + (if (corner & 4) != 0 { toward } else { -toward });
        let .some(projected) := project(clip) else {
            return false;
        };
        let at: f32x2 = .{ projected.x, projected.y };
        if step == 0 {
            // At or nearer than every claim: most tests in an open scene end here.
            if projected.depth <= occlusion.nearest_claim {
                return false;
            }
            low = at;
            high = at;
            nearest = projected.depth;
        } else {
            low = math.min(low, at);
            high = math.max(high, at);
            nearest = math.min(nearest, projected.depth);
        }
    }
    let tested := pixels_of(low, high, 1.0);
    // Nothing is claimed outside the picture, so what reaches past its edge is visible there.
    if tested.left < 0 or tested.top < 0 or tested.right > WIDTH or tested.bottom > HEIGHT {
        return false;
    }
    if tested.left >= tested.right or tested.top >= tested.bottom {
        return false;
    }
    if (tested.right - tested.left) * (tested.bottom - tested.top) > QUERY_PIXELS_MAX {
        occlusion.statistics.abandoned += 1;
        return false;
    }
    if not occlusion.is_behind(tested, nearest) {
        return false;
    }
    occlusion.statistics.hidden += 1;
    return true;
};

const Occlusion.is_behind := fn(occlusion: *Occlusion, tested: Pixels, nearest: f32) -> b8 {
    for tile_y in math.div_floor(tested.top, TILE) .. math.div_floor(tested.bottom - 1, TILE) + 1 {
        for tile_x in math.div_floor(tested.left, TILE) .. math.div_floor(tested.right - 1, TILE) + 1 {
            if nearest > occlusion.farthest[position(tile_x, tile_y, TILES_WIDE)] {
                continue;
            }
            for y in math.max(tile_y * TILE, tested.top) .. math.min((tile_y + 1) * TILE, tested.bottom) {
                for x in math.max(tile_x * TILE, tested.left) .. math.min((tile_x + 1) * TILE, tested.right) {
                    if nearest <= occlusion.depth[position(x, y, WIDTH)] {
                        return false;
                    }
                }
            }
        }
    }
    return true;
};
