//! A grid of cells with a cost each, and what answers a way across it: `Search` one path at a time, `Flow` the way to
//! one goal from every cell at once.
//!
//! A grid is only read by searches, so any number of them, each with its own `Search`, run on any thread while nobody
//! writes it. Which of several equally cheap ways comes out depends on the grid and the question alone.
scope grid;

const .{ arena, bits, convert, error, hash, io, list, live, math, meta, text } := scope "std";

pub const BLOCKED: u8 = 0;
pub const COST_DEFAULT: u8 = 1;

/// What a step costs, times the cost of the cell it enters. 14 to 10 is the square root of 2 to within 1%.
pub const STEP_STRAIGHT: u32 = 10;
pub const STEP_DIAGONAL: u32 = 14;

/// A cell by column and row. One off the grid is a cell too, and blocked.
pub const Cell := struct {
    x: s32;
    y: s32;
};

pub const Cell.format := fn(cell: *Cell, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    out.write(f"({cell.x}, {cell.y})")!;
};

/// The middle of the cell, in cells from the grid's corner.
pub const Cell.middle := fn(cell: Cell) -> f32x2 {
    return .{ convert.round_nearest(f32, cell.x) + 0.5, convert.round_nearest(f32, cell.y) + 0.5 };
};

/// The cell that `point`, in cells from the grid's corner, lies in.
pub const cell_at := fn(point: f32x2) -> Cell {
    return .{ x = convert.saturate(s32, math.floor(point.x)), y = convert.saturate(s32, math.floor(point.y)) };
};

const CELLS: u64 = 0;
const OPEN: u64 = 1;
const WEIGHTED: u64 = 2;
const REVISION: u64 = 3;
const KEPT: u64 = 4;
const GRID: live.Kind = .{
    name = "nav grid",
    numbers = .{
        .{ name = "cells" },
        .{ name = "open cells" },
        .{ name = "weighted cells" },
        .{ name = "revision", has_peak = false },
        .{ name = "contents kept" },
    },
};

/// Every array has a border of one blocked cell on each side, so no step a search takes leaves it. A cell's position in
/// them is `(y + 1) * stride + x + 1`.
pub const Grid := struct {
    width: u32;
    height: u32;
    stride: u32;
    costs: Slice(*mut u8);
    /// A bit a cell, set where it is open, once by rows and once by columns, which a straight run reads 64 at a time.
    open_rows: Slice(*mut u64);
    open_columns: Slice(*mut u64);
    row_words: u32;
    column_words: u32;
    open_count: u32 = 0;
    /// The open cells of another cost than `COST_DEFAULT`. While there is none, jump point search is exact.
    weighted_count: u32 = 0;
    /// A hash of the size and of every cell's cost, so two grids of one revision are the same, whichever run, level or
    /// side of a rewind they are from. Whoever planned on another one knows to plan again.
    revision: u64 = 0;
    contents: Contents(u8);
    object: live.Object = .{};
};

/// Every cell open at `COST_DEFAULT`.
pub const Grid.create := fn(
    memory: *mut arena.Arena,
    size: struct { width: u32; height: u32; name: String = ""; },
    site: meta.Location = meta.caller(),
) -> Result(Grid, arena.OutOfMemory)
requires size.width > 0 and size.height > 0 and size.width <= 65534 and size.height <= 65534
{
    let stride := size.width + 2;
    let rows := size.height + 2;
    let row_words := (stride + 63) / 64;
    let column_words := (rows + 63) / 64;
    let mut grid: Grid = .{
        width = size.width,
        height = size.height,
        stride,
        costs = memory.push_slice(u8, u64.(stride) * rows)!,
        open_rows = memory.push_slice(u64, u64.(rows) * row_words)!,
        open_columns = memory.push_slice(u64, u64.(stride) * column_words)!,
        row_words,
        column_words,
        contents = Contents(u8).create(memory),
    };
    grid.fill(COST_DEFAULT);
    grid.object = context.live.open(&GRID, size.name, site);
    grid.numbers_show();
    return grid;
};

#resource.Release
pub const Grid.destroy := fn(grid: *mut Grid) {
    context.live.close(grid.object);
    grid.object = .{};
};

pub const Grid.numbers_show := fn(grid: *Grid) {
    context.live.set(grid.object, CELLS, u64.(grid.width) * grid.height);
    context.live.set(grid.object, OPEN, grid.open_count);
    context.live.set(grid.object, WEIGHTED, grid.weighted_count);
    context.live.set(grid.object, REVISION, grid.revision);
};

pub const Grid.contains := fn(grid: *Grid, cell: Cell) -> b8 {
    return cell.x >= 0 and cell.y >= 0 and s64.(cell.x) < s64.(grid.width) and s64.(cell.y) < s64.(grid.height);
};

/// Where the cell stands in `costs`, `.none` off the grid.
pub const Grid.position := fn(grid: *Grid, cell: Cell) -> ?u32 {
    if not grid.contains(cell) {
        return .none;
    }
    return .some((convert.exact(u32, cell.y) + 1) * grid.stride + convert.exact(u32, cell.x) + 1);
};

/// The cell at a position inside the border.
pub const Grid.cell := fn(grid: *Grid, position: u32) -> Cell {
    return .{ x = convert.exact(s32, position % grid.stride) - 1, y = convert.exact(s32, position / grid.stride) - 1 };
};

/// `BLOCKED` off the grid.
pub const Grid.cost := fn(grid: *Grid, cell: Cell) -> u8 {
    let .some(position) := grid.position(cell) else {
        return BLOCKED;
    };
    return grid.costs[position];
};

pub const Grid.is_open := fn(grid: *Grid, cell: Cell) -> b8 {
    return grid.cost(cell) != BLOCKED;
};

/// Nothing off the grid, which stays blocked.
pub const Grid.cost_set := fn(grid: *mut Grid, cell: Cell, cost: u8) {
    if grid.cost_edit(cell, cost) {
        grid.numbers_show();
    }
};

