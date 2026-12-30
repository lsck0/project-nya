//! Boards of squares, hexagons and triangles: which cell a point is in, what is beside it, how far it is to another and
//! what lies between.
//!
//! ```nya
//! const BOARD: tile.Grid = .{ kind = .hex_pointy, size = 32.0 };
//! let hovered := BOARD.cell_at(pointer);
//! for cell in BOARD.range(hovered, 2) {
//!     tint(BOARD.corners(cell));
//! }
//! ```
//!
//! Cells are numbered by `s32`, and no question about them traps: a neighbour, a ring or a range leaves out what would
//! lie past the last number, and a point out there is in the last cell.
scope tile;

const .{ convert, list, math } := scope "std";

/// Column and row on squares and triangles. On hexagons the axial `q` and `r`, whose columns lean by half a cell for
/// each row; `to_offset` straightens them.
pub const Cell := s32x2;

pub const Kind := enum u8 {
    square;
    /// Squares whose eight neighbours include those at the corners.
    square_diagonal;
    /// Hexagons with a corner up, in rows.
    hex_pointy;
    /// Hexagons with an edge up, in columns.
    hex_flat;
    /// Triangles pointing up and down by turns, up in cell `(0, 0)`.
    triangle;
};

pub const Kind.is_hex := fn(kind: Kind) -> b8 {
    return kind == .hex_pointy or kind == .hex_flat;
};

pub const Grid := struct {
    kind: Kind;
    /// The side of a square or a triangle, and of a hexagon from the centre to a corner, which is the same.
    size: f32;
    /// Where cell `(0, 0)` is: its top left corner, on hexagons its centre.
    origin: f32x2 = .{ 0.0, 0.0 };
} requires size > 0.0 and size < f32.infinity and math.is_finite(origin);

const ROOT_3 := 1.7320508075688772935274463415058723669428;

/// The six cells around a hexagon, counter-clockwise from the right where y points down.
const HEX_STEPS: Cell[6] = .{ .{ 1, 0 }, .{ 1, -1 }, .{ 0, -1 }, .{ -1, 0 }, .{ -1, 1 }, .{ 0, 1 } };

/// The corners of a hexagon of side 1 around its centre, counter-clockwise from the right where y points down: the
/// cosine and sine of the angles, which `Grid.corners` would otherwise ask the maths library for at each call.
/// A pointy one starts at -30 degrees.
const HEX_POINTY_CORNERS: f32x2[6] = .{
    .{ 0.8660254037844386, -0.5 },
    .{ 0.8660254037844386, 0.5 },
    .{ 0.0, 1.0 },
    .{ -0.8660254037844386, 0.5 },
    .{ -0.8660254037844386, -0.5 },
    .{ 0.0, -1.0 },
};

/// A flat one starts at 0 degrees.
const HEX_FLAT_CORNERS: f32x2[6] = .{
    .{ 1.0, 0.0 },
    .{ 0.5, 0.8660254037844386 },
    .{ -0.5, 0.8660254037844386 },
    .{ -1.0, 0.0 },
    .{ -0.5, -0.8660254037844386 },
    .{ 0.5, -0.8660254037844386 },
};

/// The four that share an edge with a square, then the four at its corners.
const SQUARE_STEPS: Cell[8] = .{
    .{ 1, 0 },
    .{ 0, -1 },
    .{ -1, 0 },
    .{ 0, 1 },
    .{ 1, -1 },
    .{ -1, -1 },
    .{ -1, 1 },
    .{ 1, 1 },
};

/// A hexagon as `(q, r, s)`, which always sum to 0: a step in any of the six directions changes two of them by one.
pub const hex_to_cube := fn(cell: Cell) -> s64x3 {
    let column := s64.(cell.x);
    let row := s64.(cell.y);
    return .{ column, row, -column - row };
};

/// `.none` where the three do not sum to 0, or the cell has no number.
pub const hex_from_cube := fn(cube: s64x3) -> ?Cell {
    let column := convert.checked(s32, cube.x)?;
    let row := convert.checked(s32, cube.y)?;
    return if cube.z == -s64.(column) - s64.(row) { .some(.{ column, row }) } else { .none };
};

