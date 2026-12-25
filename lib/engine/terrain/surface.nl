//! The ground of a 3D scene as data: a square of heights and the triangles a draw uploads, flat shaded and coloured by
//! height, whole or in chunks of a detail each.
//!
//! ```nya
//! hills.levels_select(camera.position);
//! for chunk in hills.pending() {
//!     upload(chunk.index, hills.vertices_of(chunk));
//! }
//! hills.uploaded();
//! ```
//!
//! What stands on the ground stands on `heights`, which have no levels of detail, so nothing falls through where the
//! camera has left. Two chunks of different levels share no edge; each hangs a skirt down its sides that closes the
//! gap, which needs no chunk to know its neighbour's level.
scope surface;

const arena := scope "std/arena";
const .{ Color } := scope "std/color";
const convert := scope "std/convert";
const job := scope "std/job";
const lattice := scope "engine/field/lattice";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const noise := scope "std/math/noise";
const random := scope "std/random";
const storage := scope "std/memory";

/// Cells along a chunk's side.
pub const CHUNK_CELLS: u32 = 16;

/// Levels of detail. Level n takes every 2^n-th height, so the coarsest still divides a chunk.
pub const LEVELS: u32 = 4;

/// The most cells along a side. Every height and, at the finest level with its skirts, every vertex then has a number
/// in 32 bits.
const RESOLUTION_MOST: u32 = 16384;

/// How far past a level's boundary a chunk goes before it changes, so one on a boundary is not built every few frames.
const HYSTERESIS: f32 = 0.10;

/// Of the shades' jitter, so a surface looks the same for one seed.
const SHADE_SEED: u32 = 0x7E44A1;

/// Triangles of a quad are two, and flat shading shares no corner.
const QUAD_VERTICES: u32 = 6;

pub const TerrainOptions := struct {
    /// Cells along a side. There is one height more.
    resolution: u32 = 32;
    /// World units across, the origin in the middle.
    extent: f32 = 16.0;
    /// How high the noise goes.
    amplitude: f32 = 2.5;
    /// Of the way from the middle to the edge, where the rim begins to rise, and how high it stands in amplitudes.
    rim_start: f32 = 0.55;
    rim_height: f32 = 1.15;
    /// Of the noise, for each world unit.
    frequency: f32 = 0.09;
    octaves: noise.Octaves = .{};
    /// The colours from the lowest ground to the highest, in linear light, and the share of the relief each after the
    /// first begins at.
    colors: Color[4] = .{
        .{ red = 0.42, green = 0.56, blue = 0.38 },
        .{ red = 0.55, green = 0.67, blue = 0.42 },
        .{ red = 0.72, green = 0.74, blue = 0.58 },
        .{ red = 0.86, green = 0.83, blue = 0.71 },
    };
    bands: f32[3] = .{ 0.35, 0.62, 0.84 };
    /// How much each triangle's shade differs, so a band is no flat sheet.
    shade_jitter: f32 = 0.06;
    /// Whether the surface is cut into chunks, each with a level of its own.
    is_chunked: b8 = false;
    /// How far off the second level begins; each further one begins twice as far. `.none` is eight chunks.
    level_distance: ?f32 = .none;
    /// How far a chunk's skirt hangs down. `.none` is the whole relief, which no two levels differ by more than.
    skirt: ?f32 = .none;
} requires resolution > 0 and resolution <= RESOLUTION_MOST and extent > 0.0
    and math.is_finite(extent) and rim_start >= 0.0 and rim_start < 1.0 and frequency > 0.0
    and math.is_finite(frequency) and math.is_finite(amplitude) and math.is_finite(rim_height)
    and is_length(level_distance) and is_length(skirt);

const is_length := fn(length: ?f32) -> b8 {
    let known := length.or(0.0);
    return math.is_finite(known) and known >= 0.0;
};

/// As a vertex buffer takes it, without a gap.
@layout(.packed)
pub const TerrainVertex := struct {
    position: f32[3];
    normal: f32[3];
    color: f32[4];
};

pub const TerrainChunk := struct {
    /// Its place in `chunks`, by which a draw keeps its mesh.
    index: u32;
    /// The first cell, and how many: fewer than `CHUNK_CELLS` at the far edges.
    cell_x: u32;
    cell_z: u32;
    cells_x: u32;
    cells_z: u32;
    /// The ball around it, by which it is culled.
    centre: f32x3 = .{ 0.0, 0.0, 0.0 };
    radius: f32 = 0.0;
    /// The level its geometry is at, `.none` before there is any.
    level: ?u32 = .none;
    /// Its geometry in the terrain's vertices, built and not yet uploaded. None is waiting while the count is 0.
    vertex_first: u32 = 0;
    vertex_count: u32 = 0;
};

