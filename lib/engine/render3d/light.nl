//! The lamps of a scene, sorted on the ground into cells, so a pixel reads the few that can reach it however many there
//! are.
scope light;

const .{ arena, convert, gpu, math } := scope "std";

/// Cells along each side of the grid.
pub const CELLS: u32 = 32;
/// The most lamps that light one point. A cell keeps the nearest.
pub const CELL_LIGHTS: u32 = 16;
/// A cell names a lamp in a byte.
pub const LIGHTS_MAX: u32 = 256;

/// A lamp covers this many cells along a side at most, which bounds the work a wide one makes.
const SPAN: f32 = 4.0;

/// The light of a sun: from everywhere at once along one direction, and what the sky and the ground throw back.
pub const Sun := struct {
    /// Which way it travels, of any length but 0.
    direction: f32x3 = .{ -0.4, -1.0, -0.6 };
    color: f32x3 = .{ 1, 1, 1 };
    /// How lit a surface that faces away still is, 0 to 1.
    ambient: f32 = 0.6;
    /// Scales the lit part alone; 0 leaves everything at the ambient.
    intensity: f32 = 1.0;
    /// The ambient's colour on what faces up, and on what faces down. `.none` is the sun's own.
    sky: ?f32x3 = .none;
    ground: ?f32x3 = .none;
    // A NaN passes: `Scene.create` lights with the default direction.
} requires not (math.length(direction) <= 0.0) and ambient >= 0.0 and ambient <= 1.0 and intensity >= 0.0;

/// Whether it shines in a direction.
pub const Sun.is_placed := fn(sun: *Sun) -> b8 {
    return math.is_finite(sun.direction);
};

/// As the shader reads it, so a list of them uploads as it is.
@gpu.layout(.std430)
pub const Lamp := struct {
    position: f32x3;
    /// World units it reaches; it lights nothing past them.
    range: f32 = 10.0;
    color: f32x3 = .{ 1, 1, 1 };
    intensity: f32 = 1.0;
    // A NaN passes: `Scene.lamp` leaves such a lamp out, where a clause would end the program.
} requires not (range <= 0.0) and not (intensity < 0.0);

/// World units past which nothing is lit, near enough that the grid's squares stay numbers.
const FAR: f32 = 1e15;

/// Whether all its numbers are ones the grid can sort.
pub const Lamp.is_placed := fn(lamp: *Lamp) -> b8 {
    return math.is_finite(lamp.color)
        and math.is_finite(lamp.intensity)
        and lamp.range > 0.0
        and math.length(lamp.position) + lamp.range <= FAR;
};

@gpu.layout(.std430)
pub const Cell := struct {
    count: u32 = 0;
    /// Four lamps a word, the first in the lowest byte.
    lamps: u32[CELL_LIGHTS / 4] = .{ 0, 0, 0, 0 };
};

/// The number of the `slot`th lamp of a cell.
pub const Cell.lamp := fn(cell: *Cell, slot: u32) -> u32 {
    return (cell.lamps[slot / 4] >> (slot % 4 * 8)) & 0xFF;
};

pub const Grid := struct {
    /// The corner on x and z.
    origin: f32x2;
    cells_per_unit: f32;
    /// `CELLS` rows along z of `CELLS` along x.
    cells: Slice(*Cell);
    lamps: Slice(*Lamp);
    /// Lamps a full cell left out, over all cells. Where it is not 0, some ground is darker than its lamps would make it.
    left_out: u32;
};

/// How near a lamp is to a cell, both squared and as a share of its reach.
const Nearness := struct {
    gap: f32;
    middle: f32;
};

const Nearness.is_before := fn(left: Nearness, right: Nearness) -> b8 {
    return left.gap < right.gap or (left.gap == right.gap and left.middle < right.middle);
};

const LISTED: u64 = convert.exact(u64, CELL_LIGHTS);

const Kept := struct {
    nearness: Nearness;
    lamp: u32;
};