/// As `cost_set`, without writing the live numbers, and whether the cell changed. A run of edits ends with one
/// `numbers_show` where any of them did.
pub const Grid.cost_edit := fn(grid: *mut Grid, cell: Cell, cost: u8) -> b8 {
    let .some(position) := grid.position(cell) else {
        return false;
    };
    let before := grid.costs[position];
    if before == cost {
        return false;
    }
    grid.costs[position] = cost;
    grid.open_count = grid.open_count - count_if(before != BLOCKED) + count_if(cost != BLOCKED);
    grid.weighted_count = grid.weighted_count - count_if(is_weighted(before)) + count_if(is_weighted(cost));
    grid.open_bits_set(position % grid.stride, position / grid.stride, cost != BLOCKED);
    grid.revision = grid.revision -% cell_hash(position, before) +% cell_hash(position, cost);
    return true;
};

/// Writes one cost and nothing that follows from it, nothing off the grid. A run of them ends with `costs_count`, which
/// works every counter, bit and the revision out in one pass: the way to change most of a grid.
pub const Grid.cost_put := fn(grid: *mut Grid, cell: Cell, cost: u8) {
    let .some(position) := grid.position(cell) else {
        return;
    };
    grid.costs[position] = cost;
};

/// The part one cell has in a grid's revision, the sum of them all.
const cell_hash := fn(position: u32, cost: u8) -> u64 {
    return hash.Hasher.create(u64.(position) * 256 + cost).finish();
};

pub const Grid.fill := fn(grid: *mut Grid, cost: u8) {
    for y in 1 ..= grid.height {
        for x in 1 ..= grid.width {
            grid.costs[y * grid.stride + x] = cost;
        }
    }
    grid.costs_count();
};

/// Works out again all that follows from the costs.
pub const Grid.costs_count := fn(grid: *mut Grid) {
    let mut size := hash.Hasher.create(grid.width);
    size.write_word(grid.height);
    grid.revision = size.finish();
    grid.open_count = 0;
    grid.weighted_count = 0;
    for y in 1 ..= grid.height {
        for x in 1 ..= grid.width {
            let position := y * grid.stride + x;
            let cost := grid.costs[position];
            grid.open_bits_set(x, y, cost != BLOCKED);
            grid.open_count += count_if(cost != BLOCKED);
            grid.weighted_count += count_if(is_weighted(cost));
            grid.revision = grid.revision +% cell_hash(position, cost);
        }
    }
    grid.numbers_show();
};

/// Blocks each cell that `is_solid` says is, and opens the others at `COST_DEFAULT`: how a tile map's layer, where any
/// tile that is not empty is solid, or a level drawn as text becomes a grid.
pub const Grid.read := fn(grid: *mut Grid, $is_solid: fn(cell: Cell) -> b8) {
    @trace("nav.grid.read") {
        for y in 0 .. grid.height {
            for x in 0 .. grid.width {
                let cell: Cell = .{ x = convert.exact(s32, x), y = convert.exact(s32, y) };
                grid.cost_put(cell, if is_solid(cell) { BLOCKED } else { COST_DEFAULT });
            }
        }
        grid.costs_count();
    }
};

/// Takes over the cells of `source`, which has the same size.
pub const Grid.copy_from := fn(grid: *mut Grid, source: *Grid)
requires grid.width == source.width and grid.height == source.height
{
    elements_copy(grid.costs, source.costs);
    elements_copy(grid.open_rows, source.open_rows);
    elements_copy(grid.open_columns, source.open_columns);
    grid.open_count = source.open_count;
    grid.weighted_count = source.weighted_count;
    grid.revision = source.revision;
    grid.numbers_show();
};

/// A line a row: `#` blocked, `.` at the default cost, `~` at another.
pub const Grid.format := fn(grid: *Grid, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    for y in 1 ..= grid.height {
        for x in 1 ..= grid.width {
            let cost := grid.costs[y * grid.stride + x];
            out.write(if cost == BLOCKED { "#" } else if cost == COST_DEFAULT { "." } else { "~" })!;
        }
        out.write("\n")!;
    }
};

const Grid.open_bits_set := fn(grid: *mut Grid, x: u32, y: u32, is_open: b8) {
    let row := &mut grid.open_rows[y * grid.row_words + x / 64];
    let column := &mut grid.open_columns[x * grid.column_words + y / 64];
    let row_bit: u64 = 1 << (x % 64);
    let column_bit: u64 = 1 << (y % 64);
    if is_open {
        *row = *row | row_bit;
        *column = *column | column_bit;
    } else {
        *row = *row & ~row_bit;
        *column = *column & ~column_bit;
    }
};

/// Takes over a kept content.
pub const Grid.costs_put := fn(grid: *mut Grid, content: *Content(u8))
requires grid.costs.count == content.values.count
{
    if grid.revision != content.revision {
        elements_copy(grid.costs, content.values);
        grid.costs_count();
    }
};

// GOING BACK

/// What copies hold of one part, each content once however many of them hold it, so a history of an unchanged grid
/// keeps one. It lies in the part's memory and grows by as many contents as the moments kept differ.
pub const Contents := struct(T: type) {
    memory: *mut arena.Arena;
    all: list.DynamicArray(*mut Content(T));
};

pub const Content := struct(T: type) {
    revision: u64;
    holders: u32 = 0;
    values: Slice(*mut T);
};

pub const Contents.create := fn(memory: *mut arena.Arena) -> Contents($T) {
    return .{ memory, all = list.DynamicArray(*mut Content(T)).create(memory) };
};

/// The content of this revision, for one holder more, who ends with `Content.release`.
pub const Contents.hold := fn(
    contents: *mut Contents($T),
    revision: u64,
    values: Slice(*T),
) -> Result(*mut Content(T), arena.OutOfMemory) {
    let mut unused: ?*mut Content(T) = .none;
    for entry in contents.all.items {
        let content := *entry;
        if content.revision == revision {
            content.holders += 1;
            return .value(content);
        }
        if content.holders == 0 {
            unused = .some(content);
        }
    }
    if unused is .none {
        let made := contents.memory.push_uninitialized(Content(T), 1)!.start;
        *made = .{ revision, values = contents.memory.push_uninitialized(T, values.count)! };
        _ = contents.all.push(made)!;
        unused = .some(made);
    }
    let .some(content) := unused else {
        unreachable;
    };
    elements_copy(content.values, values);
    content.revision = revision;
    content.holders = 1;
    return .value(content);
};