const VERTICES: u64 = 0;
const REBUILT: u64 = 1;
const TERRAIN: live.Kind = .{
    name = "terrain",
    numbers = .{ .{ name = "vertices waiting" }, .{ name = "chunks rebuilt" } },
};

pub const Terrain := struct {
    options: TerrainOptions;
    /// Heights along a side, and the world units between two.
    side: u32;
    cell: f32;
    /// Row by row along x, as a height field body takes them. Its corner stands at minus half the extent on x and z.
    heights: Slice(*mut f32);
    lowest: f32 = 0.0;
    highest: f32 = 0.0;
    /// One, of the whole surface, unless `is_chunked`.
    chunks: Slice(*mut TerrainChunk);
    /// The chunks with geometry waiting, each once, in the order of their vertices.
    waiting: Slice(*mut u32);
    waiting_count: u32 = 0;
    vertices: list.DynamicArray(TerrainVertex);
    /// Vertices of `vertices` that a rebuilt chunk left behind; `vertices_compact` takes them out once they outnumber
    /// the live ones.
    dead_vertices: u64 = 0;
    /// Chunks the last `levels_select` built.
    rebuilt: u32 = 0;
    object: live.Object = .{};
};

/// Flat until it is generated.
pub const Terrain.create := fn(
    memory: *mut arena.Arena,
    options: TerrainOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Terrain, arena.OutOfMemory) {
    let side := options.resolution + 1;
    let cells := if options.is_chunked { CHUNK_CELLS } else { options.resolution };
    // Rounded up: the last chunks are cut off at the edge.
    let chunks_along := (options.resolution + cells - 1) / cells;
    let chunk_count := u64.(chunks_along) * u64.(chunks_along);
    let chunks := memory.push_uninitialized(TerrainChunk, chunk_count, site)!;
    for index in 0 .. chunks_along * chunks_along {
        let cell_x := index % chunks_along * cells;
        let cell_z := index / chunks_along * cells;
        chunks[index] = .{
            index,
            cell_x,
            cell_z,
            cells_x = math.min(cells, options.resolution - cell_x),
            cells_z = math.min(cells, options.resolution - cell_z),
        };
    }
    let mut terrain: Terrain = .{
        options,
        side,
        cell = options.extent / convert.round_nearest(f32, options.resolution),
        heights = memory.push_slice(f32, u64.(side) * u64.(side), site)!,
        chunks,
        waiting = memory.push_uninitialized(u32, chunk_count, site)!,
        vertices = list.DynamicArray(TerrainVertex).create(memory, site),
    };
    terrain.object = context.live.open(&TERRAIN, "terrain", site);
    terrain.all_bounds_find();
    return .value(terrain);
};

/// Takes it off `context.live`; the memory goes with its arena.
#resource.Release
pub const Terrain.destroy := fn(terrain: *mut Terrain) {
    context.live.close(terrain.object);
    terrain.object = .{};
};

/// Draws the ground anew in the same memory: rolling in the middle, a rim rising at the edge. One seed of the generator
/// gives one ground. All geometry is built again by the next `levels_select`; a body on the heights is made again by
/// whoever holds it.
///
/// With `jobs` the heights are drawn in chunks on its workers, and the same heights come out as without.
@trace("terrain.generate")
pub const Terrain.generate := fn(
    terrain: *mut Terrain,
    generator: *mut random.Generator,
    jobs: ?*mut job.Pool = .none,
) {
    let seed := generator.seed;
    let hills := noise.create(generator);
    let hills_read := &hills;
    let count := u64.(terrain.side) * u64.(terrain.side);
    let read := terrain;
    let extent: HeightExtent = if let .some(pool) := jobs {
        pool.reduce(
            count,
            HeightExtent.{},
            fn[read, hills_read](chunk) -> HeightExtent { return read.heights_draw(hills_read, chunk); },
            HeightExtent.merge,
        )
    } else {
        terrain.heights_draw(hills_read, .{ index = 0, first = 0, end = count })
    };
    terrain.lowest = extent.lowest;
    terrain.highest = extent.highest;
    terrain.geometry_forget();
    terrain.all_bounds_find();
    log.info(
        "a terrain was generated",
        .{ side = terrain.side, seed = f"{seed:?}", lowest = terrain.lowest, highest = terrain.highest },
    );
};

