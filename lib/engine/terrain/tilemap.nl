//! A grid of tiles in layers, as data a file holds, `asset.data(terrain.Tilemap, "meadow.nc")` or `save.read`. Tile n
//! shows frame n - 1 of a sheet, and 0 is empty. `look.tilemap_draw` draws it.
//!
//! ```nya
//! for corners in map.solids(level_memory, map.layer_named("walls").or(0))! {
//!     wall_create(corners);
//! }
//! ```
scope tilemap;

const .{ arena, convert, list, math, meta } := scope "std";
const storage := scope "std/memory";
const .{ Clip } := scope "engine/clip";

pub const Orientation := enum u8 {
    /// Seen from above, each tile a rectangle.
    straight;
    /// Seen along a diagonal, each tile a diamond as wide and as high as `Tilemap.tile`.
    diagonal;
};

pub const TileLayer := struct {
    name: String = "";
    /// A hidden layer is read all the same, as one that says what is solid is.
    is_visible: b8 = true;
    opacity: f32 = 1.0;
    /// Row by row from the top left, as many as the map has cells.
    tiles: u32[];
};

/// The most tiles along a side. A file that says more is refused when it is read.
pub const SIDE_MAX: u32 = 65_536;
/// The most cells, 256 MiB a layer. The size of a map is a few bytes in its file, whatever it says, and a new layer
/// takes room for all of it.
pub const CELLS_MAX: u64 = 1 << 26;

pub const Tilemap := struct {
    orientation: Orientation = .straight;
    /// Tiles across and down.
    size: u32x2;
    /// In world units.
    tile: f32x2;
    /// Where the corner of cell 0, 0 is.
    origin: f32x2 = .{ 0, 0 };
    /// The first is drawn first.
    layers: TileLayer[];
    /// A tile that shows a clip's first frame plays the clip.
    clips: Clip[];
} requires size.x > 0
    and size.y > 0
    and size.x <= SIDE_MAX
    and size.y <= SIDE_MAX
    and is_within(size)
    and tile.x > 0.0
    and tile.y > 0.0;

const is_within := fn(size: u32x2) -> b8 {
    return u64.(size.x) * u64.(size.y) <= CELLS_MAX;
};

/// What is wrong with a map a file gave.
pub const Fault := union {
    /// The layer of this number has another count of tiles than the map has cells.
    tiles: struct { layer: u64; count: u64; wanted: u64; };
};

pub const Tilemap.cells := fn(map: *Tilemap) -> u64 {
    return u64.(map.size.x) * u64.(map.size.y);
};

/// Asked once after reading; every other call takes a short layer as empty where it ends.
pub const Tilemap.fault := fn(map: *Tilemap) -> ?Fault {
    for layer in 0 .. map.layers.items.count {
        let count := map.layers[layer].tiles.items.count;
        if count != map.cells() {
            return .some(.tiles(.{ layer, count, wanted = map.cells() }));
        }
    }
    return .none;
};

pub const Tilemap.layer_named := fn(map: *Tilemap, name: String) -> ?u64 {
    for layer in 0 .. map.layers.items.count {
        if map.layers[layer].name == name {
            return .some(layer);
        }
    }
    return .none;
};

/// The rows a layer has tiles in, so a loop over them is as long as the layer and not as the size a file gave.
pub const Tilemap.rows_of := fn(map: *Tilemap, layer: u64) -> u32 {
    if layer >= map.layers.items.count {
        return 0;
    }
    let columns := u64.(map.size.x);
    let rows := (map.layers[layer].tiles.items.count + columns - 1) / columns;
    return convert.exact(u32, math.min(rows, u64.(map.size.y)));
};

/// An empty layer over the others.
pub const Tilemap.layer_add := fn(
    map: *mut Tilemap,
    memory: *mut arena.Arena,
    name: String,
) -> Result(u64, arena.OutOfMemory) {
    let mut tiles := u32[].create(memory);
    let cells := map.cells();
    tiles.reserve(cells)!;
    // Reserved room is unwritten, and the arena holds no zero for it: one fill makes every cell empty.
    tiles.items.count = cells;
    storage.fill(tiles.items, 0);
    map.layers.push(.{ name, tiles })!;
    return .value(map.layers.items.count - 1);
};

