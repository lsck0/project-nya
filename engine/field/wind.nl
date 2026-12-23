//! The wind: a mean push and the gusts it carries along. The gusts are layers of seeded noise that travel with it, so
//! one crosses the grass, the water and the rain as one front. They never come round again, and one seed gives them
//! always.
scope wind;

const arena := scope "std/arena";
const convert := scope "std/convert";
const ground := scope "engine/field/ground";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const shown := scope "engine/shown";

/// Seconds after which `Wind.clock` starts over: 20 pi, in which every wave of the foliage shaders closes.
pub const CLOCK_PERIOD: f32 = 62.831853;

/// One layer of gusts.
const Layer := struct {
    /// Lattice points a world unit.
    frequency: f32;
    /// Of the wind's travel, how much carries it. The finer ones lag, as eddies do, and shear past the broad ones.
    carry: f32;
    /// Lattice points a second it turns over by in place, so a gust changes on its way and calm air still stirs.
    turnover: f32;
    /// They sum to 1, which keeps the gust from -1 to 1.
    amplitude: f32;
};

const LAYERS: Layer[3] = .{
    .{ frequency = 0.045, carry = 1.0, turnover = 0.012, amplitude = 0.50 },
    .{ frequency = 0.11, carry = 0.92, turnover = 0.03, amplitude = 0.30 },
    .{ frequency = 0.27, carry = 0.85, turnover = 0.07, amplitude = 0.20 },
};

/// How far a gust sways across the wind, of how far it swings along it.
const SWIRL: f32 = 0.5;

/// Lattice points between where the swing and the sway are read, so they are not one signal.
const SWIRL_OFFSET: f64 = 61.7;

/// Of `turnover`, what goes along z, and backwards.
const TURNOVER_Z: f64 = 0.61;

/// The strongest wind, how far one carries the air and how long it blows at most. Past them it counts as there, and
/// within them no place in a layer's lattice is too large to count.
const STRENGTH_MOST: f32 = 1.0e9;
const CARRIED_MOST: f64 = 1.0e15;
const AGE_MOST: f64 = 1.0e15;

/// Where a place in a lattice stops counting on, before one more would overflow.
const LATTICE_FURTHEST: f64 = 1.0e18;

/// How far from the origin a grid of nodes is filled, while two of its nodes are still two places in an `f32`.
const GRID_FURTHEST: f32 = 1.0e7;

pub const WindOptions := struct {
    /// None at all is +x.
    direction: f32x3 = .{ 1.0, 0.0, 0.0 };
    /// World units a second. 0 is calm.
    strength: f32 = 0.0;
    /// How much the gusts swing the push: 0 is dead steady, 1 doubles and stills it in turn.
    gustiness: f32 = 0.0;
    /// Two winds of one seed gust alike.
    seed: f32 = 0.0;
} requires math.is_finite(direction) and math.is_finite(strength) and math.is_finite(gustiness)
    and math.is_finite(seed);

/// A plain value: a copy blows alike, and a snapshot of the game holds it whole.
pub const Wind := struct {
    /// Of length 1.
    direction: f32x3;
    /// Level, of length 1, square to `direction`.
    across: f32x3;
    strength: f32;
    gustiness: f32;
    seed: f32;
    /// Seconds, starting over at `CLOCK_PERIOD`: the foliage shaders' clock.
    clock: f32 = 0.0;
    /// How far the mean wind has carried the air on x and z, in `f64` so an hour's way still resolves a tick's step.
    carried: f64x2 = .{ 0.0, 0.0 };
    /// Seconds it has blown.
    age: f64 = 0.0;
} requires is_unit_long(direction) and is_unit_long(across) and strength >= 0.0 and strength <= STRENGTH_MOST
    and gustiness >= 0.0 and gustiness <= 1.0 and math.is_finite(seed) and clock >= 0.0 and clock <= CLOCK_PERIOD
    and math.abs(carried.x) <= CARRIED_MOST and math.abs(carried.y) <= CARRIED_MOST and age >= 0.0
    and age <= AGE_MOST;

/// With room for rounding. False for a NaN.
const is_unit_long := fn(way: f32x3) -> b8 {
    return math.dot(way, way) <= 1.01;
};

pub const Wind.create := fn(options: WindOptions = .{}) -> Wind {
    let mut wind: Wind = .{
        direction = .{ 1.0, 0.0, 0.0 },
        across = .{ 0.0, 0.0, 1.0 },
        strength = 0.0,
        gustiness = 0.0,
        seed = options.seed,
    };
    wind.turn(options.direction, options.strength, options.gustiness);
    return wind;
};

