//! What a cell sees over a grid whose blocked cells are opaque: `Sight` for all of it at once, by Albert Ford's
//! symmetric shadowcasting, and `hidden_by` for one line. Both agree, and both are symmetric between open cells: who
//! sees is seen.
scope sight;

const .{ arena, convert, live, math, meta } := scope "std";
const .{ Cell, Grid } := scope "engine/nav/grid";

const COMPUTED: u64 = 0;
const VISIBLE: u64 = 1;
const SIGHT: live.Kind = .{
    name = "nav sight",
    numbers = .{ .{ name = "computed" }, .{ name = "visible cells" } },
    links = .{ "grid" },
};

/// The cells seen from one origin, with the memory to see from another.
pub const Sight := struct {
    grid: *Grid;
    origin: Cell = .{ x = 0, y = 0 };
    radius: u32 = 0;
    visible_count: u32 = 0;
    /// A bit a cell, row by row.
    visible: Slice(*mut u64);
    rows: Slice(*mut Row);
    object: live.Object = .{};
};

/// A slope, how far across a row for each row further out.
const Slope := struct {
    across: s64;
    along: s64;
};

const Previous := enum u8 {
    none;
    open;
    wall;
};

/// The part of one row of a quadrant between two slopes, walked column by column.
const Row := struct {
    depth: s64;
    column: s64;
    start: Slope;
    end: Slope;
    previous: Previous = .none;
};

pub const Sight.create := fn(
    memory: *mut arena.Arena,
    grid: *Grid,
    site: meta.Location = meta.caller(),
) -> Result(Sight, arena.OutOfMemory) {
    let cells := u64.(grid.width) * grid.height;
    let sight: Sight = .{
        grid,
        visible = memory.push_slice(u64, (cells + 63) / 64)!,
        rows = memory.push_uninitialized(Row, math.max(grid.width, grid.height))!,
        object = context.live.open(&SIGHT, "", site),
    };
    context.live.link_set(sight.object, 0, grid.object);
    context.live.capacity_set(sight.object, VISIBLE, cells);
    return sight;
};

#resource.Release
pub const Sight.destroy := fn(sight: *mut Sight) {
    context.live.close(sight.object);
    sight.object = .{};
};

/// Sees from `origin` as far as `radius` cells, a cell at distance `radius` included. Walls are seen, what is behind
/// them is not.
pub const Sight.compute := fn(sight: *mut Sight, origin: Cell, radius: u32)
requires sight.grid.contains(origin)
{
    @trace("nav.sight") {
        sight.visible_clear();
        sight.visible_count = 0;
        sight.origin = origin;
        sight.radius = radius;
        sight.reveal(origin);
        // Every row past the grid's longer side is off it, all wall.
        let depth_max := math.min(u64.(radius), sight.rows.count);
        for quadrant in meta.values(Quadrant) {
            sight.scan(quadrant, convert.exact(s64, depth_max));
        }
        context.live.add(sight.object, COMPUTED);
        context.live.set(sight.object, VISIBLE, sight.visible_count);
    }
};

/// Clears what the last compute saw, which lies in the square of its radius around its origin: from each row of that
/// square the bits between its first and last column.
const Sight.visible_clear := fn(sight: *mut Sight) {
    let width := convert.exact(s64, sight.grid.width);
    let height := convert.exact(s64, sight.grid.height);
    let radius := s64.(sight.radius);
    let x_first := math.max(s64.(sight.origin.x) - radius, 0);
    let x_last := math.min(s64.(sight.origin.x) + radius, width - 1);
    let y_first := math.max(s64.(sight.origin.y) - radius, 0);
    let y_last := math.min(s64.(sight.origin.y) + radius, height - 1);
    for y in y_first ..= y_last {
        sight.bits_clear(convert.exact(u64, y * width + x_first), convert.exact(u64, y * width + x_last));
    }
};

/// Clears bits `first` to `last`, both included.
const Sight.bits_clear := fn(sight: *mut Sight, first: u64, last: u64) {
    let first_mask := ~u64.(0) << (first % 64);
    let last_mask := ~u64.(0) >> (63 - last % 64);
    if first / 64 == last / 64 {
        sight.visible[first / 64] = sight.visible[first / 64] & ~(first_mask & last_mask);
        return;
    }
    sight.visible[first / 64] = sight.visible[first / 64] & ~first_mask;
    for word in first / 64 + 1 .. last / 64 {
        sight.visible[word] = 0;
    }
    sight.visible[last / 64] = sight.visible[last / 64] & ~last_mask;
};

/// False off the grid.
pub const Sight.is_visible := fn(sight: *Sight, cell: Cell) -> b8 {
    let .some(bit) := sight.bit_of(cell) else {
        return false;
    };
    return (sight.visible[bit / 64] & (u64.(1) << (bit % 64))) != 0;
};

const Sight.bit_of := fn(sight: *Sight, cell: Cell) -> ?u64 {
    if not sight.grid.contains(cell) {
        return .none;
    }
    return .some(math.bits(s64.(cell.y)) * sight.grid.width + math.bits(s64.(cell.x)));
};

