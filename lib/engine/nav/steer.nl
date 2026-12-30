//! Steering: each function reads where a body is and how it moves, and returns the change of velocity it wants. Combine
//! them in the order they matter and integrate once a tick. In a 3D world bodies steer on the ground plane, so pass x
//! and z.
//!
//! ```nya
//! let wants: nav.Want[2] = .{
//!     .{ change = nav.separate(body, neighbours, 0.8) },
//!     .{ change = nav.seek(body, body.position + flow.direction(cell)) },
//! };
//! velocity = nav.integrate(body, nav.combine(wants[..], body.speed_max), force_max, seconds);
//! ```
//!
//! `avoid` turns the velocity wanted into one that hits nobody and no wall, by optimal reciprocal collision avoidance
//! as RVO2 builds it, and is set as it is.
scope steer;

const .{ arena, convert, list, live, log, math, random } := scope "std";
const .{ Cell, Grid } := scope "engine/nav/grid";

/// The most neighbours and the most walls one avoidance weighs, one half plane each. Pass the nearest.
pub const NEIGHBOURS_MAX: u64 = 32;
pub const WALLS_MAX: u64 = 32;
const LINES_MAX: u64 = NEIGHBOURS_MAX + WALLS_MAX;

const LENGTH_MIN: f32 = 1e-6;
const PARALLEL: f32 = 1e-5;
const COVERED: f32 = 1e-5;
const ZERO: f32x2 = .{ 0.0, 0.0 };

/// A moving disc.
pub const Body := struct {
    position: f32x2;
    velocity: f32x2 = .{ 0.0, 0.0 };
    speed_max: f32;
    radius: f32 = 0.0;
};

/// Toward `target` at full speed.
pub const seek := fn(body: Body, target: f32x2) -> f32x2 {
    return heading(target - body.position) * body.speed_max - body.velocity;
};

/// Away from `threat` at full speed within `panic_radius` of it, nothing outside.
pub const flee := fn(body: Body, threat: f32x2, panic_radius: f32) -> f32x2 {
    let away := body.position - threat;
    if math.length(away) >= panic_radius {
        return ZERO;
    }
    return heading(away) * body.speed_max - body.velocity;
};

/// Toward `target`, slower in proportion once within `slowing_radius` of it, so it settles there and never passes.
pub const arrive := fn(body: Body, target: f32x2, slowing_radius: f32) -> f32x2
requires slowing_radius > 0
{
    let offset := target - body.position;
    let distance := math.length(offset);
    if distance <= 0 {
        return -body.velocity;
    }
    let speed := body.speed_max * math.min(distance / slowing_radius, 1.0);
    return offset * (speed / distance) - body.velocity;
};

/// A wanderer's place on a circle `distance` ahead of it.
pub const Wander := struct {
    angle: f32 = 0.0;
    radius: f32;
    distance: f32;
    /// The most the angle drifts, in radians a second.
    drift: f32;
};

/// Toward the point on the circle, which drifts by a draw from `generator`, so the same seed walks the same way.
pub const Wander.steer := fn(wander: *mut Wander, body: Body, generator: *mut random.Generator, seconds: f32) -> f32x2 {
    let draw := generator.unit(f32) * 2.0 - 1.0;
    wander.angle = math.fmod(wander.angle + draw * wander.drift * seconds, math.tau);
    let circle: f32x2 = .{ math.cos(wander.angle), math.sin(wander.angle) };
    // One that stands has no ahead, and the circle alone still gives it a direction to set off in.
    let target := heading(body.velocity) * wander.distance + circle * wander.radius;
    return heading(target) * body.speed_max - body.velocity;
};

/// Along `points`, `cursor` the one it goes to, which moves on once the body is within `lookahead` of it. It arrives at
/// the last.
pub const follow := fn(body: Body, points: Slice(*f32x2), cursor: *mut u64, lookahead: f32) -> f32x2
requires points.count > 0 and lookahead > 0
{
    let last := points.count - 1;
    *cursor = math.min(*cursor, last);
    while *cursor < last and math.distance(points[*cursor], body.position) <= lookahead limit iterations points.count {
        *cursor += 1;
    }
    return if *cursor == last { arrive(body, points[last], lookahead) } else { seek(body, points[*cursor]) };
};

/// Away from every neighbour closer than `radius`, harder the closer it is, at most at full speed. One at the very same
/// place has no side to go to and is passed over.
pub const separate := fn(body: Body, neighbours: Slice(*f32x2), radius: f32) -> f32x2
requires radius > 0
{
    let mut push := ZERO;
    for neighbour in neighbours {
        let away := body.position - *neighbour;
        let distance := math.length(away);
        if distance > 0 and distance < radius {
            push += away * ((1.0 - distance / radius) / distance);
        }
    }
    return shortened(push, 1.0) * body.speed_max;
};

pub const Want := struct {
    change: f32x2;
    weight: f32 = 1.0;
};