const STRENGTH: u64 = 0;
const GUSTINESS: u64 = 1;
const HEADING: u64 = 2;
const AGE: u64 = 3;

pub const Wind.KIND: live.Kind = .{
    name = "wind",
    numbers = .{
        .{ name = "strength, thousandths of a unit a second" },
        .{ name = "gustiness, thousandths" },
        .{ name = "blows toward, degrees clockwise from north" },
        .{ name = "blown for", unit = .nanoseconds },
    },
};

/// Writes the wind's numbers into its entry on `context.live`. Whoever holds the wind opens the object once, calls this
/// on the same thread after a frame's last change and after a load, and closes the object where the wind ends. The
/// object stands beside the wind, never in what a save or a snapshot copies.
///
/// ```nya
/// let object := context.live.open(&field.Wind.KIND, "wind");
/// ```
pub const Wind.show := fn(wind: *Wind, object: live.Object) {
    context.live.set(object, STRENGTH, shown.thousandths(wind.strength));
    context.live.set(object, GUSTINESS, shown.thousandths(wind.gustiness));
    if let .some(degrees) := shown.heading(.{ wind.direction.x, wind.direction.z }) {
        context.live.set(object, HEADING, degrees);
    }
    context.live.set(object, AGE, shown.nanoseconds(wind.age));
};

/// Blows another way from now on. Gusts under way stay where they are. A negative strength is calm.
pub const Wind.turn := fn(wind: *mut Wind, direction: f32x3, strength: f32, gustiness: f32)
requires math.is_finite(direction) and math.is_finite(strength) and math.is_finite(gustiness)
{
    wind.direction = math.normalize_or(direction, .{ 1.0, 0.0, 0.0 });
    // Level across the wind, or across +x where it blows straight up.
    let up: f32x3 = if math.abs(wind.direction.y) < 0.99 { .{ 0.0, 1.0, 0.0 } } else { .{ 1.0, 0.0, 0.0 } };
    wind.across = math.normalize(math.cross(wind.direction, up));
    wind.strength = math.clamp(strength, 0.0 ..= STRENGTH_MOST);
    wind.gustiness = math.clamp(gustiness, 0.0 ..= 1.0);
};

/// Moves the air on, gusts and all. Once a tick, by whoever holds the wind.
pub const Wind.advance := fn(wind: *mut Wind, seconds: f32)
requires math.is_finite(seconds) and seconds >= 0.0
{
    wind.clock = math.fmod(wind.clock + math.fmod(seconds, CLOCK_PERIOD), CLOCK_PERIOD);
    let way := f64.(wind.strength) * f64.(seconds);
    wind.carried.x = carried_on(wind.carried.x, f64.(wind.direction.x) * way);
    wind.carried.y = carried_on(wind.carried.y, f64.(wind.direction.z) * way);
    wind.age = math.min(wind.age + f64.(seconds), AGE_MOST);
};

const carried_on := fn(carried: f64, way: f64) -> f64 {
    return math.clamp(carried + way, -CARRIED_MOST ..= CARRIED_MOST);
};

/// The mean push alone, which shaders lean foliage along before a gust sways it.
pub const Wind.push := fn(wind: *Wind) -> f32x3 {
    return wind.direction * wind.strength;
};

/// No sample of this wind is faster.
pub const Wind.speed_max := fn(wind: *Wind) -> f32 {
    // The sum of both peaks, which the swing and the sway across never reach at once.
    return wind.strength * (1.0 + wind.gustiness * (1.0 + SWIRL));
};

/// The wind as it reaches things: blowing over a ground that shelters. Everything that reads wind takes one of these,
/// so no reader leaves the shelter out.
pub const Air := struct {
    wind: *Wind;
    shelter: ?*ground.GroundGrid = .none;
};

/// Of the open wind, how much reaches a place.
pub const Air.share := fn(air: *Air, position: f32x3) -> f32 {
    return if let .some(grid) := air.shelter { grid.wind_share(position) } else { 1.0 };
};

/// The velocity of the air at a place, in world units a second. At a NaN it is a NaN where the wind gusts.
pub const Air.sample := fn(air: *Air, position: f32x3) -> f32x3 {
    let wind := air.wind;
    let share := air.share(position);
    let mut gust: f32x2 = .{ 0.0, 0.0 };
    if wind.strength * wind.gustiness * share > 0.0 {
        let seed := wind.lattice_seed();
        for index in 0 .. LAYERS.count {
            let layer := &LAYERS[index];
            let layer_seed := seed +% convert.truncate(u32, index);
            let at := wind.place_in(layer, f64.(position.x), f64.(position.z));
            gust.x += noise(at, layer_seed) * layer.amplitude;
            gust.y += noise(at + f64x2.{ SWIRL_OFFSET, -SWIRL_OFFSET }, layer_seed) * layer.amplitude;
        }
    }
    return wind.composed(gust) * share;
};