/// A hexagon's column and row as an array holds a board: the odd rows of a pointy one shifted right, the odd columns of
/// a flat one down. Held at the ends of `s32`.
pub const Grid.to_offset := fn(grid: Grid, cell: Cell) -> s32x2
requires grid.kind.is_hex()
{
    return if grid.kind == .hex_pointy {
        .{ math.add_saturate(cell.x, math.div_floor(cell.y, 2)), cell.y }
    } else {
        .{ cell.x, math.add_saturate(cell.y, math.div_floor(cell.x, 2)) }
    };
};

pub const Grid.from_offset := fn(grid: Grid, offset: s32x2) -> Cell
requires grid.kind.is_hex()
{
    return if grid.kind == .hex_pointy {
        .{ math.subtract_saturate(offset.x, math.div_floor(offset.y, 2)), offset.y }
    } else {
        .{ offset.x, math.subtract_saturate(offset.y, math.div_floor(offset.x, 2)) }
    };
};

/// The cell `point` is in, on an edge one of the two beside it. A NaN counts as 0.
pub const Grid.cell_at := fn(grid: Grid, point: f32x2) -> Cell {
    let local := (point - grid.origin) / grid.size;
    switch grid.kind {
        case .square, .square_diagonal: { return .{ whole(math.floor(local.x)), whole(math.floor(local.y)) }; };
        case .hex_pointy: { return hex_round(.{ (ROOT_3 * local.x - local.y) / 3.0, 2.0 * local.y / 3.0 }); };
        case .hex_flat: { return hex_round(.{ 2.0 * local.x / 3.0, (ROOT_3 * local.y - local.x) / 3.0 }); };
        case .triangle: {
            // A strip half a side wide holds the right half of one triangle and the left half of the next, and a
            // diagonal parts them.
            let row := local.y / (ROOT_3 * 0.5);
            let column := local.x * 2.0;
            // Held at the ends of `s32` only once it is known which of the two it is.
            let strip := convert.saturate(s64, math.floor(column));
            let corner: Cell = .{ convert.saturate(s32, strip), whole(math.floor(row)) };
            let right := column - math.floor(column);
            let down := row - math.floor(row);
            let is_in_right := if is_up(corner) { right + down > 1.0 } else { right > down };
            let reached := if is_in_right { strip } else { math.subtract_saturate(strip, 1) };
            return .{ convert.saturate(s32, reached), corner.y };
        };
    }
};

/// The centre of a square or a hexagon, a triangle's centroid.
pub const Grid.center := fn(grid: Grid, cell: Cell) -> f32x2 {
    let place: f32x2 = .{ real(cell.x), real(cell.y) };
    let local: f32x2 = switch grid.kind {
        case .square, .square_diagonal: { place + 0.5 };
        case .hex_pointy: { .{ ROOT_3 * (place.x + place.y * 0.5), 1.5 * place.y } };
        case .hex_flat: { .{ 1.5 * place.x, ROOT_3 * (place.x * 0.5 + place.y) } };
        case .triangle: {
            let below := if is_up(cell) { 2.0 / 3.0 } else { 1.0 / 3.0 };
            .{ (place.x + 1.0) * 0.5, (place.y + below) * (ROOT_3 * 0.5) }
        };
    };
    return grid.origin + local * grid.size;
};

