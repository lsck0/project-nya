//! The walkable ground of a 3D world: a grid over the xz plane with a height a cell, and short straight paths across
//! it.
//!
//! The ground is read through a function that says what is under a point, so it comes from the physics world by a ray
//! straight down, from a height field or from a test alike.
//!
//! ```nya
//! let mut ground := nav.Ground.create(memory, .{ origin = .{ -8.0, -8.0 }, cell_size = 0.25, width = 64, depth = 64 })!;
//! ground.read(.{ clearance = 0.3 }, fn(point) surface_under(world, point));
//! let route := ground.path(memory, walker, goal)!;
//! ```
scope ground;

const .{ arena, convert, error, hash, io, list, live, math, meta, text } := scope "std";
const grids := scope "engine/nav/grid";
const .{ Cell, Content, Contents, Grid } := grids;

/// How many cells around a blocked end are looked at for an open one.
const NEAREST_REACH: s32 = 3;

/// A half cell each way, from a cell's corner to its middle.
const CELL_HALF: f32x2 = .{ 0.5, 0.5 };

/// How many turns past a hidden cell the string still tries before it bends.
const TURNS_AHEAD: u64 = 4;

const LENGTH_MIN: f32 = 1e-6;

/// By which share a straight line may cost more than the stretch of path it replaces, for rounding.
const COST_SLACK: f32 = 1e-3;

const PATHS: u64 = 0;
const REFUSED: u64 = 1;
const ISLANDS: u64 = 2;
const WALKABLE: u64 = 3;
const GROUND: live.Kind = .{
    name = "nav ground",
    numbers = .{ .{ name = "paths" }, .{ name = "refused" }, .{ name = "islands" }, .{ name = "walkable cells" } },
    links = .{ "grid" },
};

/// What is under a point of the xz plane.
pub const Surface := struct {
    height: f32;
    normal: f32x3 = .{ 0.0, 1.0, 0.0 };
    /// Whether a walker cannot cross it although it is what lies there first, as a rock on a meadow.
    is_blocking: b8 = false;
};

/// What `Ground.read` found of a cell.
pub const Floor := struct {
    /// It means nothing where nothing was under the cell.
    height: f32 = 0.0;
    /// Whether a walker could stand there, whatever `Ground.cost_set` did since.
    is_walkable: b8 = true;
};

pub const Ground := struct {
    grid: Grid;
    /// The corner with the smallest x and z, in world units.
    origin: f32x2;
    cell_size: f32;
    /// Row by row along x.
    floors: Slice(*mut Floor);
    /// A hash of them.
    floors_revision: u64 = 0;
    contents: Contents(Floor);
    /// The island each cell is on, counted from 1, 0 where blocked, so no search is spent on a way between two.
    islands: Slice(*mut u32);
    islands_count: u32 = 0;
    /// Whether the grid changed since the islands were labelled: the next route labels them again.
    islands_stale: b8 = false;
    /// How many walkers may plan their routes again in one tick after the grid changed, `.none` for all of them.
    plans_per_tick: ?u32 = .none;
    plans_done: u32 = 0;
    queue: Slice(*mut Cell);
    search: grids.Search;
    object: live.Object = .{};
};

pub const GroundOptions := struct {
    origin: f32x2;
    cell_size: f32;
    width: u32;
    depth: u32;
    name: String = "";
    /// A change of the ground, a door that shut, makes every walker plan its route again. With a number here only that
    /// many do in one tick, after `Ground.plans_reset` at its start, and the others keep their way until the next, so
    /// no frame holds all the searches.
    plans_per_tick: ?u32 = .none;
} requires cell_size > 0;

/// All of it flat at height 0 and walkable, until `read`.
pub const Ground.create := fn(
    memory: *mut arena.Arena,
    options: GroundOptions,
    site: meta.Location = meta.caller(),
) -> Result(*mut Ground, arena.OutOfMemory) {
    let cells := u64.(options.width) * options.depth;
    let ground := memory.push_uninitialized(Ground, 1)!.start;
    // In place first, since the search keeps a pointer to the grid.
    ground.grid = Grid.create(memory, .{ width = options.width, height = options.depth, name = options.name }, site)!;
    *ground = .{
        grid = ground.grid,
        origin = options.origin,
        cell_size = options.cell_size,
        floors = memory.push_slice(Floor, cells)!,
        contents = Contents(Floor).create(memory),
        islands = memory.push_slice(u32, cells)!,
        queue = memory.push_uninitialized(Cell, cells)!,
        plans_per_tick = options.plans_per_tick,
        search = grids.Search.create(memory, &ground.grid, site)!,
        object = context.live.open(&GROUND, options.name, site),
    };
    context.live.link_set(ground.object, 0, ground.grid.object);
    ground.floors_revision = floors_hash(ground.floors);
    ground.islands_label();
    return ground;
};