/// `gust.x` swings the push and `gust.y` sways across it, both from -1 to 1.
const Wind.composed := fn(wind: *Wind, gust: f32x2) -> f32x3 {
    let swing := wind.strength * wind.gustiness;
    return wind.push() + wind.direction * (swing * gust.x) + wind.across * (swing * SWIRL * gust.y);
};

const Wind.lattice_seed := fn(wind: *Wind) -> u32 {
    return math.bits(convert.truncate(s32, math.clamp(wind.seed * 8191.0, -2.0e9 ..= 2.0e9)));
};

/// Where in a layer's lattice the air at x and z was when the wind began, turned over by its age.
const Wind.place_in := fn(wind: *Wind, layer: *Layer, x: f64, z: f64) -> f64x2 {
    let turned := wind.age * f64.(layer.turnover);
    return .{
        (x - wind.carried.x * f64.(layer.carry)) * f64.(layer.frequency) + turned,
        (z - wind.carried.y * f64.(layer.carry)) * f64.(layer.frequency) - turned * TURNOVER_Z,
    };
};

/// From -1 to 1 at a point of a layer's lattice.
const lattice_value := fn(x: s64, z: s64, seed: u32) -> f32 {
    let mut mixed := (math.bits(x) *% 0x9E3779B97F4A7C15) ^ (math.bits(z) *% 0xC2B2AE3D27D4EB4F)
        ^ (u64.(seed) *% 0x165667B19E3779F9);
    mixed ^= mixed >> 33;
    mixed = mixed *% 0xFF51AFD7ED558CCD;
    mixed ^= mixed >> 33;
    return convert.round_nearest(f32, mixed >> 40) * (2.0 / 16777215.0) - 1.0;
};

const lattice_cell := fn(floor: f64) -> s64 {
    return convert.saturate(s64, math.clamp(floor, -LATTICE_FURTHEST ..= LATTICE_FURTHEST));
};

/// From -1 to 1, eased between the lattice's points, so no crease runs along its lines.
const noise := fn(at: f64x2, seed: u32) -> f32 {
    let cell := math.floor(at);
    let x := lattice_cell(cell.x);
    let z := lattice_cell(cell.y);
    let along_x := math.smoothstep(0.0 .. 1.0, convert.round_nearest(f32, at.x - cell.x));
    let along_z := math.smoothstep(0.0 .. 1.0, convert.round_nearest(f32, at.y - cell.y));
    let front := math.lerp(lattice_value(x, z, seed), lattice_value(x + 1, z, seed), along_x);
    let back := math.lerp(lattice_value(x, z + 1, seed), lattice_value(x + 1, z + 1, seed), along_x);
    return math.lerp(front, back, along_z);
};

/// How something rooted gives to the wind: a blade, a branch, a banner's pole.
pub const Sway := struct {
    /// How far the tip goes for each unit of wind speed, as a share of its height.
    amplitude: f32;
    /// Radians a second of its own swing. A whole multiple of 0.1 closes where `Wind.clock` starts over.
    frequency: f32;
    /// 0 bends freely, 1 does not move.
    stiffness: f32 = 0.0;
    /// In turns, so things side by side do not swing in step.
    phase: f32 = 0.0;
};

/// Of a sway's reach, what it leans downwind at rest and what its swing adds and takes. Together 1, so none leans
/// upwind.
pub const SWAY_LEAN: f32 = 0.55;
pub const SWAY_SWING: f32 = 0.45;

/// Radians the swing is ahead for each world unit on x and z, so a field ripples and does not pulse.
pub const SWAY_TRAVEL: f32x2 = .{ 0.35, 0.27 };

/// Of a sway's reach, how much it takes at an angle of its swing. A shader's plants and the CPU's lean alike by it.
pub const sway_share := fn(angle: f32) -> f32 {
    return SWAY_LEAN + SWAY_SWING * (0.7 * math.sin(angle) + 0.3 * math.sin(angle * 2.0 + 1.3));
};

/// Where the wind carries the tip of something rooted at a place, for each unit of its height. For the CPU: the gusts
/// under it count in `f64`, which a shader may not, R-091, so one takes `sample` at the root as a number.
pub const Air.sway := fn(air: *Air, position: f32x3, sway: Sway) -> f32x3 {
    let angle := air.wind.clock * sway.frequency + position.x * SWAY_TRAVEL.x + position.z * SWAY_TRAVEL.y
        + sway.phase * math.tau;
    let response := math.clamp(1.0 - sway.stiffness, 0.0 ..= 1.0);
    return air.sample(position) * (sway.amplitude * response * sway_share(angle));
};

