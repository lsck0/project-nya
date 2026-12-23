//! Pictures laid over the ground: splats, scorch marks, blob shadows. A decal is a box projected straight down onto
//! whatever a probe finds there, draped as a small grid and lit like what is under it.
//!
//! A draped grid is remembered by where its box stands, so a mark that stays put is probed once, and one that shrinks in
//! place reads the grid it was draped at.
scope decal;

const .{ arena, convert, live, map, math, meta } := scope "std";
const gpu := scope "engine/gpu";
const shape := scope "engine/render3d/shape";
const .{ Vertex } := scope "engine/asset";

/// Cells along each side of the grid. More follows bumpier ground, at a probe a corner.
pub const CELLS: u32 = 4;
const SIDE: u32 = CELLS + 1;
const CORNERS: u32 = SIDE * SIDE;

/// Grids remembered at once; the one longest unused goes for a new one.
pub const REMEMBERED_MAX: u32 = 128;

/// The cosine from level above which ground takes no decal, so a splat does not smear down a cliff.
const STEEPEST: f32 = 0.35;

pub const Decal := struct {
    texture: gpu.Texture;
    center: f32x3;
    /// Across the ground on x and z; y is how deep it is projected.
    size: f32x3;
    /// About the vertical, in radians.
    rotation: f32 = 0.0;
    color: f32x4 = .{ 1, 1, 1, 1 };
    /// The texture as a sheet of pictures, and which one, row by row.
    columns: u32 = 1;
    rows: u32 = 1;
    cell: u32 = 0;
    /// How far it floats off the ground, or both flicker where they fight for one depth.
    lift: f32 = 0.03;
    // A NaN passes: `Scene.decal` leaves it out.
} requires not (size.x <= 0.0)
    and not (size.y <= 0.0)
    and not (size.z <= 0.0)
    and columns >= 1 and rows >= 1 and cell < columns * rows;

pub const Landing := struct {
    point: f32x3;
    /// Of length 1, facing back to where the probe came from.
    normal: f32x3;
};

/// What decals land on: the first surface from `origin` along `travel` and within its length. `physics.cast` in a
/// closure, or a height map's.
pub const Probe := fn(origin: f32x3, travel: f32x3) -> ?Landing;

/// By bits, since a box that stands still has the same ones.
const Box := struct {
    center: u32[3];
    depth: u32;
    rotation: u32;
};

const Draped := struct {
    size: f32x2;
    last_used: u64;
    points: f32x3[CORNERS];
    /// Zero where there was no ground or it is too steep, which the shader cuts away.
    normals: f32x3[CORNERS];
};

const NUMBER_GRIDS: u64 = 0;
const NUMBER_PROBED: u64 = 1;
const NUMBER_FOUND: u64 = 2;
const DRAPES: live.Kind = .{
    name = "decal grids",
    numbers = .{ .{ name = "grids", bound = .evicts }, .{ name = "probed" }, .{ name = "found again" } },
};

pub const Drapes := struct {
    grids: map.Map(Box, Draped);
    clock: u64 = 0;
    /// Since the start: grids probed anew, and grids found again.
    probed: u64 = 0;
    found: u64 = 0;
    object: live.Object = .{};
};

pub const Drapes.create := fn(memory: *mut arena.Arena, site: meta.Location = meta.caller()) -> Drapes {
    return .{ grids = map.Map(Box, Draped).create(memory), object = context.live.open(&DRAPES, "render3d", site) };
};

/// Takes it off `context.live`. The grids go with their arena.
pub const Drapes.destroy := fn(drapes: *mut Drapes) {
    context.live.close(drapes.object);
    drapes.object = .{};
};

/// Forgets every grid: the ground is another one now.
pub const Drapes.forget := fn(drapes: *mut Drapes) {
    drapes.grids.clear();
};

/// The grid under a decal, from memory or probed now.
const Drapes.under := fn(drapes: *mut Drapes, decal: *Decal, probe: Probe) -> Result(Draped, arena.OutOfMemory) {
    let box: Box = .{
        center = .{ math.bits(decal.center.x), math.bits(decal.center.y), math.bits(decal.center.z) },
        depth = math.bits(decal.size.y),
        rotation = math.bits(decal.rotation),
    };
    drapes.clock += 1;
    let size := decal.size.xz;
    if let .some(found) := drapes.grids.get(box) {
        if found.size.x >= size.x and found.size.y >= size.y {
            let mut kept := found;
            kept.last_used = drapes.clock;
            _ = drapes.grids.put(box, kept)!;
            drapes.found += 1;
            return .value(kept);
        }
    } else if drapes.grids.count >= convert.exact(u64, REMEMBERED_MAX) {
        drapes.oldest_drop();
    }
    drapes.probed += 1;
    let draped := drape(decal, probe, drapes.clock);
    _ = drapes.grids.put(box, draped)!;
    return .value(draped);
};