#resource.Release
pub const Ground.destroy := fn(ground: *mut Ground) {
    ground.search.destroy();
    ground.grid.destroy();
    context.live.close(ground.object);
    ground.object = .{};
};

/// Starts a tick's count of the plans `GroundOptions.plans_per_tick` bounds.
pub const Ground.plans_reset := fn(ground: *mut Ground) {
    ground.plans_done = 0;
};

/// Whether a walker may plan its route again now, which it then has used up one of the tick's plans for.
pub const Ground.plan_take := fn(ground: *mut Ground) -> b8 {
    let .some(plans_max) := ground.plans_per_tick else {
        return true;
    };
    if ground.plans_done >= plans_max {
        return false;
    }
    ground.plans_done += 1;
    return true;
};

pub const ReadOptions := struct {
    /// The steepest ground still walkable, in radians from level.
    slope_max: f32 = 0.7853982;
    /// The highest step between two neighbouring cells; `.none` is what `slope_max` climbs in a cell.
    step_max: ?f32 = .none;
    /// How far a walker's middle keeps from anything blocked, its radius.
    clearance: f32 = 0.0;
} requires clearance >= 0;

/// How many cells each rule blocked, so a ground with holes in it says why.
pub const ReadReport := struct {
    walkable: u32 = 0;
    /// Nothing lay under them.
    empty: u32 = 0;
    blocking: u32 = 0;
    steep: u32 = 0;
    /// The top or the foot of a step too high.
    step: u32 = 0;
    clearance: u32 = 0;
};

/// Reads every cell through `surface`, asked at the cell's middle on the xz plane. What moves afterwards is not seen,
/// so read again, or `cost_set` the part that changed.
pub const Ground.read := fn(
    ground: *mut Ground,
    options: ReadOptions,
    $surface: fn(point: f32x2) -> ?Surface,
) -> ReadReport {
    @trace("nav.ground.read") {
        let grid := &mut ground.grid;
        let mut report: ReadReport = .{};
        let level_min := math.cos(options.slope_max);
        let step_max := options.step_max.or(ground.cell_size * math.tan(options.slope_max));
        for index in 0 .. ground.floors.count {
            let cell := ground.cell_of(index);
            let found := surface(ground.origin + cell.middle() * ground.cell_size);
            let mut cost := grids.BLOCKED;
            if let .some(under) := found {
                ground.floors[index].height = under.height;
                if under.is_blocking {
                    report.blocking += 1;
                } else if under.normal.y < level_min {
                    report.steep += 1;
                } else {
                    cost = grids.COST_DEFAULT;
                }
            } else {
                report.empty += 1;
            }
            grid.cost_put(cell, cost);
        }

        // Each of the two rules below judges the cells as the one before left them, or a cell it blocks would block
        // its neighbours in turn, so what it blocks waits on the queue.
        let mut waiting: u64 = 0;
        for index in 0 .. ground.floors.count {
            let cell := ground.cell_of(index);
            if grid.is_open(cell) and ground.is_at_step(cell, step_max) {
                ground.queue[waiting] = cell;
                waiting += 1;
            }
        }
        for cell in ground.queue[0 .. waiting] {
            grid.cost_put(*cell, grids.BLOCKED);
        }
        report.step = convert.exact(u32, waiting);

        if options.clearance > 0 {
            waiting = 0;
            let share := options.clearance / ground.cell_size;
            let reach := convert.saturate(s32, math.ceil(share + 0.5));
            ground.clearance_mark(share, reach);
            for index in 0 .. ground.floors.count {
                let cell := ground.cell_of(index);
                if grid.is_open(cell) and ground.islands[index] != 0 {
                    ground.queue[waiting] = cell;
                    waiting += 1;
                }
            }
            for cell in ground.queue[0 .. waiting] {
                grid.cost_put(*cell, grids.BLOCKED);
            }
            report.clearance = convert.exact(u32, waiting);
        }

        // The costs were only written, so every counter, bit and the revision follows from them in one pass.
        grid.costs_count();
        for index in 0 .. ground.floors.count {
            ground.floors[index].is_walkable = grid.is_open(ground.cell_of(index));
        }
        ground.floors_revision = floors_hash(ground.floors);
        report.walkable = grid.open_count;
        ground.islands_label();
        return report;
    }
};