// MANY READERS IN ONE PLACE

pub const NODES_MAX: u32 = 8192;
pub const COLUMNS_MAX: u32 = 256;

/// Under so many readers each samples for itself: a few dozen samples cost no more than a microsecond or two.
const READERS_LEAST: u32 = 64;

/// The swing and the sway of every layer, each read off a lattice of its own.
const SIGNALS: u64 = LAYERS.count * 2;

const GRID_NODES: u64 = 0;
const GRID: live.Kind = .{ name = "wind grid", numbers = .{ .{ name = "nodes" } } };

/// The gusts over an area, read once a tick for a crowd of readers in it: a storm's drops read four nodes each in place
/// of six noises. The shelter is read by each reader, since it changes with height.
pub const WindGrid := struct {
    /// The node at column and row 0.
    origin: f32x2 = .{ 0.0, 0.0 };
    /// Between two nodes.
    cell: f32 = 1.0;
    /// 0 while a grid would cost more than it saves; `sample` then asks the air itself.
    columns: u32 = 0;
    rows: u32 = 0;
    /// The open wind at each node, row by row.
    nodes: Slice(*mut f32x3);
    signals: Slice(*mut Signal);
    object: live.Object = .{};
};

/// What filling keeps of one signal while its rows go by.
const Signal := struct {
    /// Per column, its lattice cell counted from the first column's, and its eased place in it.
    cells: u32[COLUMNS_MAX];
    along: f32[COLUMNS_MAX];
    /// The lattice's rows under and over the grid's row, so each lattice point is computed about once.
    under: f32[COLUMNS_MAX + 2];
    over: f32[COLUMNS_MAX + 2];
};

pub const WindGrid.create := fn(
    memory: *mut arena.Arena,
    site: meta.Location = meta.caller(),
) -> Result(WindGrid, arena.OutOfMemory) {
    let nodes := memory.push_uninitialized(f32x3, u64.(NODES_MAX), site)!;
    let signals := memory.push_uninitialized(Signal, SIGNALS, site)!;
    let object := context.live.open(&GRID, "wind grid", site);
    context.live.capacity_set(object, GRID_NODES, u64.(NODES_MAX));
    return .value(.{ nodes, signals, object });
};

pub const WindGrid.destroy := fn(grid: *mut WindGrid) {
    context.live.close(grid.object);
    grid.object = .{};
};

/// Reads the gusts over the box from `low` to `high` on x and z for so many samples to come, after `Wind.advance`. The
/// nodes stand half the finest lattice cell apart, where reading between them is off by a few hundredths of the swing.
/// A box further off than ten million units is left to the air itself.
@trace("wind.fill")
pub const WindGrid.fill := fn(grid: *mut WindGrid, wind: *Wind, low: f32x2, high: f32x2, readers: u32) {
    let cell := 0.5 / LAYERS[LAYERS.count - 1].frequency;
    let columns := math.ceil(math.max(high.x - low.x, 0.0) / cell) + 1.0;
    let rows := math.ceil(math.max(high.y - low.y, 0.0) / cell) + 1.0;
    grid.origin = low;
    grid.cell = cell;
    grid.columns = 0;
    grid.rows = 0;
    // A node costs a quarter of a sample and reading the grid a tenth, so half as many readers as nodes pay for it. A
    // steady wind is its push everywhere, which the air answers as cheaply.
    let nodes_most := convert.round_nearest(f32, math.min(u64.(NODES_MAX), u64.(readers) * 2));
    let is_near := math.abs(low.x) <= GRID_FURTHEST and math.abs(low.y) <= GRID_FURTHEST
        and math.abs(high.x) <= GRID_FURTHEST and math.abs(high.y) <= GRID_FURTHEST;
    let is_small := columns <= convert.round_nearest(f32, COLUMNS_MAX) and columns * rows <= nodes_most;
    let is_worth := is_near and is_small and readers >= READERS_LEAST;
    if is_worth and wind.strength * wind.gustiness > 0.0 {
        grid.columns = convert.truncate(u32, columns);
        grid.rows = convert.truncate(u32, rows);
        grid.nodes_fill(wind);
    }
    context.live.set(grid.object, GRID_NODES, u64.(grid.columns * grid.rows));
};

/// How far a signal is read from where its layer's swing is, along x and against z.
const offset_of := fn(signal: u64) -> f64 {
    return if signal % 2 == 0 { 0.0 } else { SWIRL_OFFSET };
};