/// The sum of the wants in their order, cut off at `length_max`, so an early one like separation is never drowned out
/// by a later one.
pub const combine := fn(wants: Slice(*Want), length_max: f32) -> f32x2 {
    let mut total := ZERO;
    let mut left := length_max;
    for want in wants {
        if left <= 0 {
            break;
        }
        let part := shortened(want.change * want.weight, left);
        total += part;
        left -= math.length(part);
    }
    return total;
};

/// The next velocity, `change` limited to what `force_max` does in `seconds` and the whole to the body's top speed.
pub const integrate := fn(body: Body, change: f32x2, force_max: f32, seconds: f32) -> f32x2 {
    return shortened(body.velocity + shortened(change, force_max * seconds), body.speed_max);
};

const heading := fn(vector: f32x2) -> f32x2 {
    return math.normalize_or(vector, ZERO);
};

const shortened := fn(vector: f32x2, length_max: f32) -> f32x2 {
    let length := math.length(vector);
    return if length <= length_max or length <= 0 { vector } else { vector * (length_max / length) };
};

/// Positive where `right` turns left of `left`.
const determinant := fn(left: f32x2, right: f32x2) -> f32 {
    return left.x * right.y - left.y * right.x;
};

const turned_left := fn(vector: f32x2) -> f32x2 {
    return .{ -vector.y, vector.x };
};

const turned_right := fn(vector: f32x2) -> f32x2 {
    return .{ vector.y, -vector.x };
};

// Walls.

/// One edge of a solid outline from `start` to `end`, solid on its left and seen from its right. `before` and `after`
/// are the unit directions of the edges that end and begin at its two ends, and each end says whether the outline turns
/// around the solid there. A lone wall is two edges, one each way.
pub const Wall := struct {
    start: f32x2;
    end: f32x2;
    before: f32x2;
    after: f32x2;
    is_start_convex: b8;
    is_end_convex: b8;
};

/// The edges of a polygon whose corners stand in order with the solid on the left of each edge. Two corners make a lone
/// wall, solid from both sides. A corner that stands where the one before it does counts once.
pub const walls_from_polygon := fn(
    walls: *mut list.DynamicArray(Wall),
    corners: Slice(*f32x2),
) -> Result(void, arena.OutOfMemory)
requires corners.count >= 2
{
    let count := corners.count;
    walls.reserve(walls.items.count + count)!;
    for position in 0 .. count {
        let start := corners[position];
        let end := corners[(position + 1) % count];
        if math.distance(start, end) <= LENGTH_MIN {
            continue;
        }
        let previous := corner_apart(corners, position, count - 1);
        let next := corner_apart(corners, (position + 1) % count, 1);
        _ = walls.push(
            .{
                start,
                end,
                before = math.normalize(start - previous),
                after = math.normalize(next - end),
                is_start_convex = determinant(start - previous, end - start) >= 0,
                is_end_convex = determinant(end - start, next - end) >= 0,
            },
        )!;
    }
};

/// The first corner apart from the one at `from`, `step` further each time. There is one, since an edge has length.
const corner_apart := fn(corners: Slice(*f32x2), from: u64, step: u64) -> f32x2 {
    let mut position := (from + step) % corners.count;
    while math.distance(corners[position], corners[from]) <= LENGTH_MIN limit iterations corners.count {
        position = (position + step) % corners.count;
    }
    return corners[position];
};

/// The four edges of a rectangle, solid inside.
pub const walls_from_rectangle := fn(
    walls: *mut list.DynamicArray(Wall),
    corner: f32x2,
    size: f32x2,
) -> Result(void, arena.OutOfMemory)
requires size.x > 0 and size.y > 0
{
    // In this order the inside is on the left of every edge, whichever way y points.
    let corners: f32x2[4] = .{
        corner,
        .{ corner.x + size.x, corner.y },
        corner + size,
        .{ corner.x, corner.y + size.y },
    };
    walls_from_polygon(walls, corners[..])!;
};

/// The outline between a grid's blocked and open cells, one edge a straight run, `cell_size` a cell from the grid's
/// corner. Off the grid counts as blocked. Read it again once `grid.revision` changed.
pub const walls_from_grid := fn(
    walls: *mut list.DynamicArray(Wall),
    grid: *Grid,
    cell_size: f32,
) -> Result(void, arena.OutOfMemory)
requires cell_size > 0
{
    @trace("nav.walls") {
        let width := convert.exact(s32, grid.width);
        let height := convert.exact(s32, grid.height);
        for y in 0 ..= height {
            outline_read(walls, grid, cell_size, .{ x = 0, y }, width, true)!;
        }
        for x in 0 ..= width {
            outline_read(walls, grid, cell_size, .{ x, y = 0 }, height, false)!;
        }
    }
};