const Drapes.oldest_drop := fn(drapes: *mut Drapes) {
    let mut oldest: ?Box = .none;
    let mut least: u64 = u64.maximum;
    for (box, draped) in &drapes.grids {
        if draped.last_used < least {
            least = draped.last_used;
            oldest = .some(*box);
        }
    }
    if let .some(box) := oldest {
        _ = drapes.grids.remove(box);
    }
};

const drape := fn(decal: *Decal, probe: Probe, clock: u64) -> Draped {
    let cosine := math.cos(decal.rotation);
    let sine := math.sin(decal.rotation);
    let across := f32x3.{ cosine, 0, -sine } * decal.size.x;
    let along := f32x3.{ sine, 0, cosine } * decal.size.z;
    let down: f32x3 = .{ 0, -decal.size.y, 0 };
    let mut draped: Draped = .{ size = decal.size.xz, last_used = clock, points = .{}, normals = .{} };
    for corner in 0 .. CORNERS {
        let column := convert.exact(f32, corner % SIDE) / convert.exact(f32, CELLS) - 0.5;
        let row := convert.exact(f32, corner / SIDE) / convert.exact(f32, CELLS) - 0.5;
        let middle := decal.center + across * column + along * row;
        // Where nothing is found the corner stays in the box's middle, so its cell does not stretch away.
        draped.points[corner] = middle;
        if let .some(landing) := probe(middle - down * 0.5, down) {
            draped.points[corner] = landing.point;
            if landing.normal.y >= STEEPEST {
                draped.normals[corner] = landing.normal;
            }
        }
    }
    return draped;
};

/// The decal's triangles.
pub const Drapes.lay := fn(drapes: *mut Drapes, out: *mut shape.Vertices, decal: *Decal, probe: Probe) -> shape.Built {
    let draped := drapes.under(decal, probe)!;
    context.live.set(drapes.object, NUMBER_GRIDS, drapes.grids.count);
    context.live.set(drapes.object, NUMBER_PROBED, drapes.probed);
    context.live.set(drapes.object, NUMBER_FOUND, drapes.found);
    let scale := decal.size.xz / draped.size;
    let sheet: f32x2 = .{ convert.exact(f32, decal.columns), convert.exact(f32, decal.rows) };
    let picture: f32x2 = .{
        convert.exact(f32, decal.cell % decal.columns),
        convert.exact(f32, decal.cell / decal.columns),
    };
    let mut corners := meta.zero(Vertex[CORNERS]);
    for corner in 0 .. CORNERS {
        let across: f32x2 = f32x2.{ convert.exact(f32, corner % SIDE), convert.exact(f32, corner / SIDE) }
            / convert.exact(f32, CELLS);
        // Between the four remembered corners around it, nearer the middle the more the decal has shrunk.
        let at := ((across - 0.5) * scale + 0.5) * convert.exact(f32, CELLS);
        let column := math.min(convert.truncate(u32, at.x), CELLS - 1);
        let row := math.min(convert.truncate(u32, at.y), CELLS - 1);
        let within := at - f32x2.{ convert.exact(f32, column), convert.exact(f32, row) };
        let first := row * SIDE + column;
        let normal := between(&draped.normals, first, within);
        corners[corner] = .{
            position = between(&draped.points, first, within) + normal * decal.lift,
            normal,
            color = decal.color,
            uv = (picture + across) / sheet,
        };
    }
    for row in 0 .. CELLS {
        for column in 0 .. CELLS {
            let a := row * SIDE + column;
            // Counterclockwise seen from above.
            for corner in u32[6].{ a, a + SIDE + 1, a + 1, a, a + SIDE, a + SIDE + 1 } {
                out.push(corners[corner])!;
            }
        }
    }
    return .value;
};

const between := fn(values: *f32x3[CORNERS], first: u32, within: f32x2) -> f32x3 {
    let near := math.lerp(values[first], values[first + 1], within.x);
    let far := math.lerp(values[first + SIDE], values[first + SIDE + 1], within.x);
    return math.lerp(near, far, within.y);
};