pub const Content.release := fn(content: *mut Content($T)) {
    content.holders -= 1;
};

pub const CopyError := union {
    /// It was never taken, or taking it failed.
    nothing_kept;
};

/// The costs of one moment.
pub const GridCopy := struct {
    content: ?*mut Content(u8) = .none;
};

pub const Grid.Copy := GridCopy;

pub const Grid.copy_create := fn(_: *Grid, _: *mut arena.Arena) -> Result(GridCopy, error.Error) {
    return .value(.{});
};

pub const Grid.copy_destroy := fn(copy: *mut GridCopy) {
    if let .some(content) := copy.content {
        content.release();
    }
    copy.content = .none;
};

pub const Grid.copy_take := fn(grid: *mut Grid, copy: *mut GridCopy) -> Result(void, error.Error) {
    Grid.copy_destroy(copy);
    copy.content = .some(grid.contents.hold(grid.revision, grid.costs)!);
    context.live.set(grid.object, KEPT, grid.contents.all.items.count);
};

pub const Grid.copy_ready := fn(_: *mut Grid, copy: *GridCopy) -> Result(void, error.Error) {
    if copy.content is .none {
        return .error(error.create(CopyError.nothing_kept, "the copy holds no moment of the grid"));
    }
};

pub const Grid.copy_restore := fn(grid: *mut Grid, copy: *GridCopy) {
    if let .some(content) := copy.content {
        grid.costs_put(content);
    }
};

pub const Grid.digest := fn(grid: *Grid) -> u64 {
    return grid.revision;
};

pub const elements_copy := fn(target: Slice(*mut $T), source: Slice(*T)) {
    for position in 0 .. source.count {
        target[position] = source[position];
    }
};

const is_weighted := fn(cost: u8) -> b8 {
    return cost != BLOCKED and cost != COST_DEFAULT;
};

const count_if := fn(holds: b8) -> u32 {
    return if holds { 1 } else { 0 };
};

// Steps, which wrap: the border keeps every position they reach inside the arrays.

const BACK: u32 = u32.maximum;

/// The straight ones first, so a search without diagonals takes the first half.
const STEPS_X: u32[8] = .{ 1, BACK, 0, 0, 1, 1, BACK, BACK };
const STEPS_Y: u32[8] = .{ 0, 0, 1, BACK, 1, BACK, 1, BACK };

/// The two straight steps beside each diagonal one, by their places in `STEPS_X`.
const DIAGONAL_SIDES: u32[2][4] = .{ .{ 0, 2 }, .{ 0, 3 }, .{ 1, 2 }, .{ 1, 3 } };

const Around := struct {
    positions: u32[8];
    costs: u8[8];
};

const Grid.around := fn(grid: *Grid, position: u32) -> Around {
    let mut around: Around = .{ positions = .{}, costs = .{} };
    for step in 0 .. 8 {
        let next := position +% STEPS_X[step] +% STEPS_Y[step] *% grid.stride;
        around.positions[step] = next;
        around.costs[step] = grid.costs[next];
    }
    return around;
};

/// Whether step `step` may be taken: into an open cell, and for a diagonal not squeezed between two blocked ones.
const Around.is_open := fn(around: *Around, step: u32, cuts_corners: b8) -> b8 {
    if around.costs[step] == BLOCKED {
        return false;
    }
    if step < 4 or cuts_corners {
        return true;
    }
    let sides := DIAGONAL_SIDES[step - 4];
    return around.costs[sides[0]] != BLOCKED or around.costs[sides[1]] != BLOCKED;
};

const step_cost := fn(step: u32) -> u32 {
    return if step < 4 { STEP_STRAIGHT } else { STEP_DIAGONAL };
};

const distance_between := fn(left: u32, right: u32) -> u32 {
    return if left > right { left - right } else { right - left };
};

/// A position by column and row, split once where a search asks about it often.
const Spot := struct {
    position: u32 = 0;
    column: u32 = 0;
    row: u32 = 0;
};

const Grid.spot := fn(grid: *Grid, position: u32) -> Spot {
    let row := position / grid.stride;
    return .{ position, column = position - row * grid.stride, row };
};

/// The cost of the way from one cell to another over open cells at the default cost, never more than the true one.
const estimate_between := fn(from: *Spot, to: *Spot, diagonal: b8) -> u32 {
    let across := distance_between(from.column, to.column);
    let along := distance_between(from.row, to.row);
    if not diagonal {
        return (across + along) * STEP_STRAIGHT;
    }
    let low := math.min(across, along);
    return low * STEP_DIAGONAL + (math.max(across, along) - low) * STEP_STRAIGHT;
};

// One path.

pub const Method := enum u8 {
    /// `.jump` where it is exact, else `.expand`.
    automatic;
    /// A* over every cell.
    expand;
    /// Jump point search, which opens only the cells where a way may turn. It takes diagonals and reads every open
    /// cell as `COST_DEFAULT`.
    jump;
};

pub const Options := struct {
    diagonal: b8 = true;
    /// Whether a diagonal may pass between two blocked cells.
    cuts_corners: b8 = false;
    /// How many cells a search may expand, its budget: counted and not timed, so every machine gives up at the same
    /// place. `.none` is the whole grid.
    expanded_max: ?u32 = .none;
    /// Whether a goal out of reach is answered by the way to the explored cell nearest it.
    partial: b8 = false;
    method: Method = .automatic;
    /// How many cells a path may have: a longer one is refused as `.out_of_memory`, as if its memory had run out. `.none`
    /// is no bound.
    cells_max: ?u32 = .none;
};