/// The runs of one line between two rows or two columns, `length` cells from the corner `line` on. A run lasts while
/// the same side stays solid.
const outline_read := fn(
    walls: *mut list.DynamicArray(Wall),
    grid: *Grid,
    cell_size: f32,
    line: Cell,
    length: s32,
    is_row: b8,
) -> Result(void, arena.OutOfMemory) {
    let mut run_start: s32 = 0;
    let mut run_side: Side = .none;
    for along in 0 ..= length {
        let side := if along < length { side_of(grid, line, along, is_row) } else { Side.none };
        if side == run_side {
            continue;
        }
        if run_side != .none {
            let start := corner_at(line, run_start, is_row);
            let end := corner_at(line, along, is_row);
            // Solid on the left: past the line for a row walked forward, before it for a column.
            let is_forward := (run_side == .past) == is_row;
            let wall := if is_forward {
                wall_between(grid, start, end, cell_size)
            } else {
                wall_between(grid, end, start, cell_size)
            };
            _ = walls.push(wall)!;
        }
        run_start = along;
        run_side = side;
    }
};

/// Which side of a line between two cells is solid when one of them is.
const Side := enum u8 {
    none;
    before;
    past;
};

const side_of := fn(grid: *Grid, line: Cell, along: s32, is_row: b8) -> Side {
    let past := corner_at(line, along, is_row);
    let before: Cell = if is_row { .{ x = past.x, y = past.y - 1 } } else { .{ x = past.x - 1, y = past.y } };
    let is_before_solid := not grid.is_open(before);
    if is_before_solid != grid.is_open(past) {
        return .none;
    }
    return if is_before_solid { .before } else { .past };
};

const corner_at := fn(line: Cell, along: s32, is_row: b8) -> Cell {
    return if is_row { .{ x = along, y = line.y } } else { .{ x = line.x, y = along } };
};

/// The edge between two corners of the grid. What precedes and follows it is read off the cells around each end, so no
/// outline is traced.
const wall_between := fn(grid: *Grid, start: Cell, end: Cell, cell_size: f32) -> Wall {
    let x := unit_toward(start.x, end.x);
    let y := unit_toward(start.y, end.y);
    let ahead_left := is_solid_beside(grid, end, x - y, y + x);
    let ahead_right := is_solid_beside(grid, end, x + y, y - x);
    let behind_left := is_solid_beside(grid, start, -y - x, x - y);
    let behind_right := is_solid_beside(grid, start, y - x, -x - y);
    let forward: f32x2 = .{ convert.exact(f32, x), convert.exact(f32, y) };
    let inward := turned_left(forward);
    return .{
        start = corner_point(start) * cell_size,
        end = corner_point(end) * cell_size,
        before = if not behind_left { -inward } else if behind_right { inward } else { forward },
        after = if not ahead_left { inward } else if ahead_right { -inward } else { forward },
        is_start_convex = not behind_left or not behind_right,
        is_end_convex = not ahead_left or not ahead_right,
    };
};

const unit_toward := fn(from: s32, to: s32) -> s32 {
    return if to > from { 1 } else if to < from { -1 } else { 0 };
};

const corner_point := fn(corner: Cell) -> f32x2 {
    return .{ convert.round_nearest(f32, corner.x), convert.round_nearest(f32, corner.y) };
};

/// Whether the cell that touches `corner` on the diagonal `x`, `y`, each -1 or 1, is solid.
const is_solid_beside := fn(grid: *Grid, corner: Cell, x: s32, y: s32) -> b8 {
    let cell: Cell = .{
        x = if x < 0 { corner.x - 1 } else { corner.x },
        y = if y < 0 { corner.y - 1 } else { corner.y },
    };
    return not grid.is_open(cell);
};

const Wall.distance_squared := fn(wall: *Wall, point: f32x2) -> f32 {
    let edge := wall.end - wall.start;
    let length := math.dot(edge, edge);
    let along := if length > 0 {
        math.clamp(math.dot(point - wall.start, edge) / length, 0.0 ..= 1.0)
    } else {
        0.0
    };
    let off := point - (wall.start + edge * along);
    return math.dot(off, off);
};

/// Whether `point` stands on the wall's open side within the range.
const Wall.is_near := fn(wall: *Wall, point: f32x2, range_squared: f32) -> b8 {
    return determinant(wall.start - point, wall.end - wall.start) < 0 and wall.distance_squared(point) < range_squared;
};

pub const Nearest := list.Fixed(Wall, WALLS_MAX);

/// The walls whose open side `position` stands on within `range`, the nearest first, at most what `avoid` weighs.
/// Equally near ones keep the order given. It looks at every wall: for a map, `WallIndex` looks at the near ones only.
pub const walls_nearest := fn(walls: Slice(*Wall), position: f32x2, range: f32) -> Nearest {
    let mut nearest: Nearest = .{};
    let mut candidates: Candidates = .{};
    for number in 0 .. walls.count {
        candidates.offer(&mut nearest, &walls[number], number, position, range * range);
    }
    candidates.report(&nearest);
    return nearest;
};

/// What a search for the nearest walls knows of those it holds: each one's squared distance and its number among the
/// walls given. A wall comes in by those, so the answer is the same in whatever order the walls are looked at, and the
/// distance of a wall already held is never worked out again.
const Candidates := struct {
    distances: f32[WALLS_MAX] = .{};
    numbers: u64[WALLS_MAX] = .{};
    /// The near walls that came when the list was full.
    left_out: u64 = 0;
};