/// The lowest and the highest of the heights a part of the draw wrote, and how many it wrote; with none they say nothing.
pub const HeightExtent := struct {
    lowest: f32 = 0.0;
    highest: f32 = 0.0;
    count: u64 = 0;
};

pub const HeightExtent.merge := fn(total: HeightExtent, other: HeightExtent) -> HeightExtent {
    if other.count == 0 {
        return total;
    }
    if total.count == 0 {
        return other;
    }
    return .{
        lowest = math.min(total.lowest, other.lowest),
        highest = math.max(total.highest, other.highest),
        count = total.count + other.count,
    };
};

/// Writes the heights `chunk` names, each by its place alone, so chunks write apart and in any order.
const Terrain.heights_draw := fn(terrain: *Terrain, hills: *noise.Noise, chunk: job.Chunk) -> HeightExtent {
    let options := &terrain.options;
    let half := options.extent * 0.5;
    let mut lowest := f32.maximum;
    let mut highest := -f32.maximum;
    for index in chunk.first .. chunk.end {
        let column := convert.exact(u32, index % u64.(terrain.side));
        let row := convert.exact(u32, index / u64.(terrain.side));
        let place := terrain.place_of(column, row);
        let rolling := hills.fractal(place * options.frequency, options.octaves);
        // To the nearest edge and not to the middle, so the rim is as square as the ground.
        let outward := math.max(math.abs(place.x), math.abs(place.y)) / half;
        let rim := math.smoothstep(options.rim_start .. 1.0, outward);
        // The noise fades as the rim comes up, so its lip is clean.
        let height := (rolling * (1.0 - rim) + rim * options.rim_height) * options.amplitude;
        terrain.heights[index] = height;
        lowest = math.min(lowest, height);
        highest = math.max(highest, height);
    }
    return .{ lowest, highest, count = chunk.end - chunk.first };
};

/// Level ground again, with no geometry.
pub const Terrain.clear := fn(terrain: *mut Terrain) {
    for height in terrain.heights {
        *height = 0.0;
    }
    terrain.lowest = 0.0;
    terrain.highest = 0.0;
    terrain.geometry_forget();
    terrain.all_bounds_find();
};

const Terrain.geometry_forget := fn(terrain: *mut Terrain) {
    for chunk in terrain.chunks {
        chunk.level = .none;
        chunk.vertex_count = 0;
    }
    terrain.waiting_count = 0;
    terrain.dead_vertices = 0;
    terrain.vertices.clear();
    context.live.set(terrain.object, VERTICES, 0);
};

/// Where a height stands on x and z.
const Terrain.place_of := fn(terrain: *Terrain, column: u32, row: u32) -> f32x2 {
    return f32x2.{
        convert.round_nearest(f32, column),
        convert.round_nearest(f32, row),
    } * terrain.cell - terrain.options.extent * 0.5;
};

const Terrain.corner := fn(terrain: *Terrain, column: u32, row: u32) -> f32x3 {
    let place := terrain.place_of(column, row);
    return .{ place.x, terrain.heights[row * terrain.side + column], place.y };
};

/// The ground at an x and z, between the four heights around it, which is close to the drawn triangles and not on them.
/// Past the edge it is the edge's, and at a NaN a NaN.
pub const Terrain.height_at := fn(terrain: *Terrain, x: f32, z: f32) -> f32 {
    let last := terrain.options.resolution;
    let half := terrain.options.extent * 0.5;
    let along_x := math.clamp((x + half) / terrain.cell, 0.0 ..= convert.round_nearest(f32, last));
    let along_z := math.clamp((z + half) / terrain.cell, 0.0 ..= convert.round_nearest(f32, last));
    let column := math.min(convert.saturate(u32, along_x), last - 1);
    let row := math.min(convert.saturate(u32, along_z), last - 1);
    let index := row * terrain.side + column;
    let share_x := along_x - convert.round_nearest(f32, column);
    let front := math.lerp(terrain.heights[index], terrain.heights[index + 1], share_x);
    let behind := index + terrain.side;
    let back := math.lerp(terrain.heights[behind], terrain.heights[behind + 1], share_x);
    return math.lerp(front, back, along_z - convert.round_nearest(f32, row));
};

// LEVELS OF DETAIL

