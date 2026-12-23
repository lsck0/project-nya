//! Finds the few items near something among thousands, by their boxes. Three indices answer the same four questions:
//!
//! - `HashGrid`: much moves, and most of it is about as big as a cell. Knows no edge of the world.
//! - `LooseTree`: much moves, and sizes differ widely. A quadtree in two dimensions, an octree in three.
//! - `BoundsTree`: little changes. The fastest to ask, and built over all items at once.
//!
//! ```nya
//! let mut units := spatial.HashGrid(f32x2).create(memory, .{ capacity = 1024, cell_size = 8.0 })!;
//! defer units.close();
//! units.add(7, Box.from_center(position, .{ 0.5, 0.5 }))!;
//!
//! let mut found: u32[64] = .{};
//! let total := units.query(Sphere(f32x2).{ center = player, radius = 20.0 }, found[..]);
//! ```
//!
//! An item is the caller's own index into its array, below the capacity. `query` takes a `Box`, a `Sphere` or any shape
//! with their `bounds` and `overlaps`, fills in as many ids as it was given room for, in no order, and returns how many
//! matched, so more than the room says that some are missing. `raycast` gives the first box a ray enters and `nearest`
//! the closest boxes, in order; of two as far the smaller id comes first, whatever the index. A search answers as a
//! test of every box would, at any distance from the origin and for any region, ray or point, one with a NaN finding
//! nothing. All three hold their memory in the arena they were created in, and `close` only takes them off the list of
//! live objects.
//!
//! An item's box holds at least a point: an empty one is refused with a `BoxError` that names the item.
scope spatial;

pub const .{ HashGrid } := scope "std/geometry/spatial/hash_grid";
pub const .{ LooseTree } := scope "std/geometry/spatial/loose_tree";
pub const .{ BoundsTree } := scope "std/geometry/spatial/bounds_tree";
pub const .{ BoxError, Hit } := scope "std/geometry/spatial/search";