/// Holds `wall`, number `number` among the walls given, when `position` stands on its open side within the range.
const Candidates.offer := fn(
    candidates: *mut Candidates,
    nearest: *mut Nearest,
    wall: *Wall,
    number: u64,
    position: f32x2,
    range_squared: f32,
) {
    if not wall.is_near(position, range_squared) {
        return;
    }
    let distance := wall.distance_squared(position);
    let mut slot := nearest.count;
    while slot > 0 and candidates.is_after(slot - 1, distance, number) limit iterations WALLS_MAX {
        slot -= 1;
    }
    candidates.left_out += if nearest.count == WALLS_MAX { 1 } else { 0 };
    if slot == WALLS_MAX {
        return;
    }
    if nearest.count == WALLS_MAX {
        _ = nearest.pop();
    }
    // There is room: the last one just left when there was none.
    let held := nearest.count;
    for back in 0 .. held - slot {
        let from := held - 1 - back;
        candidates.distances[from + 1] = candidates.distances[from];
        candidates.numbers[from + 1] = candidates.numbers[from];
    }
    candidates.distances[slot] = distance;
    candidates.numbers[slot] = number;
    _ = nearest.insert(slot, *wall);
};

/// Whether the wall held in `slot` comes after one at `distance` with number `number`: it is farther, or as far and
/// given later.
const Candidates.is_after := fn(candidates: *Candidates, slot: u64, distance: f32, number: u64) -> b8 {
    let held := candidates.distances[slot];
    return held > distance or (held == distance and candidates.numbers[slot] > number);
};

const Candidates.report := fn(candidates: *Candidates, nearest: *Nearest) {
    // Each agent asks each tick, so a release build does not count.
    if live.IS_MEASURING {
        log.gauge("nav.walls.near", nearest.count);
        log.count("nav.walls.left_out", candidates.left_out);
    }
};

// A map's walls by place.

/// The walls of a map by the squares of a coarse grid they touch, so an agent looks at the walls near it and no more,
/// however many the map has. Built from the walls once, and again once they changed, with `grid.revision`.
pub const WallIndex := struct {
    walls: Slice(*Wall);
    /// The corner of the first square.
    origin: f32x2;
    square_size: f32;
    columns: u32;
    rows: u32;
    /// The walls of square `s` are `members[starts[s] .. starts[s + 1]]`, by their numbers among `walls`, in the order
    /// given. A square is the row times `columns` plus the column.
    starts: Slice(*mut u64);
    members: Slice(*mut u32);
};

/// The squares from one column and row to another, both included.
const Squares := struct {
    first_column: u32;
    last_column: u32;
    first_row: u32;
    last_row: u32;
};

/// `square_size` is best about the range an agent asks within.
pub const WallIndex.create := fn(
    memory: *mut arena.Arena,
    walls: Slice(*Wall),
    square_size: f32,
) -> Result(WallIndex, arena.OutOfMemory)
requires square_size > 0
{
    let mut low := ZERO;
    let mut high := ZERO;
    if walls.count > 0 {
        low = math.min(walls[0].start, walls[0].end);
        high = math.max(walls[0].start, walls[0].end);
    }
    for wall in walls {
        low = math.min(low, math.min(wall.start, wall.end));
        high = math.max(high, math.max(wall.start, wall.end));
    }
    let columns := convert.saturate(u32, math.floor((high.x - low.x) / square_size) + 1.0);
    let rows := convert.saturate(u32, math.floor((high.y - low.y) / square_size) + 1.0);
    let squares := u64.(columns) * rows;
    let mut index: WallIndex = .{
        walls,
        origin = low,
        square_size,
        columns,
        rows,
        starts = memory.push_slice(u64, squares + 1)!,
        members = .{},
    };

    // The count of each square lands one place on, so the sums are where the squares begin.
    for number in 0 .. walls.count {
        let touched := index.squares_between(walls[number].start, walls[number].end);
        for row in touched.first_row ..= touched.last_row {
            for column in touched.first_column ..= touched.last_column {
                index.starts[u64.(row) * columns + column + 1] += 1;
            }
        }
    }
    for square in 0 .. squares {
        index.starts[square + 1] += index.starts[square];
    }

    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let filled := scratch.push_uninitialized(u64, squares)!;
    for square in 0 .. squares {
        filled[square] = index.starts[square];
    }
    index.members = memory.push_uninitialized(u32, index.starts[squares])!;
    for number in 0 .. walls.count {
        let touched := index.squares_between(walls[number].start, walls[number].end);
        for row in touched.first_row ..= touched.last_row {
            for column in touched.first_column ..= touched.last_column {
                let square := u64.(row) * columns + column;
                index.members[filled[square]] = convert.exact(u32, number);
                filled[square] += 1;
            }
        }
    }
    return index;
};