/// One cell at least: even flat ground needs a skirt against hairlines.
const Terrain.skirt := fn(terrain: *Terrain) -> f32 {
    return terrain.options.skirt.or(math.max(terrain.highest - terrain.lowest, terrain.cell));
};

const Terrain.all_bounds_find := fn(terrain: *mut Terrain) {
    for chunk in terrain.chunks {
        terrain.bounds_find(chunk);
    }
};

/// From the heights and not from geometry, since the choice of a level measures to it before there is any.
const Terrain.bounds_find := fn(terrain: *Terrain, chunk: *mut TerrainChunk) {
    let mut lowest := f32.maximum;
    let mut highest := -f32.maximum;
    for row in chunk.cell_z ..= chunk.cell_z + chunk.cells_z {
        for column in chunk.cell_x ..= chunk.cell_x + chunk.cells_x {
            let height := terrain.heights[row * terrain.side + column];
            lowest = math.min(lowest, height);
            highest = math.max(highest, height);
        }
    }
    let half: f32x2 = f32x2.{
        convert.round_nearest(f32, chunk.cells_x),
        convert.round_nearest(f32, chunk.cells_z),
    } * terrain.cell * 0.5;
    let middle := terrain.place_of(chunk.cell_x, chunk.cell_z) + half;
    chunk.centre = .{ middle.x, (lowest + highest) * 0.5, middle.y };
    chunk.radius = math.length(f32x3.{ half.x, (highest - lowest) * 0.5 + terrain.skirt(), half.y });
};

/// How far off a level begins, 0 for the first.
pub const Terrain.level_boundary := fn(terrain: *Terrain, level: u32) -> f32
requires level < LEVELS
{
    if level == 0 {
        return 0.0;
    }
    let first := terrain.options.level_distance.or(terrain.cell * convert.round_nearest(f32, CHUNK_CELLS) * 8.0);
    return first * convert.round_nearest(f32, u32.(1) << (level - 1));
};

/// The level for a distance, by the boundaries alone.
pub const Terrain.level_at := fn(terrain: *Terrain, distance: f32) -> u32 {
    let mut level: u32 = 0;
    while level + 1 < LEVELS and distance >= terrain.level_boundary(level + 1) limit iterations 4 {
        level += 1;
    }
    return level;
};

/// Picks each chunk's level by how far it is from the viewer and builds those that changed, for `pending` to hand out.
/// A terrain that is not chunked is built whole, once.
@trace("terrain.levels")
pub const Terrain.levels_select := fn(
    terrain: *mut Terrain,
    viewer: f32x3,
    has_levels: b8 = true,
) -> Result(void, arena.OutOfMemory) {
    terrain.rebuilt = 0;
    for chunk in terrain.chunks {
        let wanted := if has_levels and terrain.options.is_chunked { terrain.level_for(chunk, viewer) } else { 0 };
        if chunk.level != .some(wanted) {
            terrain.chunk_build(chunk, wanted)!;
            terrain.rebuilt += 1;
        }
    }
    context.live.add(terrain.object, REBUILT, u64.(terrain.rebuilt));
    context.live.set(terrain.object, VERTICES, terrain.vertices.items.count - terrain.dead_vertices);
};

/// To the chunk's ball and not to its middle: one the camera stands in would else read as half a chunk away.
const Terrain.level_for := fn(terrain: *Terrain, chunk: *TerrainChunk, viewer: f32x3) -> u32 {
    let aside: f32x2 = .{ chunk.centre.x - viewer.x, chunk.centre.z - viewer.z };
    let distance := math.max(math.length(aside) - chunk.radius, 0.0);
    let wanted := terrain.level_at(distance);
    let .some(level) := chunk.level else {
        return wanted;
    };
    let is_past := if wanted > level {
        distance >= terrain.level_boundary(level + 1) * (1.0 + HYSTERESIS)
    } else {
        distance <= terrain.level_boundary(level) * (1.0 - HYSTERESIS)
    };
    return if is_past { wanted } else { level };
};

/// The chunks with geometry waiting for an upload.
pub const Terrain.pending := fn(terrain: *Terrain) -> Pending {
    return .{ terrain };
};

pub const Pending := struct {
    terrain: *Terrain;
    index: u32 = 0;
};

pub const Pending.Item := *TerrainChunk;

pub const Pending.next := fn(pending: *mut Pending) -> ?*TerrainChunk {
    if pending.index == pending.terrain.waiting_count {
        return .none;
    }
    pending.index += 1;
    return .some(&pending.terrain.chunks[pending.terrain.waiting[pending.index - 1]]);
};