pub const Path := struct {
    /// Every cell from the start to the end, both included.
    cells: Slice(*Cell);
    cost: u64;
    /// Whether it ends short of the goal, as `Options.partial` allows.
    is_partial: b8;
    /// What it took to find.
    expanded: u32;
};

/// Why there is no path.
pub const Refusal := union {
    start_blocked: Cell;
    goal_blocked: Cell;
    goal_outside: Cell;
    /// Every cell the start reaches was looked at, and the goal is none of them.
    no_way: Closest;
    /// `Options.expanded_max` ran out first.
    out_of_budget: Closest;
    out_of_memory;
};

/// How far a search came.
pub const Closest := struct {
    cell: Cell;
    expanded: u32;
};

pub const Refusal.format := fn(refusal: *Refusal, out: *mut io.Writer, _: text.Options) -> Result(void, error.Error) {
    switch *refusal {
        case .start_blocked(cell): { out.write(f"the start {cell} is blocked")!; };
        case .goal_blocked(cell): { out.write(f"the goal {cell} is blocked")!; };
        case .goal_outside(cell): { out.write(f"the goal {cell} is off the grid")!; };
        case .no_way(closest): {
            out.write(f"no way leads there, the closest cell is {closest.cell}, {closest.expanded} expanded")!;
        };
        case .out_of_budget(closest): {
            out.write(f"the budget of {closest.expanded} cells ran out, the closest was {closest.cell}")!;
        };
        case .out_of_memory: { out.write("there is no memory for the path")!; };
    }
};

const SEARCHES: u64 = 0;
const EXPANDED: u64 = 1;
const PARTIAL: u64 = 2;
const REFUSED: u64 = 3;
const OPEN_CELLS: u64 = 4;
const SEARCH: live.Kind = .{
    name = "nav search",
    numbers = .{
        .{ name = "searches" },
        .{ name = "expanded cells" },
        .{ name = "partial paths" },
        .{ name = "refused" },
        .{ name = "open list" },
    },
    links = .{ "grid" },
};

const NOT_OPEN: u32 = u32.maximum;
const LIST_HEAD: u32 = u32.maximum - 1;
const LIST_END: u32 = u32.maximum;

/// What a search knows of a cell, void unless `stamp` is the search's own.
const Node := struct {
    /// In `u64`, since a long way over dear cells costs more than a `u32` holds.
    cost: u64 = 0;
    estimate: u64 = 0;
    stamp: u32 = 0;
    came_from: u32 = 0;
    open_next: u32 = LIST_END;
    open_previous: u32 = NOT_OPEN;
};

/// The scratch memory of one search at a time over grids of one size, kept between searches.
///
/// The open list is Dial's bucket queue, a ring of lists by estimate with one unit of cost a bucket. The estimate never
/// overshoots, so none pushed is below the one being expanded nor more than two steps above it, and a cursor walks
/// forward through the occupied bits and never laps. A bucket is a stack: of equal estimates the last one in, usually
/// further along, comes out first.
pub const Search := struct {
    grid: *Grid;
    nodes: Slice(*mut Node);
    buckets: Slice(*mut u32);
    occupied: Slice(*mut u64);
    bucket_mask: u32;
    stamp: u32 = 0;
    open_count: u32 = 0;
    cursor: u64 = 0;
    object: live.Object = .{};
};

pub const Search.create := fn(
    memory: *mut arena.Arena,
    grid: *Grid,
    site: meta.Location = meta.caller(),
) -> Result(Search, arena.OutOfMemory) {
    let ring := ring_size(grid.width, grid.height);
    let search: Search = .{
        grid,
        nodes = memory.push_slice(Node, grid.costs.count)!,
        buckets = memory.push_slice(u32, ring)!,
        occupied = memory.push_slice(u64, ring / 64)!,
        bucket_mask = ring - 1,
        object = context.live.open(&SEARCH, "", site),
    };
    context.live.link_set(search.object, 0, grid.object);
    context.live.capacity_set(search.object, OPEN_CELLS, u64.(grid.width) * grid.height);
    return search;
};

#resource.Release
pub const Search.destroy := fn(search: *mut Search) {
    context.live.close(search.object);
    search.object = .{};
};

/// A power of two above the most one step can raise an estimate by: twice its cost, its own and what the estimate can
/// drop. The dearest step is a diagonal into the highest cost, or a jump across the longer side.
const ring_size := fn(width: u32, height: u32) -> u32 {
    let step_max := math.max(STEP_DIAGONAL * u32.(u8.maximum), STEP_DIAGONAL * math.max(width, height));
    let mut ring: u32 = 64;
    while ring <= 2 * step_max limit iterations 32 {
        ring *= 2;
    }
    return ring;
};

/// The cheapest way from `from` to `to`, its cells in `memory`.
pub const Search.path := fn(
    search: *mut Search,
    memory: *mut arena.Arena,
    from: Cell,
    to: Cell,
    options: Options = .{},
) -> Result(Path, Refusal) {
    @trace("nav.path") {
        let result := search.path_find(memory, from, to, options);
        context.live.add(search.object, SEARCHES);
        switch result {
            case .value(path): {
                context.live.add(search.object, EXPANDED, path.expanded);
                if path.is_partial {
                    context.live.add(search.object, PARTIAL);
                }
            };
            case .error(refusal): {
                context.live.add(search.object, REFUSED);
                switch refusal {
                    case .no_way(closest), .out_of_budget(closest): {
                        context.live.add(search.object, EXPANDED, closest.expanded);
                    };
                    case .start_blocked(_), .goal_blocked(_), .goal_outside(_), .out_of_memory: {};
                }
            };
        }
        return result;
    }
};