const Tilemap.place := fn(map: *Tilemap, layer: u64, cell: s32x2) -> ?u64 {
    if layer >= map.layers.items.count or cell.x < 0 or cell.y < 0 {
        return .none;
    }
    let column := convert.exact(u64, cell.x);
    let row := convert.exact(u64, cell.y);
    if column >= u64.(map.size.x) or row >= u64.(map.size.y) {
        return .none;
    }
    let place := row * u64.(map.size.x) + column;
    return if place < map.layers[layer].tiles.items.count { .some(place) } else { .none };
};

/// 0 for an empty cell, and off the map.
pub const Tilemap.tile_at := fn(map: *Tilemap, layer: u64, cell: s32x2) -> u32 {
    return if let .some(place) := map.place(layer, cell) { map.layers[layer].tiles[place] } else { 0 };
};

/// False, and nothing written, off the map, so a brush may be dragged past the edge.
pub const Tilemap.tile_set := fn(map: *mut Tilemap, layer: u64, cell: s32x2, tile: u32) -> b8 {
    let .some(place) := map.place(layer, cell) else {
        return false;
    };
    map.layers[layer].tiles[place] = tile;
    return true;
};

/// Keeps the top left corner, so tiles stay in their cells and new ones are empty. Where memory is refused the map is
/// as it was. A layer with room for the new size is rearranged where it stands; one without is copied into `memory`
/// first, and its old buffer stays in that arena until it resets.
pub const Tilemap.resize := fn(
    map: *mut Tilemap,
    memory: *mut arena.Arena,
    size: u32x2,
) -> Result(void, arena.OutOfMemory)
requires size.x > 0 and size.y > 0 and size.x <= SIDE_MAX and size.y <= SIDE_MAX and is_within(size)
{
    let cells := u64.(size.x) * u64.(size.y);
    // Every refusal comes here, before a tile moves; a layer copied in the meantime holds the same tiles.
    for layer in 0 .. map.layers.items.count {
        let held := &mut map.layers[layer].tiles;
        if held.capacity >= cells {
            continue;
        }
        let mut grown := u32[].create(memory);
        grown.reserve(cells)!;
        grown.append(held.items)!;
        *held = grown;
    }
    for layer in 0 .. map.layers.items.count {
        tiles_reshape(&mut map.layers[layer].tiles, map.size, size);
    }
    map.size = size;
    return .value;
};

/// Rows of `from.x` tiles become rows of `to.x`, cut or padded with empty cells at the right and bottom. Moves each row
/// once, from the end that does not write over a row still to move, and needs room for `to` in the capacity.
const tiles_reshape := fn(tiles: *mut list.DynamicArray(u32), from: u32x2, to: u32x2) {
    let columns_from := u64.(from.x);
    let columns_to := u64.(to.x);
    // A short layer, as a file may give, is empty where it ends.
    let held := math.min(tiles.items.count, columns_from * u64.(from.y));
    let rows_kept := u64.(math.min(from.y, to.y));
    let cells := columns_to * u64.(to.y);
    let room: Slice(*mut u32) = .{ start = tiles.items.start, count = tiles.capacity };
    for step in 0 .. rows_kept {
        let row := if columns_to <= columns_from { step } else { rows_kept - 1 - step };
        let first := row * columns_from;
        let present := if held > first { math.min(held - first, columns_from) } else { 0 };
        let moved := math.min(present, columns_to);
        let target := row * columns_to;
        storage.move(room, first .. first + moved, target);
        storage.fill(room[target + moved .. target + columns_to], 0);
    }
    // Last, since for a narrower map these cells hold rows that were still to move.
    storage.fill(room[rows_kept * columns_to .. cells], 0);
    tiles.items.count = cells;
    tiles.changes = tiles.changes +% 1;
};

/// The frame of the sheet a tile shows, `seconds` on the clock all tiles share. `.none` for an empty one.
pub const Tilemap.frame_of := fn(map: *Tilemap, tile: u32, seconds: f32) -> ?u32 {
    if tile == 0 {
        return .none;
    }
    // A handful of tiles of a sheet move.
    for clip in &map.clips {
        if clip.first == tile - 1 {
            return .some(clip.frame_at(seconds));
        }
    }
    return .some(tile - 1);
};

// THE GRID AND THE WORLD

/// Where a cell's corner is, and with a fraction a place inside of it.
pub const Tilemap.to_world := fn(map: *Tilemap, at: f32x2) -> f32x2 {
    let tiles := switch map.orientation {
        case .straight: { at };
        case .diagonal: { f32x2.{ at.x - at.y, at.x + at.y } * 0.5 };
    };
    return map.origin + tiles * map.tile;
};