pub const Pending.walk := fn(pending: Pending) -> Pending {
    return pending;
};

/// What a chunk uploads, three vertices a triangle.
pub const Terrain.vertices_of := fn(terrain: *Terrain, chunk: *TerrainChunk) -> Slice(*TerrainVertex) {
    return terrain.vertices.items[chunk.vertex_first .. chunk.vertex_first + chunk.vertex_count];
};

/// Says that all of `pending` is on the GPU, and takes the room for the next.
pub const Terrain.uploaded := fn(terrain: *mut Terrain) {
    for index in 0 .. terrain.waiting_count {
        terrain.chunks[terrain.waiting[index]].vertex_count = 0;
    }
    terrain.waiting_count = 0;
    terrain.dead_vertices = 0;
    terrain.vertices.clear();
    context.live.set(terrain.object, VERTICES, 0);
};

/// Says that one waiting chunk is on the GPU, so an upload may take some of `pending` and leave the rest for a later
/// call. The chunk leaves `waiting` and its vertices are counted dead, as in `waiting_close`; the room is taken back
/// once no chunk waits. The chunks behind it move down in `waiting`, so a caller that takes chunks one by one asks
/// `pending` anew for each.
pub const Terrain.uploaded_chunk := fn(terrain: *mut Terrain, chunk: *TerrainChunk) {
    terrain.waiting_close(&mut terrain.chunks[chunk.index]);
    if terrain.waiting_count > 0 {
        context.live.set(terrain.object, VERTICES, terrain.vertices.items.count - terrain.dead_vertices);
        return;
    }
    terrain.dead_vertices = 0;
    terrain.vertices.clear();
    context.live.set(terrain.object, VERTICES, 0);
};

/// Leaves out the geometry a chunk still has waiting, so a run that never uploads holds each chunk once. Its vertices
/// are counted dead and not shifted out, and the chunk leaves `waiting`, which keeps the order of the vertices.
const Terrain.waiting_close := fn(terrain: *mut Terrain, chunk: *mut TerrainChunk) {
    let position := terrain.waiting_position(chunk);
    storage.move(terrain.waiting, position + 1 .. u64.(terrain.waiting_count), position);
    terrain.waiting_count -= 1;
    terrain.dead_vertices += u64.(chunk.vertex_count);
    chunk.vertex_count = 0;
};