/// The squares that the box of two points touches, taken onto the squares there are.
const WallIndex.squares_between := fn(index: *WallIndex, from: f32x2, to: f32x2) -> Squares {
    let low := math.min(from, to);
    let high := math.max(from, to);
    return .{
        first_column = index.column_of(low.x),
        last_column = index.column_of(high.x),
        first_row = index.row_of(low.y),
        last_row = index.row_of(high.y),
    };
};

const WallIndex.column_of := fn(index: *WallIndex, x: f32) -> u32 {
    return math.min(convert.saturate(u32, math.floor((x - index.origin.x) / index.square_size)), index.columns - 1);
};

const WallIndex.row_of := fn(index: *WallIndex, y: f32) -> u32 {
    return math.min(convert.saturate(u32, math.floor((y - index.origin.y) / index.square_size)), index.rows - 1);
};

/// As `walls_nearest` over the walls of the index, into `nearest`, which it empties first. It looks through the
/// squares within `range` of `position`, a wall that touches several in the first of them.
pub const WallIndex.nearest_find := fn(index: *WallIndex, position: f32x2, range: f32, nearest: *mut Nearest) {
    nearest.clear();
    let mut candidates: Candidates = .{};
    let reach: f32x2 = .{ range, range };
    let asked := index.squares_between(position - reach, position + reach);
    for row in asked.first_row ..= asked.last_row {
        for column in asked.first_column ..= asked.last_column {
            let square := u64.(row) * index.columns + column;
            for slot in index.starts[square] .. index.starts[square + 1] {
                let number := index.members[slot];
                let wall := &index.walls[number];
                let touched := index.squares_between(wall.start, wall.end);
                if math.max(touched.first_column, asked.first_column) == column
                    and math.max(touched.first_row, asked.first_row) == row {
                        candidates.offer(nearest, wall, number, position, range * range);
                    }
            }
        }
    }
    candidates.report(nearest);
};

// Avoidance.

/// The velocities on the left of `direction` through `point`.
const HalfPlane := struct {
    point: f32x2;
    direction: f32x2;
};

const HalfPlanes := list.Fixed(HalfPlane, LINES_MAX);

/// There is room for one line of every neighbour and every wall.
const line_add := fn(lines: *mut HalfPlanes, line: HalfPlane) {
    let pushed := lines.push(line);
    assert pushed is .value(_);
};

/// How far outside the half plane `velocity` is, positive when it breaks it.
const HalfPlane.broken_by := fn(line: HalfPlane, velocity: f32x2) -> f32 {
    return determinant(line.direction, line.point - velocity);
};

pub const AvoidOptions := struct {
    /// How far ahead it keeps clear of the neighbours, and of the walls, in seconds.
    neighbours_seconds: f32 = 2.0;
    walls_seconds: f32 = 1.0;
    /// The length of the tick, within which two that touch already get clear.
    seconds: f32;
} requires neighbours_seconds > 0 and walls_seconds > 0 and seconds > 0;

/// The velocity to take and what shaped it.
pub const Avoidance := struct {
    velocity: f32x2;
    /// How many of the walls and of the neighbours limited it.
    walls_count: u32;
    neighbours_count: u32;
    /// No velocity satisfied everybody, so this one breaks the worst limit of a neighbour least. The walls hold as long
    /// as one velocity satisfies them all.
    is_crowded: b8;
};

pub const AvoidError := union {
    too_many_neighbours: u64;
    too_many_walls: u64;
};

const AGENTS: u64 = 0;
const CROWDED: u64 = 1;
const REFUSED: u64 = 2;
const WALLED: u64 = 3;
const WALLS_MOST: u64 = 4;
const NEIGHBOURS_MOST: u64 = 5;

/// What `context.live` shows of a frame's steering.
pub const Steering.KIND: live.Kind = .{
    name = "nav steering",
    numbers = .{
        .{ name = "agents" },
        .{ name = "agents crowded" },
        .{ name = "agents refused" },
        .{ name = "agents held by walls" },
        .{ name = "most walls on one agent" },
        .{ name = "most neighbours on one agent" },
    },
};

/// What `avoid` did for the agents of one frame. A frame begins with a new one.
///
/// ```nya
/// let mut steering: nav.Steering = .{};
/// for body in bodies {
///     let avoidance := nav.avoid(body, wanted, neighbours, walls, options);
///     steering.add(&avoidance);
/// }
/// steering.show(object);
/// ```
pub const Steering := struct {
    agents: u32 = 0;
    /// Those for whom no velocity satisfied everybody.
    crowded: u32 = 0;
    /// Those with more neighbours or walls than `avoid` takes, who got no velocity.
    refused: u32 = 0;
    /// Those whom at least one wall limited.
    walled: u32 = 0;
    walls_most: u32 = 0;
    neighbours_most: u32 = 0;
};