const Search.path_find := fn(
    search: *mut Search,
    memory: *mut arena.Arena,
    from: Cell,
    to: Cell,
    options: Options,
) -> Result(Path, Refusal) {
    let grid := search.grid;
    if not grid.is_open(from) {
        return .error(.start_blocked(from));
    }
    let .some(goal) := grid.position(to) else {
        return .error(.goal_outside(to));
    };
    if not options.partial and grid.costs[goal] == BLOCKED {
        return .error(.goal_blocked(to));
    }
    let start := grid.position(from).or_error(.start_blocked(from))!;

    let jumps := switch options.method {
        case .automatic: { options.diagonal and grid.weighted_count == 0 };
        case .expand: { false };
        case .jump: {
            assert options.diagonal;
            true
        };
    };
    let mut reached := search.explore(start, goal, options, jumps);
    if jumps and options.partial and not reached.is_found {
        // Only the turning cells were opened, which a walled off goal leaves far from it. A* looks at every cell.
        reached = search.explore(start, goal, options, false);
    }

    if not reached.is_found and not options.partial {
        let closest: Closest = .{ cell = grid.cell(reached.end), expanded = reached.expanded };
        return .error(if reached.is_out_of_budget { .out_of_budget(closest) } else { .no_way(closest) });
    }
    return .value(
        .{
            cells = search.cells_write(memory, start, reached.end, options.cells_max)!,
            cost = search.nodes[reached.end].cost,
            is_partial = not reached.is_found,
            expanded = reached.expanded,
        },
    );
};

const Reached := struct {
    /// The goal, or the explored cell nearest it.
    end: u32;
    is_found: b8 = false;
    is_out_of_budget: b8 = false;
    expanded: u32 = 0;
};

const Search.explore := fn(
    search: *mut Search,
    start: u32,
    goal_position: u32,
    options: Options,
    jumps: b8,
) -> Reached {
    let grid := search.grid;
    let budget := options.expanded_max.or(grid.width * grid.height);
    let goal := grid.spot(goal_position);
    let start_spot := grid.spot(start);
    search.begin(start, estimate_between(&start_spot, &goal, options.diagonal));

    let mut reached: Reached = .{ end = start };
    while let .some(position) := search.open_pop() limit none {
        if position == goal.position {
            reached.end = goal.position;
            reached.is_found = true;
            break;
        }
        reached.end = search.closer(reached.end, position);
        if reached.expanded == budget {
            reached.is_out_of_budget = true;
            break;
        }
        reached.expanded += 1;
        if jumps {
            search.jumps_open(position, start, &goal, options.cuts_corners);
        } else {
            search.neighbours_open(position, &goal, options);
        }
    }
    return reached;
};

const Search.begin := fn(search: *mut Search, start: u32, estimate: u64) {
    // A stamp a search is cheaper than clearing every node. Once they run out, one clearing starts them again.
    if search.stamp == u32.maximum {
        for node in search.nodes {
            node.stamp = 0;
        }
        search.stamp = 0;
    }
    search.stamp += 1;
    for word in search.occupied {
        *word = 0;
    }
    search.open_count = 0;
    search.cursor = estimate;
    search.node_open(start, start, 0, estimate);
};

/// Of two explored cells the one with the lower estimate to the goal, of equal ones the cheaper to reach.
const Search.closer := fn(search: *Search, best: u32, candidate: u32) -> u32 {
    let best_left := search.estimate_left(best);
    let left := search.estimate_left(candidate);
    let is_closer := left < best_left or (left == best_left and search.nodes[candidate].cost < search.nodes[best].cost);
    return if is_closer { candidate } else { best };
};

/// What `node_open` added to the cost of an explored cell: its estimate to the goal.
const Search.estimate_left := fn(search: *Search, position: u32) -> u64 {
    let node := &search.nodes[position];
    return node.estimate - node.cost;
};

const Search.neighbours_open := fn(search: *mut Search, position: u32, goal: *Spot, options: Options) {
    let from := search.grid.spot(position);
    let around := search.grid.around(position);
    let cost := search.nodes[position].cost;
    let steps: u32 = if options.diagonal { 8 } else { 4 };
    for step in 0 .. steps {
        if around.is_open(step, options.cuts_corners) {
            let next: Spot = .{
                position = around.positions[step],
                column = from.column +% STEPS_X[step],
                row = from.row +% STEPS_Y[step],
            };
            let next_cost := cost + step_cost(step) * around.costs[step];
            search.node_reach(position, next.position, next_cost, estimate_between(&next, goal, options.diagonal));
        }
    }
};

/// Takes the way to `next` over `from` when it is the first or a cheaper one.
const Search.node_reach := fn(search: *mut Search, from: u32, next: u32, cost: u64, estimate_left: u32) {
    let node := &search.nodes[next];
    if node.stamp != search.stamp or cost < node.cost {
        search.node_open(next, from, cost, cost + estimate_left);
    }
};

const Search.node_open := fn(search: *mut Search, position: u32, from: u32, cost: u64, estimate: u64) {
    assert estimate >= search.cursor and estimate - search.cursor <= search.bucket_mask;
    let node := &mut search.nodes[position];
    if node.stamp == search.stamp and node.open_previous != NOT_OPEN {
        search.open_unlink(position);
    } else {
        search.open_count += 1;
        if live.IS_MEASURING {
            context.live.set(search.object, OPEN_CELLS, search.open_count);
        }
    }

    let bucket := estimate & search.bucket_mask;
    let word := &mut search.occupied[bucket / 64];
    let bit: u64 = 1 << (bucket % 64);
    let head := if (*word & bit) != 0 { search.buckets[bucket] } else { LIST_END };
    *node = .{ stamp = search.stamp, cost, estimate, came_from = from, open_next = head, open_previous = LIST_HEAD };
    if head != LIST_END {
        search.nodes[head].open_previous = position;
    }
    search.buckets[bucket] = position;
    *word = *word | bit;
};

const Search.open_unlink := fn(search: *mut Search, position: u32) {
    let node := search.nodes[position];
    let bucket := node.estimate & search.bucket_mask;
    if node.open_next != LIST_END {
        search.nodes[node.open_next].open_previous = node.open_previous;
    }
    if node.open_previous != LIST_HEAD {
        search.nodes[node.open_previous].open_next = node.open_next;
    } else if node.open_next != LIST_END {
        search.buckets[bucket] = node.open_next;
    } else {
        let word := &mut search.occupied[bucket / 64];
        *word = *word & ~(u64.(1) << (bucket % 64));
    }
    search.nodes[position].open_previous = NOT_OPEN;
};