/// Going around the cell: 4, 6 or 3 of them.
pub const Grid.corners := fn(grid: Grid, cell: Cell) -> list.Fixed(f32x2, 6) {
    let mut corners: list.Fixed(f32x2, 6) = .{};
    let center := grid.center(cell);
    switch grid.kind {
        case .square, .square_diagonal: {
            corners.count = 4;
            corners[0] = center + f32x2.{ -0.5, -0.5 } * grid.size;
            corners[1] = center + f32x2.{ 0.5, -0.5 } * grid.size;
            corners[2] = center + f32x2.{ 0.5, 0.5 } * grid.size;
            corners[3] = center + f32x2.{ -0.5, 0.5 } * grid.size;
        };
        case .hex_pointy, .hex_flat: {
            corners.count = 6;
            let offsets: Slice(*f32x2) = if grid.kind == .hex_pointy { HEX_POINTY_CORNERS[..] } else { HEX_FLAT_CORNERS[
                ..
            ] };
            for index in u64.(0) .. 6 {
                corners[index] = center + offsets[index] * grid.size;
            }
        };
        case .triangle: {
            corners.count = 3;
            // From the corner of the box around it, whose width is the side.
            let near := grid.origin + f32x2.{ real(cell.x) * 0.5, real(cell.y) * (ROOT_3 * 0.5) } * grid.size;
            let width: f32x2 = .{ grid.size, 0.0 };
            let height: f32x2 = .{ 0.0, grid.size * (ROOT_3 * 0.5) };
            if is_up(cell) {
                corners[0] = near + width * 0.5;
                corners[1] = near + width + height;
                corners[2] = near + height;
            } else {
                corners[0] = near;
                corners[1] = near + width;
                corners[2] = near + width * 0.5 + height;
            }
        };
    }
    return corners;
};

/// The cells one step away: 4, 8, 6 or 3 of them, and fewer at the ends of `s32`.
pub const Grid.neighbours := fn(grid: Grid, cell: Cell) -> list.Fixed(Cell, 8) {
    // A triangle that points up has its flat edge, and so its third neighbour, below.
    let triangle_steps: Cell[3] = .{ .{ 1, 0 }, .{ 0, if is_up(cell) { 1 } else { -1 } }, .{ -1, 0 } };
    let steps: Slice(*Cell) = switch grid.kind {
        case .square: { SQUARE_STEPS[..4] };
        case .square_diagonal: { SQUARE_STEPS[..] };
        case .hex_pointy, .hex_flat: { HEX_STEPS[..] };
        case .triangle: { triangle_steps[..] };
    };
    let mut cells: list.Fixed(Cell, 8) = .{};
    for step in steps {
        let next: s64x2 = .{ s64.(cell.x) + step.x, s64.(cell.y) + step.y };
        if let .some(column) := convert.checked(s32, next.x) and let .some(row) := convert.checked(s32, next.y) {
            cells[cells.count] = .{ column, row };
            cells.count += 1;
        }
    }
    return cells;
};

/// The fewest steps from neighbour to neighbour, in closed form for each kind: the sum of the steps of each of the ways
/// `moves` makes of the way between two cells, which is also its length.
pub const Grid.distance := fn(grid: Grid, from: Cell, to: Cell) -> u64 {
    let across := s64.(to.x) - from.x;
    let down := s64.(to.y) - from.y;
    let steps: s64 = switch grid.kind {
        case .square: { math.abs(across) + math.abs(down) };
        case .square_diagonal: { math.max(math.abs(across), math.abs(down)) };
        case .hex_pointy, .hex_flat: { (math.abs(across) + math.abs(down) + math.abs(across + down)) / 2 };
        case .triangle: {
            let start := bands_of(from);
            let end := bands_of(to);
            math.abs(end.x - start.x) + math.abs(end.y - start.y) + math.abs(end.z - start.z)
        };
    };
    return convert.exact(u64, steps);
};

/// The cells along the straight line between two centres, both ends among them, each a neighbour of the last. There are
/// `distance + 1`. In whole numbers, so it is as straight between far cells as near ones, and where it runs along an
/// edge or through a corner it takes the same side both ways.
pub const Grid.line := fn(grid: Grid, from: Cell, to: Cell) -> Line {
    return .{ moves = grid.moves(from, to), steps = grid.distance(from, to), column = from.x, row = from.y };
};

/// The cells `radius` steps from `center`, row by row.
pub const Grid.ring := fn(grid: Grid, center: Cell, radius: u32) -> Area {
    return area_create(grid, center, radius, radius);
};

/// The cells at most `radius` steps from `center`, itself among them, row by row.
pub const Grid.range := fn(grid: Grid, center: Cell, radius: u32) -> Area {
    return area_create(grid, center, 0, radius);
};