const floors_hash := fn(floors: Slice(*Floor)) -> u64 {
    let mut hasher := hash.Hasher.create(0);
    for floor in floors {
        hasher.write_word(u64.(convert.bits(floor.height)) * 2 + (if floor.is_walkable { 1 } else { 0 }));
    }
    return hasher.finish();
};

const SIDES: Cell[4] = .{ .{ x = 1, y = 0 }, .{ x = -1, y = 0 }, .{ x = 0, y = 1 }, .{ x = 0, y = -1 } };

const beside := fn(cell: Cell, x: s32, y: s32) -> Cell {
    return .{ x = cell.x + x, y = cell.y + y };
};

/// Whether an open neighbour stands higher or lower than a walker steps. Both the top of a cliff and its foot do, so no
/// path goes off it or up it.
const Ground.is_at_step := fn(ground: *Ground, cell: Cell, step_max: f32) -> b8 {
    let here := ground.height(cell);
    for side in SIDES {
        let next := beside(cell, side.x, side.y);
        if ground.grid.is_open(next) and math.abs(ground.height(next) - here) > step_max {
            return true;
        }
    }
    return false;
};

/// Marks in `islands`, which holds nothing meant to last until the next `islands_label`, each cell that has a blocked
/// cell of the grid within `share` cells of its middle: the square of the blocked cell, on the grid, lies that near. A
/// row of the window holds the blocked cells of a stretch of columns, so each cell is judged by one count a row of the
/// window, kept as the window slides along.
const Ground.clearance_mark := fn(ground: *mut Ground, share: f32, reach: s32) {
    for index in ground.islands {
        *index = 0;
    }
    let grid := &ground.grid;
    let width := convert.exact(s32, grid.width);
    let height := convert.exact(s32, grid.height);
    for rows_away in -reach ..= reach {
        let across := clearance_across(share, rows_away, reach);
        if across < 0 {
            continue;
        }
        for y in math.max(0, -rows_away) .. math.min(height, height - rows_away) {
            let row := y + rows_away;
            let mut blocked: u32 = 0;
            for x in 0 ..= math.min(across, width - 1) {
                blocked += count_blocked(grid, .{ x, y = row });
            }
            for x in 0 .. width {
                if blocked > 0 {
                    ground.islands[ground.index_of(.{ x, y })] = 1;
                }
                blocked += count_blocked(grid, .{ x = x + across + 1, y = row });
                blocked -= count_blocked(grid, .{ x = x - across, y = row });
            }
        }
    }
};

/// How many cells to each side of a cell's middle a blocked cell `rows_away` rows off may stand and be within `share`,
/// `-1` where none is.
const clearance_across := fn(share: f32, rows_away: s32, reach: s32) -> s32 {
    let gap_y := math.max(convert.exact(f32, math.abs(rows_away)) - 0.5, 0.0);
    let mut across: s32 = -1;
    for columns_away in 0 ..= reach {
        let gap_x := math.max(convert.exact(f32, columns_away) - 0.5, 0.0);
        if not (gap_x * gap_x + gap_y * gap_y < share * share) {
            break;
        }
        across = columns_away;
    }
    return across;
};

/// 1 for a blocked cell on the grid, 0 for any other and for one off it.
const count_blocked := fn(grid: *Grid, cell: Cell) -> u32 {
    return if grid.contains(cell) and not grid.is_open(cell) { 1 } else { 0 };
};

const Ground.index_of := fn(ground: *Ground, cell: Cell) -> u64
requires ground.grid.contains(cell)
{
    return convert.exact(u64, cell.y) * ground.grid.width + convert.exact(u64, cell.x);
};

const Ground.cell_of := fn(ground: *Ground, index: u64) -> Cell {
    return .{ x = convert.exact(s32, index % ground.grid.width), y = convert.exact(s32, index / ground.grid.width) };
};

pub const Ground.height := fn(ground: *Ground, cell: Cell) -> f32 {
    return ground.floors[ground.index_of(cell)].height;
};