const Search.open_pop := fn(search: *mut Search) -> ?u32 {
    if search.open_count == 0 {
        return .none;
    }
    let from := convert.truncate(u32, search.cursor) & search.bucket_mask;
    let bucket := search.bucket_next(from);
    let position := search.buckets[bucket];
    search.cursor += (bucket -% from) & search.bucket_mask;
    assert search.nodes[position].estimate == search.cursor;
    search.open_unlink(position);
    search.open_count -= 1;
    return .some(position);
};

/// The first occupied bucket from `from` on around the ring. There is one while a cell is open.
const Search.bucket_next := fn(search: *Search, from: u32) -> u32 {
    let mut word := from / 64;
    let mut occupied := search.occupied[word] & (u64.maximum << (from % 64));
    while occupied == 0 limit none {
        word = (word + 1) % (search.bucket_mask / 64 + 1);
        occupied = search.occupied[word];
    }
    return word * 64 + convert.exact(u32, bits.trailing_zeros(occupied));
};

/// The cells from `start` to `end`, filled in where the way ran straight from one to the next. Counted first, and
/// refused where there are more than `cells_max`.
const Search.cells_write := fn(
    search: *Search,
    memory: *mut arena.Arena,
    start: u32,
    end: u32,
    cells_max: ?u32,
) -> Result(Slice(*Cell), arena.OutOfMemory) {
    let grid := search.grid;
    let mut count: u64 = 1;
    let mut walked := end;
    while walked != start limit none {
        let from := search.nodes[walked].came_from;
        let across := distance_between(walked % grid.stride, from % grid.stride);
        count += math.max(across, distance_between(walked / grid.stride, from / grid.stride));
        walked = from;
    }
    if let .some(most) := cells_max and count > most {
        return .error(.out_of_memory);
    }

    let cells := memory.push_uninitialized(Cell, count)!;
    let mut here := grid.cell(end);
    let mut from := search.nodes[end].came_from;
    cells[count - 1] = here;
    for back in 1 .. count {
        let target := grid.cell(from);
        here = .{ x = here.x + toward(here.x, target.x), y = here.y + toward(here.y, target.y) };
        cells[count - 1 - back] = here;
        if here == target {
            from = search.nodes[from].came_from;
        }
    }
    return cells;
};

const toward := fn(from: s32, to: s32) -> s32 {
    return if to > from { 1 } else if to < from { -1 } else { 0 };
};

// Jumps: a run goes on in one direction to the goal, a wall or a cell where a wall beside it forces a turn, and only
// those cells are opened. After Harabor and Grastien, with the corner rule of `expand`, so both agree on every cost.

const Search.jumps_open := fn(search: *mut Search, position: u32, start: u32, goal: *Spot, cuts_corners: b8) {
    let grid := search.grid;
    let node := search.nodes[position];
    let here := grid.spot(position);
    let mut runs: Runs = .{};
    if position == start {
        for step in 0 .. 8 {
            runs.add(STEPS_X[step], STEPS_Y[step]);
        }
    } else {
        let from := grid.spot(node.came_from);
        runs.follow(grid, &here, &from);
    }
    for run in 0 .. runs.count {
        if let .some(found_position) := grid.jump(&here, runs.x[run], runs.y[run], goal, cuts_corners) {
            let found := grid.spot(found_position);
            // A run is straight or diagonal, so its estimate is its cost.
            let cost := node.cost + estimate_between(&here, &found, true);
            search.node_reach(position, found_position, cost, estimate_between(&found, goal, true));
        }
    }
};

/// The directions worth a run from a cell.
const Runs := struct {
    x: u32[8] = .{};
    y: u32[8] = .{};
    count: u32 = 0;
};

const Runs.add := fn(runs: *mut Runs, x: u32, y: u32) {
    runs.x[runs.count] = x;
    runs.y[runs.count] = y;
    runs.count += 1;
};

/// Onward from where the way came, and past each wall that ends beside the cell.
const Runs.follow := fn(runs: *mut Runs, grid: *Grid, here: *Spot, from: *Spot) {
    let position := here.position;
    let x := direction(from.column, here.column);
    let y := direction(from.row, here.row);
    runs.add(x, y);
    if x != 0 and y != 0 {
        runs.add(x, 0);
        runs.add(0, y);
        if grid.is_wall(position, 0 -% x, 0) {
            runs.add(0 -% x, y);
        }
        if grid.is_wall(position, 0, 0 -% y) {
            runs.add(x, 0 -% y);
        }
        return;
    }
    let sides: u32[2] = .{ BACK, 1 };
    for side in sides {
        if x != 0 and grid.is_wall(position, 0, side) {
            runs.add(x, side);
        }
        if y != 0 and grid.is_wall(position, side, 0) {
            runs.add(side, y);
        }
    }
};

const direction := fn(from: u32, to: u32) -> u32 {
    return if to > from { 1 } else if to < from { BACK } else { 0 };
};

const Grid.is_wall := fn(grid: *Grid, position: u32, x: u32, y: u32) -> b8 {
    return grid.costs[position +% x +% y *% grid.stride] == BLOCKED;
};