const WindGrid.nodes_fill := fn(grid: *mut WindGrid, wind: *Wind) {
    let seed := wind.lattice_seed();
    // Along x every row is alike, so each signal's cells and eased places are found once.
    let mut firsts: s64[SIGNALS] = .{};
    for signal in 0 .. SIGNALS {
        let layer := &LAYERS[signal / 2];
        let kept := &mut grid.signals[signal];
        for column in 0 .. grid.columns {
            let x := f64.(grid.origin.x + convert.round_nearest(f32, column) * grid.cell);
            let at := wind.place_in(layer, x, 0.0).x + offset_of(signal);
            let floor := math.floor(at);
            if column == 0 {
                firsts[signal] = convert.truncate(s64, floor);
            }
            kept.cells[column] = convert.exact(u32, convert.truncate(s64, floor) - firsts[signal]);
            kept.along[column] = math.smoothstep(0.0 .. 1.0, convert.round_nearest(f32, at - floor));
        }
    }
    let mut rows_kept: ?s64[SIGNALS] = .none;
    for row in 0 .. grid.rows {
        let mut gusts: f32x2[COLUMNS_MAX] = .{};
        let mut rows_now: s64[SIGNALS] = .{};
        for signal in 0 .. SIGNALS {
            let layer := &LAYERS[signal / 2];
            let layer_seed := seed +% convert.truncate(u32, signal / 2);
            let kept := &mut grid.signals[signal];
            let z := f64.(grid.origin.y + convert.round_nearest(f32, row) * grid.cell);
            let at := wind.place_in(layer, 0.0, z).y - offset_of(signal);
            let floor := math.floor(at);
            let lattice_row := convert.truncate(s64, floor);
            rows_now[signal] = lattice_row;

            // Two nodes lie at most a lattice cell apart, so there is at most one lattice column a node.
            let lattice_columns := kept.cells[grid.columns - 1] + 2;
            let row_before: ?s64 = if let .some(rows) := rows_kept { .some(rows[signal]) } else { .none };
            if row_before != .some(lattice_row) {
                let is_next := row_before == .some(lattice_row - 1);
                for at_column in 0 .. lattice_columns {
                    let x := firsts[signal] + s64.(at_column);
                    kept.under[at_column] = if is_next {
                        kept.over[at_column]
                    } else {
                        lattice_value(x, lattice_row, layer_seed)
                    };
                    kept.over[at_column] = lattice_value(x, lattice_row + 1, layer_seed);
                }
            }
            // Eased down z once a lattice column, then across x once a node.
            let along_z := math.smoothstep(0.0 .. 1.0, convert.round_nearest(f32, at - floor));
            let mut eased: f32[COLUMNS_MAX + 2] = .{};
            for at_column in 0 .. lattice_columns {
                eased[at_column] = math.lerp(kept.under[at_column], kept.over[at_column], along_z) * layer.amplitude;
            }
            for column in 0 .. grid.columns {
                let left := kept.cells[column];
                let value := math.lerp(eased[left], eased[left + 1], kept.along[column]);
                if signal % 2 == 0 {
                    gusts[column].x += value;
                } else {
                    gusts[column].y += value;
                }
            }
        }
        rows_kept = .some(rows_now);
        for column in 0 .. grid.columns {
            grid.nodes[row * grid.columns + column] = wind.composed(gusts[column]);
        }
    }
};

/// `air.sample` with the gusts read between the nodes, for the wind the grid was last filled from. Past the box it
/// answers for its edge.
pub const WindGrid.sample := fn(grid: *WindGrid, air: *Air, position: f32x3) -> f32x3 {
    if grid.columns == 0 {
        return air.sample(position);
    }
    let across := math.clamp(
        (position.x - grid.origin.x) / grid.cell,
        0.0 ..= convert.round_nearest(f32, grid.columns - 1),
    );
    let down := math.clamp((position.z - grid.origin.y) / grid.cell, 0.0 ..= convert.round_nearest(f32, grid.rows - 1));
    let left := convert.saturate(u32, across);
    let low := convert.saturate(u32, down);
    let right := math.min(left + 1, grid.columns - 1);
    let high := math.min(low + 1, grid.rows - 1);

    let along_x := across - convert.round_nearest(f32, left);
    let front := math.lerp(grid.nodes[low * grid.columns + left], grid.nodes[low * grid.columns + right], along_x);
    let back := math.lerp(grid.nodes[high * grid.columns + left], grid.nodes[high * grid.columns + right], along_x);
    return math.lerp(front, back, down - convert.round_nearest(f32, low)) * air.share(position);
};