/// The cell under a world point, off the grid too.
pub const Ground.cell_under := fn(ground: *Ground, point: f32x3) -> Cell {
    return grids.cell_at(ground.cells_from_origin(point));
};

/// Whether a walker may stand at `point`, by the cell under it.
pub const Ground.is_walkable := fn(ground: *Ground, point: f32x3) -> b8 {
    return ground.grid.is_open(ground.cell_under(point));
};

/// The middle of a cell on its ground.
pub const Ground.middle := fn(ground: *Ground, cell: Cell) -> f32x3 {
    let at := ground.origin + cell.middle() * ground.cell_size;
    return .{ at.x, ground.height(cell), at.y };
};

const Ground.cells_from_origin := fn(ground: *Ground, point: f32x3) -> f32x2 {
    let across: f32x2 = .{ point.x, point.z };
    return (across - ground.origin) / ground.cell_size;
};

/// Sets every cell whose middle lies from `low` to `high` on the xz plane: `BLOCKED` for a door that closed, a cost
/// above the default for mud. What `read` found no walker can stand on stays blocked, so a door that opens takes no
/// rock beside it along. `grid.revision` changes, so walkers plan again, and the islands are labelled again by the next
/// route, which a run of changes in one frame shares.
pub const Ground.cost_set := fn(ground: *mut Ground, low: f32x2, high: f32x2, cost: u8)
requires low.x <= high.x and low.y <= high.y
{
    let grid := &mut ground.grid;
    // The box in cells, a cell wider each way than the middles in it, so the test of each cell below stays the rule.
    let first := grids.cell_at((low - ground.origin) / ground.cell_size - CELL_HALF);
    let last := grids.cell_at((high - ground.origin) / ground.cell_size - CELL_HALF);
    let x_first := math.max(math.add_saturate(first.x, -1), 0);
    let y_first := math.max(math.add_saturate(first.y, -1), 0);
    let x_last := math.min(math.add_saturate(last.x, 1), convert.exact(s32, grid.width) - 1);
    let y_last := math.min(math.add_saturate(last.y, 1), convert.exact(s32, grid.height) - 1);
    if x_first > x_last or y_first > y_last {
        return;
    }
    let mut is_changed := false;
    for y in y_first ..= y_last {
        for x in x_first ..= x_last {
            let cell: Cell = .{ x, y };
            if cost != grids.BLOCKED and not ground.floors[ground.index_of(cell)].is_walkable {
                continue;
            }
            let middle := ground.origin + cell.middle() * ground.cell_size;
            if middle.x >= low.x and middle.x <= high.x and middle.y >= low.y and middle.y <= high.y {
                is_changed = grid.cost_edit(cell, cost) or is_changed;
            }
        }
    }
    if is_changed {
        grid.numbers_show();
        context.live.set(ground.object, WALKABLE, grid.open_count);
        ground.islands_stale = true;
    }
};

/// Labels the islands again where the grid changed since the last time.
const Ground.islands_refresh := fn(ground: *mut Ground) {
    if ground.islands_stale {
        ground.islands_label();
    }
};

/// Floods each island over the four sides, which is enough: a diagonal step needs one of its two sides open, so it
/// joins nothing they do not.
const Ground.islands_label := fn(ground: *mut Ground) {
    @trace("nav.ground.islands") {
        ground.islands_stale = false;
        for island in ground.islands {
            *island = 0;
        }
        ground.islands_count = 0;
        for seed in 0 .. ground.islands.count {
            let cell := ground.cell_of(seed);
            if ground.islands[seed] != 0 or not ground.grid.is_open(cell) {
                continue;
            }
            ground.islands_count += 1;
            ground.islands[seed] = ground.islands_count;
            ground.queue[0] = cell;
            let mut taken: u64 = 0;
            let mut queued: u64 = 1;
            while taken < queued limit none {
                let at := ground.queue[taken];
                taken += 1;
                for side in SIDES {
                    let next := beside(at, side.x, side.y);
                    if ground.grid.is_open(next) and ground.islands[ground.index_of(next)] == 0 {
                        ground.islands[ground.index_of(next)] = ground.islands_count;
                        ground.queue[queued] = next;
                        queued += 1;
                    }
                }
            }
        }
        context.live.set(ground.object, ISLANDS, ground.islands_count);
        context.live.set(ground.object, WALKABLE, ground.grid.open_count);
    }
};

// GOING BACK