/// Where a run from `position` stops to turn, `.none` when it hits a wall.
const Grid.jump := fn(grid: *Grid, from: *Spot, x: u32, y: u32, goal: *Spot, cuts_corners: b8) -> ?u32 {
    if x == 0 or y == 0 {
        return grid.jump_straight(from, x, y, goal);
    }
    let mut at := from.position;
    let mut spot: Spot = *from;
    // A run is a straight line, so it meets the border within the longer side.
    for _ in 0 ..= math.max(grid.width, grid.height) {
        if not cuts_corners and grid.is_wall(at, x, 0) and grid.is_wall(at, 0, y) {
            return .none;
        }
        at = at +% x +% y *% grid.stride;
        spot.position = at;
        spot.column = spot.column +% x;
        spot.row = spot.row +% y;
        if grid.costs[at] == BLOCKED {
            return .none;
        }
        let is_forced := (not grid.is_wall(at, 0 -% x, y) and grid.is_wall(at, 0 -% x, 0))
            or (not grid.is_wall(at, x, 0 -% y) and grid.is_wall(at, 0, 0 -% y));
        // A diagonal also stops where one of its straight runs would find something.
        let turns := at == goal.position or is_forced or grid.jump_straight(&spot, x, 0, goal) is .some(_)
            or grid.jump_straight(&spot, 0, y, goal) is .some(_);
        if turns {
            return .some(at);
        }
    }
    return .none;
};

const Grid.jump_straight := fn(grid: *Grid, from: *Spot, x: u32, y: u32, goal: *Spot) -> ?u32 {
    let column := from.column;
    let row := from.row;
    let goal_column := goal.column;
    let goal_row := goal.row;
    if x != 0 {
        let line: Line = .{
            open = line_of(grid.open_rows, grid.row_words, row),
            before = line_of(grid.open_rows, grid.row_words, row - 1),
            after = line_of(grid.open_rows, grid.row_words, row + 1),
            goal = if goal_row == row { .some(goal_column) } else { .none },
        };
        let found := if x == 1 { line.next(column)? } else { line.previous(column)? };
        return .some(row * grid.stride + found);
    }
    let line: Line = .{
        open = line_of(grid.open_columns, grid.column_words, column),
        before = line_of(grid.open_columns, grid.column_words, column - 1),
        after = line_of(grid.open_columns, grid.column_words, column + 1),
        goal = if goal_column == column { .some(goal_row) } else { .none },
    };
    let found := if y == 1 { line.next(row)? } else { line.previous(row)? };
    return .some(found * grid.stride + column);
};

const line_of := fn(lines: Slice(*u64), words: u32, index: u32) -> Slice(*u64) {
    let start := u64.(index) * words;
    return lines[start .. start + words];
};

/// The open bits of a row or a column and of the lines on both sides of it.
const Line := struct {
    open: Slice(*u64);
    before: Slice(*u64);
    after: Slice(*u64);
    goal: ?u32;
};

/// The first cell past `from` where a run ends, `.none` when that is a wall. Bit `i` of a side shifted down is the side
/// one cell further along, so a side blocked here and open there forces a turn.
const Line.next := fn(line: *Line, from: u32) -> ?u32 {
    let first := from + 1;
    for word in first / 64 .. convert.exact(u32, line.open.count) {
        let forced := turns_up(line.before, word) | turns_up(line.after, word);
        let mut stops := ~line.open[word] | forced | line.goal_bit(word);
        if word == first / 64 {
            stops = stops & (u64.maximum << (first % 64));
        }
        if stops != 0 {
            return line.stop(word, convert.exact(u32, bits.trailing_zeros(stops)));
        }
    }
    return .none;
};

/// As `next`, toward the start of the line.
const Line.previous := fn(line: *Line, from: u32) -> ?u32 {
    let last := from - 1;
    for back in 0 ..= last / 64 {
        let word := last / 64 - back;
        let forced := turns_down(line.before, word) | turns_down(line.after, word);
        let mut stops := ~line.open[word] | forced | line.goal_bit(word);
        if back == 0 {
            stops = stops & (u64.maximum >> (63 - last % 64));
        }
        if stops != 0 {
            return line.stop(word, 63 - convert.exact(u32, bits.leading_zeros(stops)));
        }
    }
    return .none;
};

const Line.goal_bit := fn(line: *Line, word: u32) -> u64 {
    return if let .some(goal) := line.goal and goal / 64 == word { u64.(1) << (goal % 64) } else { 0 };
};

const Line.stop := fn(line: *Line, word: u32, bit: u32) -> ?u32 {
    return if (line.open[word] & (u64.(1) << bit)) != 0 { .some(word * 64 + bit) } else { .none };
};

const turns_up := fn(side: Slice(*u64), word: u32) -> u64 {
    let carried: u64 = if u64.(word) + 1 < side.count { side[word + 1] << 63 } else { 0 };
    return ((side[word] >> 1) | carried) & ~side[word];
};

const turns_down := fn(side: Slice(*u64), word: u32) -> u64 {
    let carried: u64 = if word > 0 { side[word - 1] >> 63 } else { 0 };
    return ((side[word] << 1) | carried) & ~side[word];
};

// Every way to one goal.

const BUILDS: u64 = 0;
const SETTLED: u64 = 1;
const FLOW_REVISION: u64 = 2;
const FLOW: live.Kind = .{
    name = "nav flow",
    numbers = .{ .{ name = "builds" }, .{ name = "reached cells" }, .{ name = "grid revision" } },
    links = .{ "grid" },
};

const UNREACHED: u64 = u64.maximum;

/// More buckets than the straight steps the dearest move spans, a diagonal into the highest cost, so the ring never
/// laps.
const FLOW_BUCKETS: u32 = 512;

/// The way to one goal from every cell, for a crowd that shares it: one build costs about what one long search does.
/// Each flow has its own memory, so several build on several threads while nobody writes the grid.
pub const Flow := struct {
    grid: *Grid;
    /// `.none` before the first build and after one to a blocked goal.
    goal: ?Cell = .none;
    /// The revision of the grid it was built on.
    revision: u64 = 0;
    distances: Slice(*mut u64);
    bucket_next: Slice(*mut u32);
    bucket_previous: Slice(*mut u32);
    buckets: Slice(*mut u32);
    object: live.Object = .{};
} requires FLOW_BUCKETS > STEP_DIAGONAL * u32.(u8.maximum) / STEP_STRAIGHT + 1;

