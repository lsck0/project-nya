//! Ground made from noise: a line of heights for a 2D scene, `TerrainLine`, and a square of them for a 3D one,
//! `Terrain`, with the geometry a draw uploads. And ground laid by hand, a `Tilemap`. None knows a body or a mesh:
//! `physics` stands a chain or a height field on `points` or `heights` and walls on `solids`, `render3d` takes `pending`,
//! and `look` draws the flat ones.
//!
//! ```nya
//! let hills := terrain.Terrain.create(memory, .{ extent = 128.0, resolution = 128 })!;
//! hills.generate(&mut context.random);
//! let ground := hills.height_at(player.x, player.z);
//! ```
scope terrain;

pub const .{ TerrainLine, TerrainLineOptions } := scope "engine/terrain/line";
pub const .{ Cells, Fault, Neighbours, Orientation, TileLayer, Tilemap, tile_case } := scope "engine/terrain/tilemap";
pub const .{
    CHUNK_CELLS,
    LEVELS,
    Terrain,
    TerrainChunk,
    TerrainOptions,
    TerrainVertex,
} := scope "engine/terrain/surface";