const Sight.reveal := fn(sight: *mut Sight, cell: Cell) {
    let .some(bit) := sight.bit_of(cell) else {
        return;
    };
    let x := s64.(cell.x) - sight.origin.x;
    let y := s64.(cell.y) - sight.origin.y;
    if math.bits(x * x + y * y) > u64.(sight.radius) * sight.radius or sight.is_visible(cell) {
        return;
    }
    let word := &mut sight.visible[bit / 64];
    *word = *word | (u64.(1) << (bit % 64));
    sight.visible_count += 1;
};

const Quadrant := enum u8 {
    north;
    east;
    south;
    west;
};

const Quadrant.cell := fn(quadrant: Quadrant, origin: Cell, depth: s64, column: s64) -> Cell {
    let x := s64.(origin.x);
    let y := s64.(origin.y);
    return switch quadrant {
        case .north: { cell_make(x + column, y - depth) };
        case .east: { cell_make(x + depth, y + column) };
        case .south: { cell_make(x + column, y + depth) };
        case .west: { cell_make(x - depth, y + column) };
    };
};

const cell_make := fn(x: s64, y: s64) -> Cell {
    return .{ x = convert.saturate(s32, x), y = convert.saturate(s32, y) };
};

/// The row's first column is the first cell the start slope reaches, a tie rounded up.
const row_begin := fn(depth: s64, start: Slope, end: Slope) -> Row {
    let column := math.div_floor(2 * depth * start.across + start.along, 2 * start.along);
    return .{ depth, column, start, end };
};

/// One quadrant. An open run that a wall ends begins a deeper row, and one that reaches its row's end turns into the
/// next, so a stack of one row a depth is enough.
const Sight.scan := fn(sight: *mut Sight, quadrant: Quadrant, depth_max: s64) {
    if depth_max < 1 {
        return;
    }
    let mut count: u64 = 1;
    sight.rows[0] = row_begin(1, .{ across = -1, along = 1 }, .{ across = 1, along = 1 });
    while count > 0 limit none {
        let row := &mut sight.rows[count - 1];
        let depth := row.depth;
        if row.column > math.div_ceil(2 * depth * row.end.across - row.end.along, 2 * row.end.along) {
            if row.previous is .open and depth < depth_max {
                *row = row_begin(depth + 1, row.start, row.end);
            } else {
                count -= 1;
            }
            continue;
        }

        let column := row.column;
        let cell := quadrant.cell(sight.origin, depth, column);
        let is_wall := not sight.grid.is_open(cell);
        // An open cell counts only with its middle between the slopes, which is what makes sight symmetric.
        let is_centred := column * row.start.along >= depth * row.start.across
            and column * row.end.along <= depth * row.end.across;
        if is_wall or is_centred {
            sight.reveal(cell);
        }

        let edge: Slope = .{ across = 2 * column - 1, along = 2 * depth };
        let previous := row.previous;
        if previous is .wall and not is_wall {
            row.start = edge;
        }
        row.previous = if is_wall { .wall } else { .open };
        row.column += 1;
        if previous is .open and is_wall and depth < depth_max {
            sight.rows[count] = row_begin(depth + 1, row.start, edge);
            count += 1;
        }
    }
};

/// The first blocked cell between two, their own left out, that hides one from the other; `.none` when nothing does.
pub const hidden_by := fn(grid: *Grid, from: Cell, to: Cell) -> ?Cell {
    let x := s64.(to.x) - from.x;
    let y := s64.(to.y) - from.y;
    let is_vertical := math.abs(y) >= math.abs(x);
    let line: Line = .{ from, is_vertical, step = if (if is_vertical { y } else { x }) < 0 { -1 } else { 1 } };
    let length := math.max(math.abs(x), math.abs(y));
    let across := if is_vertical { x } else { y };

    // Whether the line has become the very edge of what is still seen along it, on either side. Such a line ends where
    // it runs between two cells and the one on the side it is left with is blocked.
    let mut at_start := length > 0 and across == -length;
    let mut at_end := length > 0 and across == length;
    for depth in 1 .. length {
        let offset := across * depth;
        if math.rem_floor(offset, length) != 0 and math.rem_floor(2 * offset, length) == 0 {
            // Between two cells of this row it goes on through either that is open and still in sight.
            let below := math.div_floor(offset, length);
            let is_open_below := not at_start and grid.is_open(line.cell(depth, below));
            let is_open_above := not at_end and grid.is_open(line.cell(depth, below + 1));
            if not is_open_below and not is_open_above {
                return .some(line.cell(depth, if at_start { below + 1 } else { below }));
            }
            at_start = not is_open_below;
            at_end = not is_open_above;
        } else {
            let cell := line.cell(depth, math.div_floor(2 * offset + length, 2 * length));
            if not grid.is_open(cell) {
                return .some(cell);
            }
        }
    }
    return .none;
};

/// A line by its longer axis.
const Line := struct {
    from: Cell;
    is_vertical: b8;
    step: s64;
};

const Line.cell := fn(line: Line, along: s64, across: s64) -> Cell {
    let x := s64.(line.from.x);
    let y := s64.(line.from.y);
    return if line.is_vertical {
        cell_make(x + across, y + line.step * along)
    } else {
        cell_make(x + line.step * along, y + across)
    };
};