pub const Steering.add := fn(steering: *mut Steering, result: *Result(Avoidance, AvoidError)) {
    steering.agents += 1;
    switch *result {
        case .value(avoidance): {
            steering.crowded += if avoidance.is_crowded { 1 } else { 0 };
            steering.walled += if avoidance.walls_count > 0 { 1 } else { 0 };
            steering.walls_most = math.max(steering.walls_most, avoidance.walls_count);
            steering.neighbours_most = math.max(steering.neighbours_most, avoidance.neighbours_count);
        };
        case .error(_): { steering.refused += 1; };
    }
};

/// Writes the frame into an object that whoever steers the agents opened once:
/// `context.live.open(&nav.Steering.KIND, name)`. Call it on the thread that steers once every agent was added, and
/// close the object on that thread where the agents end.
pub const Steering.show := fn(steering: *Steering, object: live.Object) {
    context.live.set(object, AGENTS, steering.agents);
    context.live.set(object, CROWDED, steering.crowded);
    context.live.set(object, REFUSED, steering.refused);
    context.live.set(object, WALLED, steering.walled);
    context.live.set(object, WALLS_MOST, steering.walls_most);
    context.live.set(object, NEIGHBOURS_MOST, steering.neighbours_most);
};

/// The velocity nearest `wanted` within the body's top speed that keeps clear of every neighbour, each doing half of
/// it, and of every wall. `walls` stand nearest first, as `walls_nearest` gives them.
pub const avoid := fn(
    body: Body,
    wanted: f32x2,
    neighbours: Slice(*Body),
    walls: Slice(*Wall),
    options: AvoidOptions,
) -> Result(Avoidance, AvoidError) {
    if neighbours.count > NEIGHBOURS_MAX {
        log.count("nav.avoid.refused", 1);
        return .error(.too_many_neighbours(neighbours.count));
    }
    if walls.count > WALLS_MAX {
        log.count("nav.avoid.refused", 1);
        return .error(.too_many_walls(walls.count));
    }

    let mut lines: HalfPlanes = .{};
    let range := options.walls_seconds * body.speed_max + body.radius;
    for wall in walls {
        if wall.is_near(body.position, range * range) {
            if let .some(line) := wall_line(body, wall, 1.0 / options.walls_seconds, lines.view()) {
                line_add(&mut lines, line);
            }
        }
    }
    let walls_count := lines.count;
    for neighbour in neighbours {
        if let .some(line) := body_line(body, neighbour, 1.0 / options.neighbours_seconds, 1.0 / options.seconds) {
            line_add(&mut lines, line);
        }
    }

    let met := nearest_allowed(lines.view(), body.speed_max, wanted, false);
    let is_crowded := met.failed_at is .some(_);
    if live.IS_MEASURING {
        log.count("nav.avoid.agents", 1);
        log.count("nav.avoid.crowded", if is_crowded { 1 } else { 0 });
        log.gauge("nav.avoid.walls", walls_count);
        log.gauge("nav.avoid.neighbours", lines.count - walls_count);
    }
    return .value(
        .{
            velocity = if let .some(failed) := met.failed_at {
                least_broken(lines.view(), walls_count, failed, body.speed_max, met.velocity)
            } else {
                met.velocity
            },
            walls_count = convert.exact(u32, walls_count),
            neighbours_count = convert.exact(u32, lines.count - walls_count),
            is_crowded,
        },
    );
};

/// The half plane a neighbour leaves: the least change that takes the relative velocity out of the cone of those that
/// collide, half of it ours. Two alike in one place leave none.
const body_line := fn(body: Body, other: *Body, inverse_horizon: f32, inverse_step: f32) -> ?HalfPlane {
    let offset := other.position - body.position;
    let relative := body.velocity - other.velocity;
    let distance_squared := math.dot(offset, offset);
    let radius := body.radius + other.radius;
    let radius_squared := radius * radius;

    if distance_squared > radius_squared {
        let from_tip := relative - offset * inverse_horizon;
        let toward := math.dot(from_tip, offset);
        if toward < 0 and toward * toward > radius_squared * math.dot(from_tip, from_tip) {
            // Nearest the circle at the cone's tip, the collision a whole horizon from now.
            let length := math.length(from_tip);
            let unit := from_tip / length;
            return .some(line_halfway(body, turned_right(unit), unit * (radius * inverse_horizon - length)));
        }
        // Nearest one of the cone's legs, on the side the relative velocity leans to.
        let direction := if determinant(offset, from_tip) > 0 {
            leg_left(offset, distance_squared, radius)
        } else {
            -leg_right(offset, distance_squared, radius)
        };
        return .some(line_halfway(body, direction, direction * math.dot(relative, direction) - relative));
    }

    // Touching already, so clear within one step: the tip is this step's and not the horizon's.
    let from_tip := relative - offset * inverse_step;
    let length := math.length(from_tip);
    let distance := math.sqrt(distance_squared);
    if length <= LENGTH_MIN and distance <= LENGTH_MIN {
        return .none;
    }
    let unit := if length > LENGTH_MIN { from_tip / length } else { -offset / distance };
    return .some(line_halfway(body, turned_right(unit), unit * (radius * inverse_step - length)));
};