/// Where a waiting chunk stands in `waiting`, found by its first vertex, which rises along it.
const Terrain.waiting_position := fn(terrain: *Terrain, chunk: *TerrainChunk) -> u64 {
    let mut low: u64 = 0;
    let mut high := u64.(terrain.waiting_count);
    while low < high limit iterations 32 {
        let middle := low + (high - low) / 2;
        if terrain.chunks[terrain.waiting[middle]].vertex_first < chunk.vertex_first {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    return low;
};

/// Moves the live vertices down over the dead ones, in the order of `waiting`, which is the order they stand in.
const Terrain.vertices_compact := fn(terrain: *mut Terrain) {
    let mut end: u64 = 0;
    for index in 0 .. terrain.waiting_count {
        let chunk := &mut terrain.chunks[terrain.waiting[index]];
        let first := u64.(chunk.vertex_first);
        let count := u64.(chunk.vertex_count);
        storage.move(terrain.vertices.items, first .. first + count, end);
        chunk.vertex_first = convert.exact(u32, end);
        end += count;
    }
    terrain.vertices.truncate(end);
    terrain.dead_vertices = 0;
};

const Terrain.chunk_build := fn(
    terrain: *mut Terrain,
    chunk: *mut TerrainChunk,
    level: u32,
) -> Result(void, arena.OutOfMemory) {
    // A step that does not divide a chunk cut off at the edge would leave a hole.
    let mut step := u32.(1) << level;
    while chunk.cells_x % step != 0 or chunk.cells_z % step != 0 limit iterations LEVELS {
        step /= 2;
    }
    let steps_x := chunk.cells_x / step;
    let steps_z := chunk.cells_z / step;
    let skirt_quads := if terrain.options.is_chunked { 2 * (steps_x + steps_z) } else { 0 };
    let count := (steps_x * steps_z + skirt_quads) * QUAD_VERTICES;

    if terrain.dead_vertices > terrain.vertices.items.count - terrain.dead_vertices {
        terrain.vertices_compact();
    }
    // Before anything changes, so a full arena leaves the chunk as it was.
    let room := terrain.vertices.items.count + u64.(count);
    if room > terrain.vertices.capacity {
        // Doubled, so a walk across the ground settles on the most one pass builds.
        terrain.vertices.reserve(math.max(room, terrain.vertices.capacity * 2))!;
    }
    if chunk.vertex_count > 0 {
        terrain.waiting_close(chunk);
    }
    let first := convert.exact(u32, terrain.vertices.items.count);
    for index in 0 .. steps_x * steps_z {
        let column := chunk.cell_x + index % steps_x * step;
        let row := chunk.cell_z + index / steps_x * step;
        let left := terrain.corner(column, row);
        let right := terrain.corner(column + step, row);
        let left_behind := terrain.corner(column, row + step);
        let right_behind := terrain.corner(column + step, row + step);
        // By the finest cell there, so a change of level keeps the shades.
        let cell := row * terrain.options.resolution + column;
        terrain.triangle_push(.{ left, left_behind, right }, cell, 0);
        terrain.triangle_push(.{ right, left_behind, right_behind }, cell, 1);
    }
    if terrain.options.is_chunked {
        // Around the chunk so that each side faces out, where a neighbour's gap or the ground's edge is seen.
        let end_x := chunk.cell_x + steps_x * step;
        let end_z := chunk.cell_z + steps_z * step;
        for index in 0 .. steps_x {
            let near := chunk.cell_x + index * step;
            terrain.skirt_push(.{ near, chunk.cell_z }, .{ near + step, chunk.cell_z });
            terrain.skirt_push(.{ near + step, end_z }, .{ near, end_z });
        }
        for index in 0 .. steps_z {
            let near := chunk.cell_z + index * step;
            terrain.skirt_push(.{ chunk.cell_x, near + step }, .{ chunk.cell_x, near });
            terrain.skirt_push(.{ end_x, near }, .{ end_x, near + step });
        }
    }
    terrain.waiting[terrain.waiting_count] = chunk.index;
    terrain.waiting_count += 1;
    chunk.vertex_first = first;
    chunk.vertex_count = count;
    chunk.level = .some(level);
};

/// One quad hanging down from an edge of the surface between two heights, each a column and a row.
const Terrain.skirt_push := fn(terrain: *mut Terrain, from: (u32, u32), to: (u32, u32)) {
    let (column, row) := from;
    let (column_to, row_to) := to;
    let down: f32x3 = .{ 0.0, terrain.skirt(), 0.0 };
    let top_from := terrain.corner(column, row);
    let top_to := terrain.corner(column_to, row_to);
    let resolution := terrain.options.resolution;
    let cell := row * resolution + math.min(column, resolution - 1);
    terrain.triangle_push(.{ top_from, top_to, top_from - down }, cell, 0);
    terrain.triangle_push(.{ top_to, top_to - down, top_from - down }, cell, 1);
};

/// Into the room `chunk_build` reserved.
const Terrain.triangle_push := fn(terrain: *mut Terrain, corners: f32x3[3], cell: u32, half: u32) {
    let normal := math.normalize(math.cross(corners[1] - corners[0], corners[2] - corners[0]));
    let color := terrain.shade((corners[0].y + corners[1].y + corners[2].y) / 3.0, cell, half);
    for corner in corners {
        let .value(_) := terrain.vertices.push(
            .{
                position = .{ corner.x, corner.y, corner.z },
                normal = .{ normal.x, normal.y, normal.z },
                color = .{ color.red, color.green, color.blue, color.alpha },
            },
        ) else {
            unreachable("the list was reserved for the chunk");
        };
    }
};

/// A triangle's colour by the height of its middle.
const Terrain.shade := fn(terrain: *Terrain, height: f32, cell: u32, half: u32) -> Color {
    let options := &terrain.options;
    let relief := terrain.highest - terrain.lowest;
    // Ground without relief is all the lowest band.
    let share := if relief > 1.0e-6 { (height - terrain.lowest) / relief } else { 0.0 };
    let mut color := options.colors[0];
    for band in 0 .. options.bands.count {
        if share >= options.bands[band] {
            color = options.colors[band + 1];
        }
    }
    let jitter := lattice.value(convert.bits(cell), convert.bits(half), SHADE_SEED) * options.shade_jitter;
    return .{
        red = math.clamp(color.red + jitter, 0.0 ..= 1.0),
        green = math.clamp(color.green + jitter, 0.0 ..= 1.0),
        blue = math.clamp(color.blue + jitter, 0.0 ..= 1.0),
        alpha = color.alpha,
    };
};