/// The ground of one moment.
pub const GroundCopy := struct {
    grid: grids.GridCopy = .{};
    floors: ?*mut Content(Floor) = .none;
};

pub const Ground.Copy := GroundCopy;

pub const Ground.copy_create := fn(_: *Ground, _: *mut arena.Arena) -> Result(GroundCopy, error.Error) {
    return .value(.{});
};

pub const Ground.copy_destroy := fn(copy: *mut GroundCopy) {
    Grid.copy_destroy(&mut copy.grid);
    if let .some(content) := copy.floors {
        content.release();
    }
    copy.floors = .none;
};

pub const Ground.copy_take := fn(ground: *mut Ground, copy: *mut GroundCopy) -> Result(void, error.Error) {
    Ground.copy_destroy(copy);
    copy.floors = .some(ground.contents.hold(ground.floors_revision, ground.floors)!);
    if let .error(refused) := ground.grid.copy_take(&mut copy.grid) {
        Ground.copy_destroy(copy);
        return .error(refused);
    }
};

pub const Ground.copy_ready := fn(ground: *mut Ground, copy: *GroundCopy) -> Result(void, error.Error) {
    ground.grid.copy_ready(&copy.grid)!;
};

pub const Ground.copy_restore := fn(ground: *mut Ground, copy: *GroundCopy) {
    if let .some(content) := copy.floors and content.revision != ground.floors_revision {
        grids.elements_copy(ground.floors, content.values);
        ground.floors_revision = content.revision;
    }
    let before := ground.grid.revision;
    ground.grid.copy_restore(&copy.grid);
    if ground.grid.revision != before {
        ground.islands_stale = true;
    }
};

pub const Ground.digest := fn(ground: *Ground) -> u64 {
    let mut hasher := hash.Hasher.create(ground.grid.digest());
    hasher.write_word(ground.floors_revision);
    return hasher.finish();
};

// Paths.

pub const Route := struct {
    /// Where the walker stands, then each turn on the ground, then the goal on its cell's ground.
    corners: Slice(*f32x3);
    /// Whether it ends at the cell of the start's island nearest the goal, the goal being on no island the start
    /// reaches.
    is_partial: b8;
};

pub const RouteRefusal := union {
    /// No walkable cell is at the start, or at the goal, or near it.
    start_off_ground: f32x3;
    goal_off_ground: f32x3;
    islands_apart: struct { start: u32; goal: u32; };
    refused: grids.Refusal;
    out_of_memory;
};

pub const RouteRefusal.format := fn(
    refusal: *RouteRefusal,
    out: *mut io.Writer,
    _: text.Options,
) -> Result(void, error.Error) {
    switch *refusal {
        case .start_off_ground(point): { out.write(f"no ground is near the start {point}")!; };
        case .goal_off_ground(point): { out.write(f"no ground is near the goal {point}")!; };
        case .islands_apart(islands): {
            out.write(f"the start is on island {islands.start} and the goal on island {islands.goal}")!;
        };
        case .refused(why): { out.write(f"{why}")!; };
        case .out_of_memory: { out.write("there is no memory for the route")!; };
    }
};

/// A short way across the ground, straight wherever a walker can see along the cells, so it turns only where it must.
/// An end just inside a blocked cell counts as the nearest open one.
pub const Ground.path := fn(
    ground: *mut Ground,
    memory: *mut arena.Arena,
    from: f32x3,
    to: f32x3,
) -> Result(Route, RouteRefusal) {
    return ground.route(memory, from, to, false);
};

/// As `path`, and when the goal is behind a closed door or a wall around it, as near to it as the ground goes. Then
/// only a start without ground and a lack of memory are refused.
pub const Ground.path_toward := fn(
    ground: *mut Ground,
    memory: *mut arena.Arena,
    from: f32x3,
    to: f32x3,
) -> Result(Route, RouteRefusal) {
    return ground.route(memory, from, to, true);
};

const Ground.route := fn(
    ground: *mut Ground,
    memory: *mut arena.Arena,
    from: f32x3,
    to: f32x3,
    partial: b8,
) -> Result(Route, RouteRefusal) {
    @trace("nav.ground.path") {
        let result := ground.route_find(memory, from, to, partial);
        context.live.add(ground.object, if result is .value(_) { PATHS } else { REFUSED });
        return result;
    }
};