const line_halfway := fn(body: Body, direction: f32x2, change: f32x2) -> HalfPlane {
    return .{ point = body.velocity + change * 0.5, direction };
};

/// The directions past a point at `offset` that touch the disc of `radius` around it on its left and on its right.
const leg_left := fn(offset: f32x2, distance_squared: f32, radius: f32) -> f32x2 {
    let leg := math.sqrt(distance_squared - radius * radius);
    return (offset * leg + turned_left(offset) * radius) / distance_squared;
};

const leg_right := fn(offset: f32x2, distance_squared: f32, radius: f32) -> f32x2 {
    let leg := math.sqrt(distance_squared - radius * radius);
    return (offset * leg + turned_right(offset) * radius) / distance_squared;
};

/// The half plane a wall leaves that the `lines` before it do not cover already: around an end or off the edge when
/// touching, else off whichever of the two rounded ends, the edge between them and the legs past them is nearest. A leg
/// that runs into the next wall is that wall's to answer.
const wall_line := fn(body: Body, wall: *Wall, inverse_horizon: f32, lines: Slice(*HalfPlane)) -> ?HalfPlane {
    let radius := body.radius;
    let velocity := body.velocity;
    let start := wall.start - body.position;
    let end := wall.end - body.position;
    let margin := inverse_horizon * radius;
    for line in lines {
        let start_clear := determinant(start * inverse_horizon - line.point, line.direction) - margin;
        let end_clear := determinant(end * inverse_horizon - line.point, line.direction) - margin;
        if start_clear >= -COVERED and end_clear >= -COVERED {
            return .none;
        }
    }

    let radius_squared := radius * radius;
    let start_squared := math.dot(start, start);
    let end_squared := math.dot(end, end);
    let edge := wall.end - wall.start;
    let unit := math.normalize(edge);
    let along := math.dot(-start, edge) / math.dot(edge, edge);
    let off := -start - edge * along;
    let touches_line := math.dot(off, off) <= radius_squared;

    // Touching: straight off. An end the outline turns away from is the walls' beside it.
    if along < 0 and start_squared <= radius_squared {
        return if wall.is_start_convex { .some(line_off(turned_left(start))) } else { .none };
    }
    if along > 1 and end_squared <= radius_squared {
        let is_ours := wall.is_end_convex and determinant(end, wall.after) >= 0;
        return if is_ours { .some(line_off(turned_left(end))) } else { .none };
    }
    if along >= 0 and along <= 1 and touches_line {
        return .some(.{ point = ZERO, direction = -unit });
    }

    // Seen end on, one end stands for the whole wall and both legs leave from it.
    let mut left: End = .{ at = start, is_convex = wall.is_start_convex, beyond = -wall.before };
    let mut right: End = .{ at = end, is_convex = wall.is_end_convex, beyond = wall.after };
    let is_single := touches_line and (along < 0 or along > 1);
    if is_single and along < 0 {
        right = .{ at = start, is_convex = wall.is_start_convex, beyond = unit };
    } else if is_single {
        left = .{ at = end, is_convex = wall.is_end_convex, beyond = -unit };
    }
    if is_single and not left.is_convex {
        return .none;
    }

    // Past an end it cannot hit, the leg runs on along the edge.
    let mut left_leg := -unit;
    if left.is_convex {
        left_leg = leg_left(left.at, math.dot(left.at, left.at), radius);
    }
    let mut right_leg := unit;
    if right.is_convex {
        right_leg = leg_right(right.at, math.dot(right.at, right.at), radius);
    }
    let is_left_foreign := left.is_convex and determinant(left_leg, left.beyond) >= 0;
    if is_left_foreign {
        left_leg = left.beyond;
    }
    let is_right_foreign := right.is_convex and determinant(right_leg, right.beyond) <= 0;
    if is_right_foreign {
        right_leg = right.beyond;
    }

    let left_tip := left.at * inverse_horizon;
    let right_tip := right.at * inverse_horizon;
    let between := right_tip - left_tip;
    let share := if is_single { 0.5 } else { math.dot(velocity - left_tip, between) / math.dot(between, between) };
    let left_along := math.dot(velocity - left_tip, left_leg);
    let right_along := math.dot(velocity - right_tip, right_leg);
    if (share < 0 and left_along < 0) or (is_single and left_along < 0 and right_along < 0) {
        return .some(line_around(velocity, left_tip, margin));
    }
    if share > 1 and right_along < 0 {
        return .some(line_around(velocity, right_tip, margin));
    }

    let off_edge := velocity - (left_tip + between * share);
    let off_left := velocity - (left_tip + left_leg * left_along);
    let off_right := velocity - (right_tip + right_leg * right_along);
    let edge_squared := if is_single or share < 0 or share > 1 { f32.maximum } else { math.dot(off_edge, off_edge) };
    let left_squared := if left_along < 0 { f32.maximum } else { math.dot(off_left, off_left) };
    let right_squared := if right_along < 0 { f32.maximum } else { math.dot(off_right, off_right) };
    if edge_squared <= left_squared and edge_squared <= right_squared {
        return .some(line_along(left_tip, -unit, margin));
    }
    if left_squared <= right_squared {
        return if is_left_foreign { .none } else { .some(line_along(left_tip, left_leg, margin)) };
    }
    return if is_right_foreign { .none } else { .some(line_along(right_tip, -right_leg, margin)) };
};