/// The grid spans all the lamps' reach, so it moves with them and never with the camera. `lamps` stays where it is,
/// and each of them `is_placed`.
pub const Grid.create := fn(memory: *mut arena.Arena, lamps: Slice(*Lamp)) -> Result(Grid, arena.OutOfMemory)
requires lamps.count <= LIGHTS_MAX
{
    let count := convert.exact(u64, CELLS) * convert.exact(u64, CELLS);
    // `push_slice` leaves each cell as `Cell` defaults it, which is empty.
    let cells := memory.push_slice(Cell, count)!;
    if lamps.count == 0 {
        return .{ origin = .{ 0, 0 }, cells_per_unit = 1.0, cells, lamps, left_out = 0 };
    }
    let mut low := lamps[0].position.xz - lamps[0].range;
    let mut high := lamps[0].position.xz + lamps[0].range;
    let mut reach: f32 = 0.0;
    for lamp in lamps {
        low = math.min(low, lamp.position.xz - lamp.range);
        high = math.max(high, lamp.position.xz + lamp.range);
        reach = math.max(reach, lamp.range);
    }
    let side := math.max(math.max(high.x - low.x, high.y - low.y) / convert.exact(f32, CELLS), 2.0 * reach / SPAN);

    let scratch := arena.scratch(memory);
    let start := scratch.scope_begin();
    defer scratch.scope_end(start);
    let kept := scratch.push_uninitialized(Kept, count * LISTED)!;
    let mut left_out: u32 = 0;
    for number in 0 .. lamps.count {
        let lamp := &lamps[number];
        let first := cell_at((lamp.position.xz - lamp.range - low) / side);
        let last := cell_at((lamp.position.xz + lamp.range - low) / side);
        for row in first.y ..= last.y {
            for column in first.x ..= last.x {
                let corner := low + f32x2.{ convert.exact(f32, column), convert.exact(f32, row) } * side;
                let nearness := nearness_of(lamp, corner, side);
                if nearness.gap >= 1.0 {
                    continue;
                }
                let index := convert.exact(u64, row * CELLS + column);
                let list := kept[index * LISTED .. (index + 1) * LISTED];
                if not list_insert(list, &mut cells[index].count, .{ nearness, lamp = convert.truncate(u32, number) }) {
                    left_out += 1;
                }
            }
        }
    }
    for index in 0 .. cells.count {
        let cell := &mut cells[index];
        for slot in 0 .. cell.count {
            let lamp := kept[index * LISTED + convert.exact(u64, slot)].lamp;
            cell.lamps[slot / 4] = cell.lamps[slot / 4] | (lamp << (slot % 4 * 8));
        }
    }
    return .{ origin = low, cells_per_unit = 1.0 / side, cells, lamps, left_out };
};

const cell_at := fn(at: f32x2) -> u32x2 {
    let last := convert.exact(f32, CELLS - 1);
    let held := math.clamp(at, f32x2.{ 0, 0 } ..= f32x2.{ last, last });
    return .{ convert.truncate(u32, held.x), convert.truncate(u32, held.y) };
};

const nearness_of := fn(lamp: *Lamp, corner: f32x2, side: f32) -> Nearness {
    let place := lamp.position.xz;
    let gap := place - math.clamp(place, corner ..= corner + side);
    let middle := place - (corner + side * 0.5);
    let reach := lamp.range * lamp.range;
    return .{ gap = math.dot(gap, gap) / reach, middle = math.dot(middle, middle) / reach };
};

/// Keeps the list nearest first, the earlier lamp before one as near. False when one had to be left out.
const list_insert := fn(list: Slice(*mut Kept), count: *mut u32, item: Kept) -> b8 {
    let mut place := *count;
    while place > 0 and item.nearness.is_before(list[place - 1].nearness) limit iterations CELL_LIGHTS {
        place -= 1;
    }
    if place == CELL_LIGHTS {
        return false;
    }
    let is_full := *count == CELL_LIGHTS;
    if not is_full {
        *count += 1;
    }
    let mut slot := *count - 1;
    while slot > place limit iterations CELL_LIGHTS {
        list[slot] = list[slot - 1];
        slot -= 1;
    }
    list[place] = item;
    return not is_full;
};