/// Rounded down it is the cell a point lies in.
pub const Tilemap.to_grid := fn(map: *Tilemap, world: f32x2) -> f32x2 {
    let at := (world - map.origin) / map.tile;
    return switch map.orientation {
        case .straight: { at };
        case .diagonal: { f32x2.{ at.y + at.x, at.y - at.x } };
    };
};

/// `size` cells from `cell` on, from the first one's corner on along x, y, and back.
pub const Tilemap.corners := fn(map: *Tilemap, cell: u32x2, size: u32x2 = .{ 1, 1 }) -> f32x2[4] {
    let low: f32x2 = .{ convert.round_nearest(f32, cell.x), convert.round_nearest(f32, cell.y) };
    let high := low + f32x2.{ convert.round_nearest(f32, size.x), convert.round_nearest(f32, size.y) };
    return .{
        map.to_world(low),
        map.to_world(.{ high.x, low.y }),
        map.to_world(high),
        map.to_world(.{ low.x, high.y }),
    };
};

/// Cells from `low` on and before `high`.
pub const Cells := struct {
    low: u32x2;
    high: u32x2;
};

/// The cells that may show in a rectangle of the world. `overhang` is how far a tile's picture reaches past its cell to
/// the right and down.
pub const Tilemap.cells_in := fn(map: *Tilemap, low: f32x2, high: f32x2, overhang: f32x2 = .{ 0, 0 }) -> Cells {
    let from := low - overhang;
    let mut least := map.to_grid(from);
    let mut most := least;
    for corner in f32x2[3].{ .{ high.x, from.y }, high, .{ from.x, high.y } } {
        let at := map.to_grid(corner);
        least = math.min(least, at);
        most = math.max(most, at);
    }
    return .{
        low = .{ cell_of(math.floor(least.x), map.size.x), cell_of(math.floor(least.y), map.size.y) },
        high = .{ cell_of(math.ceil(most.x), map.size.x), cell_of(math.ceil(most.y), map.size.y) },
    };
};

const cell_of := fn(at: f32, count: u32) -> u32 {
    return math.min(convert.saturate(u32, at), count);
};

/// The filled cells of a layer as four corners each, for static bodies. Those side by side in a row are one, so nothing
/// catches on the seams within it.
pub const Tilemap.solids := fn(
    map: *Tilemap,
    memory: *mut arena.Arena,
    layer: u64,
    site: meta.Location = meta.caller(),
) -> Result(Slice(*f32x2[4]), arena.OutOfMemory) {
    let mut found := list.DynamicArray(f32x2[4]).create(memory, site);
    for row in 0 .. map.rows_of(layer) {
        let mut run: u32 = 0;
        // One past the end, which is empty, closes a run at the edge.
        for column in 0 ..= map.size.x {
            if map.tile_at(layer, .{ convert.exact(s32, column), convert.exact(s32, row) }) != 0 {
                run += 1;
            } else if run > 0 {
                found.push(map.corners(.{ column - run, row }, .{ run, 1 }))!;
                run = 0;
            }
        }
    }
    return .value(found[..]);
};

// WALLS THAT GROW THEIR OWN CORNERS

/// Which neighbours decide how a tile looks.
pub const Neighbours := enum u8 {
    /// The four beside it: 16 cases, north 1, east 2, south 4 and west 8 added up.
    edges;
    /// The corners too, where both sides next to one are filled: 47 cases.
    all;
};

pub const Neighbours.count := fn(neighbours: Neighbours) -> u32 {
    return if neighbours == .edges { 16 } else { 47 };
};

/// Clockwise from north: sides at even places, corners at odd ones.
const AROUND: s32x2[8] = .{
    .{ 0, -1 },
    .{ 1, -1 },
    .{ 1, 0 },
    .{ 1, 1 },
    .{ 0, 1 },
    .{ -1, 1 },
    .{ -1, 0 },
    .{ -1, -1 },
};

/// Without the corners that lack a side.
const corners_drop := fn(mask: u32) -> u32 {
    let mut kept := mask;
    for corner in u32[4].{ 1, 3, 5, 7 } {
        let sides := (u32.(1) << (corner - 1)) | (u32.(1) << ((corner + 1) % 8));
        if (mask & sides) != sides {
            kept = kept & ~(u32.(1) << corner);
        }
    }
    return kept;
};

/// The case of each of the 256 ways the neighbours can be, numbered as the masks that keep all their corners rise.
const CASES: u8[256] = cases_number();