/// One end of a wall seen from the body.
const End := struct {
    at: f32x2;
    is_convex: b8;
    /// Along the wall that goes on from there.
    beyond: f32x2;
};

const line_off := fn(direction: f32x2) -> HalfPlane {
    return .{ point = ZERO, direction = math.normalize(direction) };
};

const line_along := fn(tip: f32x2, direction: f32x2, margin: f32) -> HalfPlane {
    return .{ point = tip + turned_left(direction) * margin, direction };
};

const line_around := fn(velocity: f32x2, tip: f32x2, margin: f32) -> HalfPlane {
    let unit := heading(velocity - tip);
    return .{ point = tip + unit * margin, direction = turned_right(unit) };
};

const Met := struct {
    /// The best velocity within every line before the one that failed.
    velocity: f32x2;
    failed_at: ?u64 = .none;
};

/// The velocity in the disc of `radius` and in every half plane that is nearest `optimum`, or with `is_direction` the
/// furthest along it.
const nearest_allowed := fn(lines: Slice(*HalfPlane), radius: f32, optimum: f32x2, is_direction: b8) -> Met {
    let mut velocity := if is_direction { optimum * radius } else { shortened(optimum, radius) };
    for position in 0 .. lines.count {
        if lines[position].broken_by(velocity) > 0 {
            let .some(moved) := nearest_on(lines, position, radius, optimum, is_direction) else {
                return .{ velocity, failed_at = .some(position) };
            };
            velocity = moved;
        }
    }
    return .{ velocity };
};

/// The best point on line `position` within the disc and every line before it, `.none` when they leave none.
const nearest_on := fn(
    lines: Slice(*HalfPlane),
    position: u64,
    radius: f32,
    optimum: f32x2,
    is_direction: b8,
) -> ?f32x2 {
    let line := lines[position];
    let middle := math.dot(line.point, line.direction);
    let discriminant := middle * middle + radius * radius - math.dot(line.point, line.point);
    if discriminant < 0 {
        return .none;
    }
    let mut first := -middle - math.sqrt(discriminant);
    let mut last := -middle + math.sqrt(discriminant);
    for other in lines[0 .. position] {
        let denominator := determinant(line.direction, other.direction);
        let numerator := determinant(other.direction, line.point - other.point);
        if math.abs(denominator) <= PARALLEL {
            if numerator < 0 {
                return .none;
            }
            continue;
        }
        let crossing := numerator / denominator;
        if denominator >= 0 {
            last = math.min(last, crossing);
        } else {
            first = math.max(first, crossing);
        }
        if first > last {
            return .none;
        }
    }
    let along := if not is_direction {
        math.clamp(math.dot(line.direction, optimum - line.point), first ..= last)
    } else if math.dot(optimum, line.direction) > 0 {
        last
    } else {
        first
    };
    return .some(line.point + line.direction * along);
};

/// For a crowd too tight to leave any velocity: the one that breaks the worst line from `failed` on least, over the
/// lines halfway between it and each earlier one. The first `hard_count`, the walls', are kept as they are, all of them
/// for every line.
const least_broken := fn(lines: Slice(*HalfPlane), hard_count: u64, failed: u64, radius: f32, start: f32x2) -> f32x2 {
    let mut velocity := start;
    let mut worst: f32 = 0.0;
    for position in failed .. lines.count {
        let line := lines[position];
        if line.broken_by(velocity) <= worst {
            continue;
        }
        let mut halfway: HalfPlanes = .{};
        for wall in lines[0 .. hard_count] {
            line_add(&mut halfway, *wall);
        }
        for earlier in hard_count .. math.max(position, hard_count) {
            if let .some(between) := line_between(line, lines[earlier]) {
                line_add(&mut halfway, between);
            }
        }
        // They fail to meet when the walls leave no velocity, or by rounding. The last good velocity stays then.
        let met := nearest_allowed(halfway.view(), radius, turned_left(line.direction), true);
        if met.failed_at is .none {
            velocity = met.velocity;
        }
        worst = line.broken_by(velocity);
    }
    return velocity;
};

const line_between := fn(line: HalfPlane, earlier: HalfPlane) -> ?HalfPlane {
    let across := determinant(line.direction, earlier.direction);
    let is_parallel := math.abs(across) <= PARALLEL;
    if is_parallel and math.dot(line.direction, earlier.direction) > 0 {
        // Facing the same way the earlier one never binds.
        return .none;
    }
    let point := if is_parallel {
        (line.point + earlier.point) * 0.5
    } else {
        line.point + line.direction * (determinant(earlier.direction, line.point - earlier.point) / across)
    };
    return .some(.{ point, direction = heading(earlier.direction - line.direction) });
};