const Ground.route_find := fn(
    ground: *mut Ground,
    memory: *mut arena.Arena,
    from: f32x3,
    to: f32x3,
    partial: b8,
) -> Result(Route, RouteRefusal) {
    let start := ground.open_near(from).or_error(.start_off_ground(from))!;
    ground.islands_refresh();
    let island := ground.islands[ground.index_of(start)];
    let near := ground.open_near(to);
    let is_joined := if let .some(cell) := near { ground.islands[ground.index_of(cell)] == island } else { false };
    if not is_joined and not partial {
        let cell := near.or_error(.goal_off_ground(to))!;
        return .error(.islands_apart(.{ start = island, goal = ground.islands[ground.index_of(cell)] }));
    }
    let goal := if is_joined { near.or(start) } else { ground.island_nearest(island, to) };
    let end := if is_joined { to } else { ground.middle(goal) };

    let scratch := arena.scratch(memory);
    let mark := scratch.scope_begin();
    defer scratch.scope_end(mark);
    let found := ground.search.path(scratch, start, goal);
    let cells := switch found {
        case .value(path): { path.cells };
        case .error(refusal): {
            return .error(.refused(refusal));
        };
    };
    return .value(.{ corners = ground.string_pull(memory, cells, from, end)!, is_partial = not is_joined });
};

/// The open cell under `point`, else the one within reach with its middle nearest, so a walker in a wall leaves it on
/// its near side. Of equally near ones the first in row order.
const Ground.open_near := fn(ground: *Ground, point: f32x3) -> ?Cell {
    let at := ground.cells_from_origin(point);
    let cell := grids.cell_at(at);
    if ground.grid.is_open(cell) {
        return .some(cell);
    }
    let mut nearest: ?Cell = .none;
    let mut distance_least := f32.maximum;
    for y in -NEAREST_REACH ..= NEAREST_REACH {
        for x in -NEAREST_REACH ..= NEAREST_REACH {
            let candidate: Cell = .{ x = math.add_saturate(cell.x, x), y = math.add_saturate(cell.y, y) };
            let offset := candidate.middle() - at;
            let distance := math.dot(offset, offset);
            if ground.grid.is_open(candidate) and distance < distance_least {
                nearest = .some(candidate);
                distance_least = distance;
            }
        }
    }
    return nearest;
};

/// The cell of an island with its middle nearest `point`, the first in row order of equally near ones. It looks through
/// the cells in rings around the point's cell, taken onto the grid, and stops at a ring that lies farther off than the
/// nearest found: a cell `ring` rings out has its middle at least `ring - 0.5` cells from the point, so `ring - 1`
/// leaves room for rounding. A goal so far away that no distance is finite any more still gets the island's first cell.
const Ground.island_nearest := fn(ground: *Ground, island: u32, point: f32x3) -> Cell {
    let at := ground.cells_from_origin(point);
    let width := convert.exact(s32, ground.grid.width);
    let height := convert.exact(s32, ground.grid.height);
    let under := grids.cell_at(at);
    let centre: Cell = .{
        x = math.min(math.max(under.x, 0), width - 1),
        y = math.min(math.max(under.y, 0), height - 1),
    };
    let mut nearest: Nearest = .{ island, at };
    for ring in 0 .. math.max(width, height) {
        let gap := convert.exact(f32, ring) - 1.0;
        if nearest.index is .some(_) and gap > 0 and gap * gap > nearest.distance {
            break;
        }
        for y in math.max(centre.y - ring, 0) ..= math.min(centre.y + ring, height - 1) {
            if y == centre.y - ring or y == centre.y + ring {
                for x in math.max(centre.x - ring, 0) ..= math.min(centre.x + ring, width - 1) {
                    ground.nearest_try(&mut nearest, .{ x, y });
                }
            } else {
                ground.nearest_try(&mut nearest, .{ x = centre.x - ring, y });
                ground.nearest_try(&mut nearest, .{ x = centre.x + ring, y });
            }
        }
    }
    // The walker stands on it, so it has a cell.
    return ground.cell_of(nearest.index.or(0));
};

/// The cell of an island nearest a point so far.
const Nearest := struct {
    island: u32;
    at: f32x2;
    index: ?u64 = .none;
    distance: f32 = f32.maximum;
};