const cases_number := fn() -> u8[256] {
    let mut cases := meta.zero(u8[256]);
    let mut next: u8 = 0;
    for mask in u32.(0) .. 256 {
        // What is left without corners is never more than the mask, so its number stands already.
        let kept := corners_drop(mask);
        if kept == mask {
            cases[mask] = next;
            next += 1;
        } else {
            cases[mask] = cases[kept];
        }
    }
    return cases;
};

/// The case of a cell, below `Neighbours.count`, by which cells around it are filled.
pub const tile_case := fn(cell: s32x2, neighbours: Neighbours, is_filled: fn(cell: s32x2) -> b8) -> u32 {
    let mut mask: u32 = 0;
    for index in u32.(0) .. 8 {
        if is_filled(cell + AROUND[index]) {
            mask = mask | (u32.(1) << index);
        }
    }
    return case_of_mask(mask, neighbours);
};

/// The case for the neighbours `mask` has filled, one bit each, clockwise from north as `AROUND` has them.
const case_of_mask := fn(mask: u32, neighbours: Neighbours) -> u32 {
    if neighbours == .all {
        return CASES[mask];
    }
    return (mask & 1) | ((mask >> 1) & 2) | ((mask >> 2) & 4) | ((mask >> 3) & 8);
};

/// Whether a layer's cell is filled, `outside` past the edge and empty past the tiles it has.
const is_cell_filled := fn(before: Slice(*u32), size: u32x2, outside: b8, cell: s32x2) -> b8 {
    if cell.x < 0 or cell.y < 0 {
        return outside;
    }
    let at: u32x2 = .{ convert.exact(u32, cell.x), convert.exact(u32, cell.y) };
    if at.x >= size.x or at.y >= size.y {
        return outside;
    }
    let place := u64.(at.y) * u64.(size.x) + u64.(at.x);
    return place < before.count and before[place] != 0;
};

/// The neighbours of a cell that are filled, as `case_of_mask` takes them. A cell with all eight neighbours on the
/// layer reads them by index, and one at the edge asks `is_cell_filled`.
const neighbours_mask := fn(before: Slice(*u32), size: u32x2, outside: b8, column: u32, row: u32) -> u32 {
    let stride := u64.(size.x);
    let has_all := column > 0 and row > 0 and column + 1 < size.x and row + 1 < size.y
        and (u64.(row) + 2) * stride <= before.count;
    let cell: s32x2 = .{ convert.exact(s32, column), convert.exact(s32, row) };
    let place := u64.(row) * stride + u64.(column);
    let mut mask: u32 = 0;
    for index in u32.(0) .. 8 {
        let around := AROUND[index];
        let mut is_filled := false;
        if has_all {
            // Inside, so the neighbour is one row up or down and one column either way, all on the layer.
            let near := convert.exact(s64, place) + convert.exact(s64, around.y) * convert.exact(s64, stride)
                + convert.exact(s64, around.x);
            is_filled = before[convert.exact(u64, near)] != 0;
        } else {
            is_filled = is_cell_filled(before, size, outside, cell + around);
        }
        if is_filled {
            mask = mask | (u32.(1) << index);
        }
    }
    return mask;
};

/// Gives each filled cell of a layer the tile its neighbours ask for: `tiles` by case. Past the edge counts as
/// `outside` says. Empty cells stay empty.
pub const Tilemap.tiles_fit := fn(
    map: *mut Tilemap,
    layer: u64,
    tiles: Slice(*u32),
    neighbours: Neighbours,
    outside: b8 = false,
) -> Result(void, arena.OutOfMemory)
requires layer < map.layers.items.count and tiles.count >= u64.(neighbours.count())
{
    let scratch := context.temporary;
    let start := scratch.scope_begin();
    defer scratch.scope_end(start);
    // A tile fitted to 0 would empty its cell for the ones after it.
    let before := scratch.copy(map.layers[layer].tiles[..])!;
    let size := map.size;
    let fitted := map.layers[layer].tiles.items;
    for row in 0 .. map.rows_of(layer) {
        for column in 0 .. size.x {
            let place := u64.(row) * u64.(size.x) + u64.(column);
            if place >= before.count or before[place] == 0 {
                continue;
            }
            let mask := neighbours_mask(before, size, outside, column, row);
            fitted[place] = tiles[case_of_mask(mask, neighbours)];
        }
    }
    return .value;
};
