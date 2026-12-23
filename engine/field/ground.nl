//! What lies on the ground and what stands over it, one cell a column of the world from above. `world.Ground` writes
//! it; the wind reads its lees, the drops its tops, the mesh shaders its water and snow.
scope ground;

const convert := scope "std/convert";
const math := scope "std/math";

/// Cells along each side.
pub const CELLS: u32 = 64;
pub const CELL_COUNT: u32 = CELLS * CELLS;

/// How far under a cell's cover a point still counts as on it: a surface is not its own roof.
pub const COVER_SLACK: f32 = 0.25;

/// What one step of a cell's `rise` stands for, in world units.
pub const RISE_STEP: f32 = 0.25;

/// Under a lee's top, the stretch over which the wind comes back: it curls over a wall, not off it.
pub const LEE_FADE: f32 = 1.0;

/// Eight bytes, which the mesh shaders read as they are.
pub const GroundCell := struct {
    /// Under this height the whole column is sheltered: the lowest surface the open sky reaches anywhere in it. A roof
    /// over all of it lifts it to the roof; a roof's edge or a post leaves it on the ground.
    cover_y: f32 = 0.0;
    /// Shares of 255: how wet the open surfaces are, how deep water stands, how far snow covers them.
    wetness: u8 = 0;
    puddle: u8 = 0;
    snow: u8 = 0;
    /// How many `RISE_STEP`s over `cover_y` the column's highest surface stands, where drops end.
    rise: u8 = 0;
};

/// How a column lies behind what stands upwind of it. The default is the open air.
pub const GroundLee := struct {
    /// The height of what makes the lee. Above it the wind blows as in the open.
    top_y: f32 = 0.0;
    /// Of the wind near the ground, how much it takes.
    calm: f32 = 0.0;
} requires calm >= 0.0 and calm <= 1.0;

/// A square of cells on x and z, row by row along x.
pub const GroundGrid := struct {
    /// The corner of the first cell, on x and z.
    origin: f32x2 = .{ 0.0, 0.0 };
    /// A cell's side.
    cell_size: f32;
    cells: GroundCell[CELL_COUNT] = .{};
    lees: GroundLee[CELL_COUNT] = .{};
} requires cell_size > 0.0;

/// The index of the cell a point on x and z falls in, `.none` off the grid.
pub const GroundGrid.cell_index := fn(grid: *GroundGrid, x: f32, z: f32) -> ?u32 {
    let extent := grid.cell_size * convert.round_nearest(f32, CELLS);
    let along_x := x - grid.origin.x;
    let along_z := z - grid.origin.y;
    if not (along_x >= 0.0 and along_x < extent and along_z >= 0.0 and along_z < extent) {
        return .none;
    }
    // The division may round the last place of the grid up to a cell past it.
    let column := math.min(convert.truncate(u32, along_x / grid.cell_size), CELLS - 1);
    let row := math.min(convert.truncate(u32, along_z / grid.cell_size), CELLS - 1);
    return .some(row * CELLS + column);
};

/// The highest surface in the column of a point, where a drop over it ends.
pub const GroundGrid.top_at := fn(grid: *GroundGrid, x: f32, z: f32) -> ?f32 {
    let cell := &grid.cells[grid.cell_index(x, z)?];
    return .some(cell.cover_y + f32.(cell.rise) * RISE_STEP);
};

/// Whether a point lies beneath a roof or inside a hill, where nothing falls and nothing lies. Off the grid is open.
pub const GroundGrid.is_covered := fn(grid: *GroundGrid, position: f32x3) -> b8 {
    return if let .some(index) := grid.cell_index(position.x, position.z) {
        position.y < grid.cells[index].cover_y - COVER_SLACK
    } else {
        false
    };
};

/// How much of the open air's wind reaches a point: less low down behind a wall or a hill, all of it off the grid.
pub const GroundGrid.wind_share := fn(grid: *GroundGrid, position: f32x3) -> f32 {
    let .some(index) := grid.cell_index(position.x, position.z) else {
        return 1.0;
    };
    let lee := &grid.lees[index];
    let depth := math.clamp((lee.top_y - position.y) / LEE_FADE, 0.0 ..= 1.0);
    return 1.0 - lee.calm * depth;
};