/// Takes `cell` as the nearest where it is on the island and nearer than the nearest, or as near and earlier in row order.
const Ground.nearest_try := fn(ground: *Ground, nearest: *mut Nearest, cell: Cell) {
    if not ground.grid.contains(cell) {
        return;
    }
    let index := ground.index_of(cell);
    if ground.islands[index] != nearest.island {
        return;
    }
    let offset := cell.middle() - nearest.at;
    let distance := math.dot(offset, offset);
    let held := nearest.index.or(index);
    let is_nearer := nearest.index is .none or distance < nearest.distance
        or (not (distance > nearest.distance) and index < held);
    if is_nearer {
        nearest.index = .some(index);
        nearest.distance = distance;
    }
};

/// The cells of a path with the exact goal in place of the last one's middle where it lies in that cell.
const Laid := struct {
    cells: Slice(*Cell);
    goal: f32x2;
};

const Laid.point := fn(string: *Laid, position: u64) -> f32x2 {
    return if position + 1 == string.cells.count { string.goal } else { string.cells[position].middle() };
};

/// The corners of a string laid along the cells and pulled tight: from each corner on to the farthest cell in sight,
/// but over no ground dearer than the path's own. From inside a wall it goes to the path's first cell before anything
/// else.
const Ground.string_pull := fn(
    ground: *Ground,
    memory: *mut arena.Arena,
    cells: Slice(*Cell),
    from: f32x3,
    to: f32x3,
) -> Result(Slice(*f32x3), arena.OutOfMemory) {
    let last := cells.count - 1;
    let is_start_exact := ground.cell_under(from) == cells[0];
    let is_goal_exact := ground.cell_under(to) == cells[last];
    let string: Laid = .{
        cells,
        goal = if is_goal_exact { ground.cells_from_origin(to) } else { cells[last].middle() },
    };

    let mut corners := list.DynamicArray(f32x3).create(memory);
    _ = corners.push(from)!;
    if not is_start_exact {
        _ = corners.push(ground.middle(cells[0]))!;
    }
    let mut corner: u64 = 0;
    let mut at := if is_start_exact { ground.cells_from_origin(from) } else { cells[0].middle() };
    let mut is_at_middle := not is_start_exact;
    let mut is_goal_a_turn := false;
    while corner < last limit none {
        let farthest := ground.farthest_in_sight(&string, corner, at);
        if farthest > corner {
            _ = corners.push(ground.middle(cells[farthest]))!;
            corner = farthest;
            is_at_middle = farthest < last or not is_goal_exact;
            at = if is_at_middle { cells[farthest].middle() } else { string.goal };
        } else if not is_at_middle {
            // Off its cell's middle it does not see the next cell, so it goes by the middle first.
            _ = corners.push(ground.middle(cells[corner]))!;
            at = cells[corner].middle();
            is_at_middle = true;
        } else {
            // From a middle every next middle is in sight, so only the goal's own point hides. It goes by the middle of
            // the goal's cell.
            _ = corners.push(ground.middle(cells[corner + 1]))!;
            is_goal_a_turn = true;
            break;
        }
    }

    let mut end := ground.middle(cells[last]);
    if is_goal_exact {
        end = .{ to.x, end.y, to.z };
    }
    if corners.items.count == 1 or is_goal_a_turn {
        _ = corners.push(end)!;
    } else {
        corners.items[corners.items.count - 1] = end;
    }
    return corners.items;
};

const Ground.farthest_in_sight := fn(ground: *Ground, string: *Laid, corner: u64, at: f32x2) -> u64 {
    let last := string.cells.count - 1;
    let mut farthest := corner;
    let mut here := at;
    // What the path costs from `at` to `here`.
    let mut walked: f32 = 0.0;
    while farthest < last limit none {
        let next := farthest + 1;
        let to_next := walked + ground.leg_cost(string, here, next);
        if ground.sees(at, string.point(next), to_next) {
            farthest = next;
            here = string.point(next);
            walked = to_next;
            continue;
        }
        // Hidden here is not hidden further on: where a path bends around the end of a wall, the wall hides a cell or
        // two of it.
        let .some(beyond) := ground.turn_ahead(string, next, at, to_next) else {
            break;
        };
        farthest = beyond.position;
        here = string.point(beyond.position);
        walked = beyond.walked;
    }
    return farthest;
};