/// One of up to three kinds of step that the way between two cells is made of. Each crosses one family of the grid's
/// lines, at even distances along the way.
const Move := struct {
    /// Onto the next cell.
    column: s64;
    row: s64;
    /// How often in all, and how often so far.
    count: s64;
    done: s64 = 0;
    /// How far the first line is from the start and how far the whole way goes, with `PITCH` from one line to the next.
    first: s64;
    span: s64;
    /// How much sooner the lines come when the way is moved off the centres by next to nothing. Decides between two
    /// that would come at once.
    lead: s64;
};

/// The centre of a triangle is a third or two thirds of the way between two lines, any other's a half.
const PITCH: s64 = 6;
const HALF: s64 = 3;

/// `crossed` lines, below zero backward, from a place `start` past a line to one `end` past another. `step` and `lead`
/// are those of a line crossed forward.
const move_create := fn(step: s64x2, crossed: s64, start: s64, end: s64, lead: s64) -> Move {
    let direction: s64 = if crossed < 0 { -1 } else { 1 };
    return .{
        column = step.x * direction,
        row = step.y * direction,
        count = math.abs(crossed),
        first = if crossed < 0 { start } else { PITCH - start },
        span = math.abs(crossed * PITCH + end - start),
        lead = lead * direction,
    };
};

/// Whether its next line comes before the other's. Places are shares of the way, compared by their products.
const Move.is_before := fn(move: *Move, other: *Move) -> b8 {
    let here := s128.(move.done * PITCH + move.first) * other.span;
    let there := s128.(other.done * PITCH + other.first) * move.span;
    if here != there {
        return here < there;
    }
    return s128.(move.lead) * other.span > s128.(other.lead) * move.span;
};

/// The way from one cell to another. Its counts sum to the distance.
const Grid.moves := fn(grid: Grid, from: Cell, to: Cell) -> Move[3] {
    if grid.kind == .triangle {
        // Rows, then the lines along the left edge of an upward triangle, then those along its right one.
        let start := bands_of(from);
        let end := bands_of(to);
        let start_near: s64 = if is_up(from) { 2 } else { 4 };
        let end_near: s64 = if is_up(to) { 2 } else { 4 };
        return .{
            move_create(.{ 0, 1 }, end.x - start.x, PITCH - start_near, PITCH - end_near, 2),
            move_create(.{ 1, 0 }, end.y - start.y, start_near, end_near, 2),
            move_create(.{ 1, 0 }, end.z - start.z, PITCH - start_near, PITCH - end_near, 0),
        };
    }
    let across := s64.(to.x) - from.x;
    let down := s64.(to.y) - from.y;
    let lean: s64 = if (across < 0) == (down < 0) { 1 } else { -1 };
    // The way is moved off by one column to so many rows, a direction in which none goes from centre to centre through
    // a corner of this kind. So two lines that come at once never have the same lead.
    let lead_row: s64 = if grid.kind == .square_diagonal { 3 } else { 2 };
    if grid.kind == .square or (grid.kind.is_hex() and lean > 0) {
        return .{
            move_create(.{ 1, 0 }, across, HALF, HALF, 1),
            move_create(.{ 0, 1 }, down, HALF, HALF, lead_row),
            move_create(.{ 1, 1 }, 0, HALF, HALF, 0),
        };
    }
    // One step does both as long as both are left to do.
    let is_wide := math.abs(across) > math.abs(down);
    let joined := if is_wide { down * lean } else { across };
    return .{
        move_create(.{ 1, 0 }, across - joined, HALF, HALF, 1 - lead_row * lean),
        move_create(.{ 0, 1 }, down - joined * lean, HALF, HALF, lead_row - lean),
        move_create(.{ 1, lean }, joined, HALF, HALF, if is_wide { lead_row * lean } else { 1 }),
    };
};

/// Between which two lines of each family a triangle lies.
const bands_of := fn(cell: Cell) -> s64x3 {
    let column := s64.(cell.x);
    let row := s64.(cell.y);
    return .{ row, math.div_floor(column + row, 2), math.div_ceil(column - row, 2) };
};