pub const Flow.create := fn(
    memory: *mut arena.Arena,
    grid: *Grid,
    site: meta.Location = meta.caller(),
) -> Result(Flow, arena.OutOfMemory) {
    let cells := grid.costs.count;
    let flow: Flow = .{
        grid,
        distances = memory.push_uninitialized(u64, cells)!,
        bucket_next = memory.push_uninitialized(u32, cells)!,
        bucket_previous = memory.push_uninitialized(u32, cells)!,
        buckets = memory.push_uninitialized(u32, FLOW_BUCKETS)!,
        object = context.live.open(&FLOW, "", site),
    };
    context.live.link_set(flow.object, 0, grid.object);
    context.live.capacity_set(flow.object, SETTLED, u64.(grid.width) * grid.height);
    return flow;
};

#resource.Release
pub const Flow.destroy := fn(flow: *mut Flow) {
    context.live.close(flow.object);
    flow.object = .{};
};

/// Whether the grid changed since the build.
pub const Flow.is_stale := fn(flow: *Flow) -> b8 {
    return flow.goal is .none or flow.revision != flow.grid.revision;
};

/// `build`, unless the flow leads to `goal` over this very grid already. Called in each tick before the flow is read,
/// it makes a flow a mere cache, which no save and no rewind has to keep.
pub const Flow.refresh := fn(flow: *mut Flow, goal: Cell) -> Result(void, union { goal_blocked: Cell; }) {
    if flow.is_stale() or flow.goal != .some(goal) {
        flow.build(goal)!;
    }
};

/// Finds the way to `goal` from every cell, by Dijkstra's algorithm over a ring of buckets one straight step wide. No
/// step costs less than that, so a cell is settled once, whatever the order within a bucket.
pub const Flow.build := fn(flow: *mut Flow, goal: Cell) -> Result(void, union { goal_blocked: Cell; }) {
    let grid := flow.grid;
    flow.goal = .none;
    flow.revision = grid.revision;
    if not grid.is_open(goal) {
        return .error(.goal_blocked(goal));
    }
    let start := grid.position(goal).or_error(.goal_blocked(goal))!;

    @trace("nav.flow.build") {
        for distance in flow.distances {
            *distance = UNREACHED;
        }
        for bucket in flow.buckets {
            *bucket = LIST_END;
        }
        let mut waiting := flow.reach(start, 0);
        let mut settled: u64 = 0;
        let mut bucket: u32 = 0;
        while waiting > 0 limit none {
            while flow.buckets[bucket] != LIST_END limit none {
                let position := flow.buckets[bucket];
                let distance := flow.distances[position];
                flow.unlink(position, distance);
                waiting -= 1;
                settled += 1;

                // A walker comes from the neighbour and enters this cell, so this one's cost counts. The corner rule is
                // that of a path, so whoever follows the flow clips no wall a path would go around.
                let around := grid.around(position);
                let cost := grid.costs[position];
                for step in u32.(0) .. 8 {
                    if around.is_open(step, false) {
                        let next := distance + step_cost(step) * cost;
                        waiting += flow.reach(around.positions[step], next);
                    }
                }
            }
            bucket = (bucket + 1) % FLOW_BUCKETS;
        }
        flow.goal = .some(goal);
        context.live.add(flow.object, BUILDS);
        context.live.set(flow.object, SETTLED, settled);
        context.live.set(flow.object, FLOW_REVISION, flow.revision);
    }
};

const flow_bucket := fn(distance: u64) -> u32 {
    return convert.exact(u32, distance / STEP_STRAIGHT % FLOW_BUCKETS);
};

/// Lowers a cell's distance when `distance` is less, and returns how many cells that newly reached.
const Flow.reach := fn(flow: *mut Flow, position: u32, distance: u64) -> u32 {
    let known := flow.distances[position];
    if distance >= known {
        return 0;
    }
    if known != UNREACHED {
        flow.unlink(position, known);
    }
    let bucket := flow_bucket(distance);
    let head := flow.buckets[bucket];
    flow.distances[position] = distance;
    flow.bucket_next[position] = head;
    flow.bucket_previous[position] = LIST_HEAD;
    if head != LIST_END {
        flow.bucket_previous[head] = position;
    }
    flow.buckets[bucket] = position;
    return count_if(known == UNREACHED);
};

const Flow.unlink := fn(flow: *mut Flow, position: u32, distance: u64) {
    let next := flow.bucket_next[position];
    let previous := flow.bucket_previous[position];
    if previous != LIST_HEAD {
        flow.bucket_next[previous] = next;
    } else {
        flow.buckets[flow_bucket(distance)] = next;
    }
    if next != LIST_END {
        flow.bucket_previous[next] = previous;
    }
};

/// The cost of the way from `cell` to the goal, `.none` where no way leads there.
pub const Flow.distance := fn(flow: *Flow, cell: Cell) -> ?u64 {
    if flow.goal is .none {
        return .none;
    }
    let distance := flow.distances[flow.grid.position(cell)?];
    return if flow.grid.is_open(cell) and distance != UNREACHED { .some(distance) } else { .none };
};

/// The cell beside `cell` that the cheapest way goes to next, `cell` itself at the goal and where no way leads there.
pub const Flow.step := fn(flow: *Flow, cell: Cell) -> Cell {
    let here := flow.distance(cell).or(0);
    if here == 0 {
        return cell;
    }
    let .some(position) := flow.grid.position(cell) else {
        return cell;
    };
    let around := flow.grid.around(position);
    let mut best := position;
    let mut cost_least := u64.maximum;
    for step in u32.(0) .. 8 {
        let next := around.positions[step];
        // Only ever nearer, so nobody walks in circles over a flow that is stale.
        if around.is_open(step, false) and flow.distances[next] < here {
            let cost := flow.distances[next] + step_cost(step) * around.costs[step];
            if cost < cost_least {
                best = next;
                cost_least = cost;
            }
        }
    }
    return flow.grid.cell(best);
};

/// The unit direction of `step`, zero where it stays.
pub const Flow.direction := fn(flow: *Flow, cell: Cell) -> f32x2 {
    return math.normalize_or(flow.step(cell).middle() - cell.middle(), .{ 0.0, 0.0 });
};