/// What the path costs from `here`, in the cell before `position`, to the point at `position`: straight there, or by
/// the middles of the two cells where that is cheaper, since a line off the middles may cross a corner of a third cell.
const Ground.leg_cost := fn(ground: *Ground, string: *Laid, here: f32x2, position: u64) -> f32 {
    let point := string.point(position);
    let before := string.cells[position - 1].middle();
    let after := string.cells[position].middle();
    let mut by_middles: f32 = 0.0;
    for leg in .{ (here, before), (before, after), (after, point) } {
        // They stay in the cells of the path, so nothing blocks them.
        by_middles += ground.line_cost(leg.0, leg.1).or(0.0);
    }
    return math.min(ground.line_cost(here, point).or(by_middles), by_middles);
};

const Turn := struct {
    position: u64;
    walked: f32;
};

/// The farthest in sight of the next few turns after `hidden`, the goal counting as one. The path costs `to_hidden`
/// from `at` to `hidden`.
const Ground.turn_ahead := fn(ground: *Ground, string: *Laid, hidden: u64, at: f32x2, to_hidden: f32) -> ?Turn {
    let last := string.cells.count - 1;
    let mut found: ?Turn = .none;
    let mut walked := to_hidden;
    let mut turns: u64 = 0;
    for position in hidden + 1 ..= last {
        if turns == TURNS_AHEAD {
            break;
        }
        walked += ground.leg_cost(string, string.point(position - 1), position);
        if position == last or string.turns_at(position) {
            turns += 1;
            if ground.sees(at, string.point(position), walked) {
                found = .some(.{ position, walked });
            }
        }
    }
    return found;
};

const Laid.turns_at := fn(string: *Laid, position: u64) -> b8 {
    let before := string.cells[position - 1];
    let here := string.cells[position];
    let after := string.cells[position + 1];
    return here.x - before.x != after.x - here.x or here.y - before.y != after.y - here.y;
};

/// Whether the line between two points crosses open cells alone and costs no more than `cost_max`.
const Ground.sees := fn(ground: *Ground, from: f32x2, to: f32x2, cost_max: f32) -> b8 {
    let .some(cost) := ground.line_cost(from, to) else {
        return false;
    };
    return cost <= cost_max * (1.0 + COST_SLACK) + LENGTH_MIN;
};

/// The length of the line between two points in each cell times that cell's cost, `.none` when it crosses a blocked
/// one. It goes one border at a time after Amanatides and Woo. At a corner one of the two cells beside it must be open,
/// as for a diagonal step.
const Ground.line_cost := fn(ground: *Ground, from: f32x2, to: f32x2) -> ?f32 {
    let grid := &ground.grid;
    let end := grids.cell_at(to);
    let mut at := grids.cell_at(from);
    let mut x := axis_walk(from.x, to.x, at.x);
    let mut y := axis_walk(from.y, to.y, at.y);
    // In shares of the line's length.
    let mut cost: f32 = 0.0;
    let mut passed: f32 = 0.0;
    for _ in 0 .. math.abs(end.x - at.x) + math.abs(end.y - at.y) {
        if at == end {
            break;
        }
        let border := math.min(math.min(x.next, y.next), 1.0);
        cost += (border - passed) * convert.exact(f32, grid.cost(at));
        passed = border;
        if math.abs(x.next - y.next) <= LENGTH_MIN {
            if not grid.is_open(beside(at, x.step, 0)) and not grid.is_open(beside(at, 0, y.step)) {
                return .none;
            }
            at = beside(at, x.step, y.step);
            x.next += x.between;
            y.next += y.between;
        } else if x.next < y.next {
            at = beside(at, x.step, 0);
            x.next += x.between;
        } else {
            at = beside(at, 0, y.step);
            y.next += y.between;
        }
        if not grid.is_open(at) {
            return .none;
        }
    }
    cost += (1.0 - passed) * convert.exact(f32, grid.cost(at));
    return if at == end { .some(cost * math.distance(from, to)) } else { .none };
};

/// Where a line crosses the cell borders of one axis, in shares of its length.
const AxisWalk := struct {
    step: s32;
    next: f32;
    between: f32;
};

const axis_walk := fn(from: f32, to: f32, cell: s32) -> AxisWalk {
    let span := to - from;
    if span == 0 {
        return .{ step = 0, next = f32.maximum, between = 0.0 };
    }
    let between := 1.0 / math.abs(span);
    let border := convert.round_nearest(f32, if span > 0 { cell + 1 } else { cell });
    return .{ step = if span > 0 { 1 } else { -1 }, next = math.abs(border - from) * between, between };
};