/// What `Grid.line` walks.
pub const Line := struct {
    moves: Move[3];
    steps: u64;
    /// How many cells it has given.
    given: u64 = 0;
    /// The last one.
    column: s64;
    row: s64;
};

pub const Line.Item := Cell;

pub const Line.next := fn(line: *mut Line) -> ?Cell {
    if line.given > line.steps {
        return .none;
    }
    if line.given > 0 {
        let mut soonest: ?u64 = .none;
        for index in u64.(0) .. 3 {
            if line.moves[index].done == line.moves[index].count {
                continue;
            }
            if let .some(other) := soonest and not line.moves[index].is_before(&line.moves[other]) {
                continue;
            }
            soonest = .some(index);
        }
        let .some(index) := soonest else {
            unreachable("a line has steps left until its last cell");
        };
        line.moves[index].done += 1;
        line.column += line.moves[index].column;
        line.row += line.moves[index].row;
    }
    line.given += 1;
    // Between triangles in the last column a way may lean out of `s32` by one.
    return .some(.{ convert.saturate(s32, line.column), convert.saturate(s32, line.row) });
};

/// What `Grid.ring` and `Grid.range` walk.
pub const Area := struct {
    grid: Grid;
    center: Cell;
    nearest: u64;
    furthest: u64;
    /// The box around them, as much of it as `s32` numbers.
    low: s64x2;
    high: s64x2;
    /// The next to look at.
    column: s64;
    row: s64;
};

pub const Area.Item := Cell;

/// A step moves a cell by at most one on each axis, so the box reaches `furthest` around the centre. Between triangles
/// only every second step can change the row.
const area_create := fn(grid: Grid, center: Cell, nearest: u32, furthest: u32) -> Area {
    let rows := if grid.kind == .triangle { math.div_ceil(s64.(furthest), 2) } else { s64.(furthest) };
    let low: s64x2 = .{
        math.max(s64.(center.x) - furthest, s64.(s32.minimum)),
        math.max(s64.(center.y) - rows, s64.(s32.minimum)),
    };
    let high: s64x2 = .{
        math.min(s64.(center.x) + furthest, s64.(s32.maximum)),
        math.min(s64.(center.y) + rows, s64.(s32.maximum)),
    };
    return .{ grid, center, nearest, furthest, low, high, column = low.x, row = low.y };
};

pub const Area.next := fn(area: *mut Area) -> ?Cell {
    while area.row <= area.high.y limit none {
        while area.column <= area.high.x limit none {
            let cell: Cell = .{ convert.exact(s32, area.column), convert.exact(s32, area.row) };
            let distance := area.grid.distance(area.center, cell);
            // The next in the row is a neighbour, so as many as the distance is off by can be passed over. That finds
            // the ends of a row in a few looks, however long it is.
            if distance < area.nearest {
                area.column += convert.exact(s64, area.nearest - distance);
            } else if distance > area.furthest {
                area.column += convert.exact(s64, distance - area.furthest);
            } else {
                area.column += 1;
                return .some(cell);
            }
        }
        area.column = area.low.x;
        area.row += 1;
    }
    return .none;
};

const real := fn(place: s32) -> f32 {
    return convert.round_nearest(f32, place);
};

const whole := fn(place: f32) -> s32 {
    return convert.saturate(s32, place);
};

/// Whether a triangle points up.
const is_up := fn(cell: Cell) -> b8 {
    return ((math.bits(cell.x) ^ math.bits(cell.y)) & 1) == 0;
};

/// The hexagon that holds a place between the cells. Of the three cube coordinates the one that was rounded furthest is
/// made from the other two, so they still sum to 0.
const hex_round := fn(place: f32x2) -> Cell {
    let third := -place.x - place.y;
    let mut column := math.round(place.x);
    let mut row := math.round(place.y);
    let rest := math.round(third);
    let column_miss := math.abs(column - place.x);
    let row_miss := math.abs(row - place.y);
    let rest_miss := math.abs(rest - third);
    if column_miss > row_miss and column_miss > rest_miss {
        column = -row - rest;
    } else if row_miss > rest_miss {
        row = -column - rest;
    }
    return .{ whole(column), whole(row) };
};

