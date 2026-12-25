//! What the weather leaves on the ground: water and snow on each column of a grid around the viewer, on the surface the
//! sky sees there. Rain wets, stands, runs to the low spots, soaks and dries; snow lies at freezing and melts; under a
//! roof there is none. The grid is what drops, shaders and the wind's shelter read.
//!
//! ```nya
//! let mut ground := world.Ground.create(.{ relief = 0.03 }, &bodies);
//! // In a tick, on what the simulation holds:
//! ground.centre(player.position, &bodies);
//! ground.advance(&weather, &clock, wind.push(), f64.(tick.seconds), &bodies);
//! let here := ground.sample(player.position);
//! ```
//!
//! The columns are found by rays, which the 3D bodies answer: `physics3d.World` is a `world.Caster`. `OpenGround` is
//! one that hits nothing, for a scene without bodies. The ground is part of the simulation, so it goes where a tick
//! says and never where a frame's camera is. Depths are metres, and time is the sky clock's world seconds.
scope ground;

const atmosphere := scope "engine/world/atmosphere";
const convert := scope "std/convert";
const field := scope "engine/field/ground";
const lattice := scope "engine/field/lattice";
const list := scope "std/list";
const live := scope "std/live";
const math := scope "std/math";
const shown := scope "engine/shown";
const sky := scope "engine/world/sky";
const storage := scope "std/memory";

const CELLS: u32 = field.CELLS;
const CELL_COUNT: u32 = field.CELL_COUNT;

/// Water a surface holds as a film before any stands on it: what a `wetness` of 1 is.
pub const FILM: f32 = 0.0005;

/// Standing water and snow at which a cell's `puddle` and `snow` are full.
pub const PUDDLE_FULL: f32 = 0.012;
pub const SNOW_FULL: f32 = 0.06;

/// Columns traced again each tick, the whole grid in about three seconds at 60 a second, so a door that opened is
/// found.
const PROBES_PER_TICK: u32 = 24;

/// Columns whose lee is worked out again each tick, the whole grid in eight.
const LEES_PER_TICK: u32 = 512;

/// Rays down each side of a column. It is sheltered where all of them are, and its top is the highest any finds.
const RAYS_PER_SIDE: u32 = 2;
const RAYS_PER_COLUMN: u32 = RAYS_PER_SIDE * RAYS_PER_SIDE;

/// Columns traced in one call of the caster.
const BATCH: u32 = 32;

/// Bodies of open water at once.
pub const POOLS_MAX: u64 = 16;

/// Metres a second of water a full downpour lays down, 40 mm an hour, and a full snowfall carries, 4 mm an hour.
const RAIN_RATE: f32 = 0.040 / 3600.0;
const SNOW_RATE: f32 = 0.004 / 3600.0;

/// Metres of fresh snow a metre of its water lies as.
const SNOW_PER_WATER: f32 = 10.0;

/// Degrees up to which a surface keeps snow, and that full sun warms one over the air.
const SNOW_LIES_BELOW: f32 = 0.5;
const SUN_WARMTH: f32 = 4.0;

/// Metres of snow a second that melt for each degree over freezing, 4 mm of water a day, and that a metre of rain melts
/// for each.
const MELT_RATE: f32 = 0.004 * SNOW_PER_WATER / 86400.0;
const RAIN_MELT: f32 = 0.125;

/// Metres a second standing water soaks away, 15 mm an hour. A film does not.
const SOAK_RATE: f32 = 0.015 / 3600.0;

/// Metres a second that dry, still air of 20 degrees takes up, 0.3 mm an hour, and that full sun adds, 0.6 mm an hour.
const DRYING_RATE: f32 = 0.0003 / 3600.0;
const DRYING_SUN_RATE: f32 = 0.0006 / 3600.0;
const DRYING_FULL_DEGREES: f32 = 20.0;

/// How much each unit a second of wind speeds the air's share up.
const DRYING_WIND: f32 = 0.25;

/// A frozen day still dries, and a hot one twice as fast.
const DRYING_WARMTH_LEAST: f32 = 0.1;
const DRYING_WARMTH_MOST: f32 = 2.0;

/// World seconds in which water levels with a neighbour, and the most of a difference one step closes.
const FLOW_SECONDS: f32 = 20.0;
const FLOW_SHARE_MOST: f32 = 0.25;

/// Of a surface's relief, how high water stands before it runs off altogether.
const SPILL_SHARE: f32 = 0.4;

/// Of the relief, what differs from cell to cell; the rest rolls over so many cells.
const RELIEF_CELL_SHARE: f32 = 0.3;
const RELIEF_PERIOD: s32 = 3;

/// The longest step the ground ages in, and the most of them in one tick before they grow longer.
const STEP_SECONDS: f64 = 30.0;
const STEPS_MAX: u32 = 8;

/// How far over its surface a ray toward the sun starts, and the lowest sun one is cast for.
const SHADE_LIFT: f32 = 0.1;
const SUN_HEIGHT_LEAST: f32 = 0.03;

/// Cells upwind a column looks for shelter, how many of a shelter's heights its lee reaches, the most of the wind it
/// takes, and the lowest thing that makes one.
const LEE_CELLS: u32 = 12;
const LEE_REACH: f32 = 6.0;
const LEE_CALM_MOST: f32 = 0.85;
const LEE_HEIGHT_LEAST: f32 = 0.5;

/// Still air has no downwind side.
const LEE_WIND_LEAST: f32 = 0.1;

/// The height of a column no ray has found yet, under any world.
const UNTRACED: f32 = -f32.maximum;

/// From `origin` along `direction`, as far as that is long.
pub const GroundRay := struct {
    origin: f32x3;
    direction: f32x3;
};

/// What answers the rays, a shape, R-223: for each, how far along it the first hit is, 0 at its origin and 1 at its
/// end. What it does not hit it leaves alone.
pub const Caster := struct {};
pub const Caster.ground_rays_cast: fn(caster: *Self, rays: Slice(*GroundRay), shares: Slice(*mut f32));

/// A world with nothing in it: every column is level ground under the open sky.
pub const OpenGround := struct {};

pub const OpenGround.ground_rays_cast := fn(_: *OpenGround, _: Slice(*GroundRay), _: Slice(*mut f32)) {};

/// The largest a cell, the ceiling and the relief may be.
const SIZE_MOST: f32 = 1.0e6;

/// Cells from the origin to the furthest the grid begins, exact in an `f32`, and how high its middle may be. A target
/// past them counts as there.
const CELL_FURTHEST: s32 = 536870912;
const HEIGHT_MOST: f32 = 1.0e9;

/// More snow than any place holds, in metres.
const SNOW_MOST: f32 = 1000.0;

pub const GroundOptions := struct {
    /// A cell's side in world units. The grid has `field.CELLS` of them each way.
    cell_size: f32 = 1.0;
    /// Where a column lies in which no ray finds a surface.
    ground_y: f32 = 0.0;
    /// How far over and under the centre the rays reach: higher than anything that gives cover.
    ceiling: f32 = 40.0;
    /// How uneven a level surface is within a cell, which is where puddles gather. 0 is flat.
    relief: f32 = 0.03;
    /// Which unevenness.
    seed: u32 = 0;
} requires cell_size > 0.0 and cell_size <= SIZE_MOST and ceiling > 0.0 and ceiling <= SIZE_MOST and relief >= 0.0
    and relief <= SIZE_MOST and math.is_finite(ground_y);

/// Open water, a box filled up to `surface`. That is what the sky sees in its columns: what falls joins it, and nothing
/// lies on it or on the bed under it.
pub const GroundPool := struct {
    low: f32x3;
    high: f32x3;
    surface: f32;
} requires math.is_finite(low) and math.is_finite(high) and math.is_finite(surface);

/// What lies at a point.
pub const GroundSample := struct {
    /// How wet the surface is, a share.
    wetness: f32 = 0.0;
    /// Metres of water standing on it and of snow lying on it.
    puddle: f32 = 0.0;
    snow: f32 = 0.0;
    /// Of the direct sun, how much reaches it.
    sunlit: f32 = 0.0;
    /// Under a roof or inside a hill, where nothing falls and nothing lies.
    is_covered: b8 = false;
};

/// What each column of the grid has, one array a value.
const Columns := fn(T: type) -> type {
    return T[CELL_COUNT];
};

/// A plain value, large: 170 KB. It stands in the program's state, and a save or a snapshot copies it whole.
pub const Ground := struct {
    options: GroundOptions;
    /// What drops, shaders and `field.Air` read, written by every tick.
    grid: field.GroundGrid;
    /// Metres of water, film and standing, and of snow.
    water: Columns(f32) = .{};
    snow: Columns(f32) = .{};
    /// Each surface with its unevenness, by which standing water levels, and how much sun it gets.
    height: Columns(f32) = .{};
    sunlit: Columns(f32) = .{};
    is_water: Columns(b8) = .{};
    /// The same on level open ground: what a column that enters the grid starts with.
    open_water: f32 = 0.0;
    open_snow: f32 = 0.0;
    pools: list.Fixed(GroundPool, POOLS_MAX) = .{};
    /// The first cell on the world's lattice of cells, and the height the rays are cast about.
    cell_x: s32;
    cell_z: s32;
    centre_y: f32 = 0.0;
    /// Where the next tick's probes and lees begin.
    probe_next: u32 = 0;
    lee_next: u32 = 0;
    /// As of the last tick.
    toward_sun: f32x3 = .{ 0.0, 0.0, 0.0 };
    /// Since it was made, one traced again counted again.
    columns_traced: u64 = 0;
} requires grid.cell_size == options.cell_size and is_cell(cell_x) and is_cell(cell_z)
    and math.abs(centre_y) <= HEIGHT_MOST and probe_next < CELL_COUNT and lee_next < CELL_COUNT
    and math.is_finite(toward_sun) and open_water >= 0.0 and open_water <= FILM and open_snow >= 0.0
    and open_snow <= SNOW_MOST;

const is_cell := fn(cell: s32) -> b8 {
    return cell >= -CELL_FURTHEST and cell <= CELL_FURTHEST;
};

const COLUMNS_TRACED: u64 = 0;
const OPEN_WETNESS: u64 = 1;
const OPEN_SNOW: u64 = 2;
const POOLS: u64 = 3;

pub const Ground.KIND: live.Kind = .{
    name = "ground",
    numbers = .{
        .{ name = "columns traced" },
        .{ name = "open ground's wetness, thousandths" },
        .{ name = "snow on open ground, thousandths of a metre" },
        .{ name = "bodies of open water" },
    },
};

/// Writes the ground's numbers into its entry on `context.live`. `app.run` does it for a ground in the program's state.
/// Whoever holds one elsewhere opens the object once, calls this on the same thread after a frame's last change and
/// after a load, and closes the object where the ground ends. The object stands beside the ground, never in what a save
/// or a snapshot copies.
///
/// ```nya
/// let object := context.live.open(&world.Ground.KIND, "ground");
/// ```
pub const Ground.show := fn(ground: *Ground, object: live.Object) {
    let open := ground.sample_open();
    context.live.set(object, COLUMNS_TRACED, ground.columns_traced);
    context.live.set(object, OPEN_WETNESS, shown.thousandths(open.wetness));
    context.live.set(object, OPEN_SNOW, shown.thousandths(open.snow));
    context.live.set(object, POOLS, ground.pools.view().count);
};

/// Dry and centred on the origin, its columns traced.
pub const Ground.create := fn(options: GroundOptions, caster: *$C) -> Ground
requires C: Caster
{
    let half := convert.exact(s32, CELLS / 2);
    let mut ground: Ground = .{ options, grid = .{ cell_size = options.cell_size }, cell_x = -half, cell_z = -half };
    ground.all_forget();
    ground.unknown_trace(caster);
    ground.publish();
    return ground;
};

const Ground.all_forget := fn(ground: *mut Ground) {
    for cell in 0 .. CELL_COUNT {
        ground.height[cell] = UNTRACED;
    }
};

/// Moves the grid around a place, by whole cells. Columns that stay keep what lies on them; those that enter are traced
/// and start with what lies on open ground. Once a tick, on a place the simulation holds: a camera moves by frames, and
/// no two runs have the same. A target that is no place leaves the grid where it is.
pub const Ground.centre := fn(ground: *mut Ground, target: f32x3, caster: *$C)
requires C: Caster
{
    if not math.is_finite(target) {
        return;
    }
    let cell_x := cell_first(target.x, ground.options.cell_size);
    let cell_z := cell_first(target.z, ground.options.cell_size);
    // The next tick's probes take the new height up by themselves.
    ground.centre_y = math.clamp(target.y, -HEIGHT_MOST ..= HEIGHT_MOST);
    let shift: Shift = .{ x = cell_x - ground.cell_x, z = cell_z - ground.cell_z };
    if shift.x == 0 and shift.z == 0 {
        return;
    }
    shift.move(&mut ground.water, ground.open_water);
    shift.move(&mut ground.snow, ground.open_snow);
    shift.move(&mut ground.sunlit, 1.0);
    shift.move(&mut ground.height, UNTRACED);
    shift.move(&mut ground.is_water, false);
    shift.move(&mut ground.grid.cells, .{});
    // In the open until the tick works its lee out.
    shift.move(&mut ground.grid.lees, .{});
    ground.cell_x = cell_x;
    ground.cell_z = cell_z;
    ground.unknown_trace(caster);
    ground.publish();
};

/// Where the grid begins along one axis to have a place in its middle.
const cell_first := fn(place: f32, cell_size: f32) -> s32 {
    let most := convert.round_nearest(f32, CELL_FURTHEST - convert.exact(s32, CELLS));
    let middle := convert.truncate(s32, math.clamp(math.floor(place / cell_size), -most ..= most));
    return middle - convert.exact(s32, CELLS / 2);
};

const Shift := struct {
    x: s32;
    z: s32;
};

/// Moves the values the grid keeps by `shift` cells, where each stays, and sets the cells that enter. A row is moved in
/// one piece, and rows go in the order that reads each before it is written, so no copy of the whole is made.
const Shift.move := fn(shift: *Shift, values: *mut $T[CELL_COUNT], entering: T) {
    let side := convert.exact(s32, CELLS);
    let width := u64.(CELLS);
    let cells: Slice(*mut T) = (*values)[..];
    let overlap := side - math.abs(shift.x);
    let from_x := convert.exact(u64, math.max(shift.x, 0));
    let to_x := convert.exact(u64, math.max(-shift.x, 0));
    for step in 0 .. side {
        // A row reads one at `shift.z` on, so it is written before that one is read when `shift.z` is not up.
        let z := if shift.z >= 0 { step } else { side - 1 - step };
        let from_z := z + shift.z;
        let row := convert.exact(u64, z) * width;
        if from_z < 0 or from_z >= side or overlap <= 0 {
            storage.fill(cells[row .. row + width], entering);
            continue;
        }
        let from := convert.exact(u64, from_z) * width + from_x;
        let kept := convert.exact(u64, overlap);
        storage.move(cells, from .. from + kept, row + to_x);
        if shift.x > 0 {
            storage.fill(cells[row + kept .. row + width], entering);
        } else if shift.x < 0 {
            storage.fill(cells[row .. row + to_x], entering);
        }
    }
};

/// Names the open water there is. The columns under a pool that changed are traced again, so calling it each tick costs
/// nothing while the water is as it was, and no more than those columns while one rises or falls.
pub const Ground.pools_set := fn(ground: *mut Ground, pools: Slice(*GroundPool), caster: *$C)
requires C: Caster and pools.count <= POOLS_MAX
{
    let mut is_same := pools.count == ground.pools.view().count;
    for index in 0 .. pools.count {
        is_same = is_same and pools[index] == ground.pools.view()[index];
    }
    if is_same {
        return;
    }
    // Where water was is ground now, and where it is the ground lies under it.
    ground.pools_forget(pools);
    ground.pools.clear();
    for pool in pools {
        _ = ground.pools.push(*pool);
    }
    ground.unknown_trace(caster);
};

/// Marks the columns under every pool that differs from the one before at its place in the list, in the old state of it
/// and the new, as not traced.
const Ground.pools_forget := fn(ground: *mut Ground, pools: Slice(*GroundPool)) {
    let before_count := ground.pools.view().count;
    for index in 0 .. math.max(before_count, pools.count) {
        let is_before := index < before_count;
        let is_after := index < pools.count;
        if is_before and is_after and ground.pools.view()[index] == pools[index] {
            continue;
        }
        if is_before {
            let pool := ground.pools.view()[index];
            ground.footprint_forget(pool);
        }
        if is_after {
            ground.footprint_forget(pools[index]);
        }
    }
};

/// Marks the columns a pool's box lies over as not traced.
const Ground.footprint_forget := fn(ground: *mut Ground, pool: GroundPool) {
    for cell in 0 .. CELL_COUNT {
        let column := ground.column(cell);
        let is_over := column.x >= pool.low.x and column.x < pool.high.x and column.y >= pool.low.z
            and column.y < pool.high.z;
        if is_over {
            ground.height[cell] = UNTRACED;
        }
    }
};

/// Ages the ground by seconds of play: what falls lands, snow melts, water runs, soaks and dries in a wind of `wind`.
@trace("ground.advance")
pub const Ground.advance := fn(
    ground: *mut Ground,
    air: *atmosphere.Atmosphere,
    clock: *sky.SkyClock,
    wind: f32x3,
    seconds: f64,
    caster: *$C,
)
requires C: Caster and math.is_finite(seconds) and seconds >= 0.0
{
    if seconds == 0.0 {
        return;
    }
    ground.toward_sun = clock.sun_direction();
    let mut cells: u32[PROBES_PER_TICK] = .{};
    for index in 0 .. PROBES_PER_TICK {
        cells[index] = (ground.probe_next + index) % CELL_COUNT;
    }
    ground.trace(cells[..], caster);
    ground.probe_next = (ground.probe_next + PROBES_PER_TICK) % CELL_COUNT;

    // Behind the mean wind and not the gust at one place, so no lee flickers as a gust goes by.
    ground.lees_step(air.wind_velocity());

    let world_seconds := clock.world_seconds(seconds);
    let steps := math.clamp(math.ceil(world_seconds / STEP_SECONDS), 1.0 ..= f64.(STEPS_MAX));
    let step := Step.of(air, clock, wind, convert.round_nearest(f32, world_seconds / steps));
    for _ in 0 .. convert.truncate(u32, steps) {
        ground.step(&step);
    }
    ground.publish();
};

/// The middle of a column on x and z.
const Ground.column := fn(ground: *Ground, cell: u32) -> f32x2 {
    let x := convert.round_nearest(f32, ground.cell_x + convert.exact(s32, cell % CELLS));
    let z := convert.round_nearest(f32, ground.cell_z + convert.exact(s32, cell / CELLS));
    return (f32x2.{ x, z } + 0.5) * ground.options.cell_size;
};

const Ground.unknown_trace := fn(ground: *mut Ground, caster: *$C)
requires C: Caster
{
    let mut cells: u32[BATCH] = .{};
    let mut count: u32 = 0;
    for cell in 0 .. CELL_COUNT {
        if ground.height[cell] != UNTRACED {
            continue;
        }
        cells[count] = cell;
        count += 1;
        if count == BATCH {
            ground.trace(cells[..], caster);
            count = 0;
        }
    }
    ground.trace(cells[0 .. count], caster);
};

/// Finds the surface of each column and whether the sun reaches it. A column shelters only what is under the lowest
/// surface its rays find, so the ground beside a wall stays open. Its top is the highest.
const Ground.trace := fn(ground: *mut Ground, cells: Slice(*u32), caster: *$C)
requires C: Caster and cells.count <= BATCH
{
    let options := &ground.options;
    let reach := options.ceiling * 2.0;
    let top := ground.centre_y + options.ceiling;
    let side := options.cell_size / convert.round_nearest(f32, RAYS_PER_SIDE);

    let mut rays: GroundRay[BATCH * RAYS_PER_COLUMN] = .{};
    let mut shares: f32[BATCH * RAYS_PER_COLUMN] = .{};
    for index in 0 .. cells.count * RAYS_PER_COLUMN {
        // Down the middles of the column's quarters, so none runs down a wall that stands on a cell's edge.
        let ray := index % RAYS_PER_COLUMN;
        let within: f32x2 = .{
            convert.round_nearest(f32, ray % RAYS_PER_SIDE),
            convert.round_nearest(f32, ray / RAYS_PER_SIDE),
        };
        let aside := (within + 0.5) * side - options.cell_size * 0.5;
        let place := ground.column(cells[index / RAYS_PER_COLUMN]) + aside;
        rays[index] = .{ origin = .{ place.x, top, place.y }, direction = .{ 0.0, -reach, 0.0 } };
        shares[index] = 1.0;
    }
    let ray_count := cells.count * RAYS_PER_COLUMN;
    caster.ground_rays_cast(rays[0 .. ray_count], shares[0 .. ray_count]);

    let mut shade_rays: GroundRay[BATCH] = .{};
    let mut shade: f32[BATCH] = .{};
    for index in 0 .. cells.count {
        let mut cover := f32.maximum;
        let mut highest := -f32.maximum;
        for ray in 0 .. RAYS_PER_COLUMN {
            let share := shares[index * RAYS_PER_COLUMN + ray];
            let hit := if share < 1.0 { top - math.max(share, 0.0) * reach } else { options.ground_y };
            cover = math.min(cover, hit);
            highest = math.max(highest, hit);
        }
        let cell := cells[index];
        let column := ground.column(cell);
        // Open water over the bed the rays found: its surface is what the sky sees, and it has no low spots.
        let mut is_water := false;
        for pool in ground.pools.view() {
            let is_over := column.x >= pool.low.x and column.x < pool.high.x and column.y >= pool.low.z
                and column.y < pool.high.z;
            let surface := math.min(pool.surface, pool.high.y);
            if is_over and surface > cover and cover >= pool.low.y {
                cover = surface;
                highest = math.max(highest, surface);
                is_water = true;
            }
        }
        let rise := math.clamp(math.ceil((highest - cover) / field.RISE_STEP), 0.0 ..= 255.0);
        ground.is_water[cell] = is_water;
        ground.grid.cells[cell].cover_y = cover;
        ground.grid.cells[cell].rise = convert.saturate(u8, rise);
        ground.height[cell] = if is_water { cover } else { cover + ground.relief_at(cell) };

        let origin: f32x3 = .{ column.x, cover + SHADE_LIFT, column.y };
        shade_rays[index] = .{ origin, direction = ground.toward_sun * reach };
        shade[index] = 1.0;
    }
    // A sun that is down shades nothing here: the tick takes the daylight off every column alike.
    if ground.toward_sun.y > SUN_HEIGHT_LEAST {
        caster.ground_rays_cast(shade_rays[0 .. cells.count], shade[0 .. cells.count]);
    }
    for index in 0 .. cells.count {
        ground.sunlit[cells[index]] = if shade[index] < 1.0 { 0.0 } else { 1.0 };
    }
    ground.columns_traced = ground.columns_traced +% cells.count;
};

/// How far over its lowest a column's surface stands, the same wherever the grid is.
const Ground.relief_at := fn(ground: *Ground, cell: u32) -> f32 {
    let seed := ground.options.seed;
    let x := ground.cell_x + convert.exact(s32, cell % CELLS);
    let z := ground.cell_z + convert.exact(s32, cell / CELLS);
    let column := math.div_floor(x, RELIEF_PERIOD);
    let row := math.div_floor(z, RELIEF_PERIOD);
    let along_x := math.smoothstep(
        0.0 .. 1.0,
        convert.round_nearest(f32, x) / convert.round_nearest(f32, RELIEF_PERIOD) - convert.round_nearest(f32, column),
    );
    let along_z := math.smoothstep(
        0.0 .. 1.0,
        convert.round_nearest(f32, z) / convert.round_nearest(f32, RELIEF_PERIOD) - convert.round_nearest(f32, row),
    );
    let front := math.lerp(lattice.value(column, row, seed), lattice.value(column + 1, row, seed), along_x);
    let back := math.lerp(lattice.value(column, row + 1, seed), lattice.value(column + 1, row + 1, seed), along_x);
    let rolling := math.lerp(front, back, along_z);
    let mixed := math.lerp(rolling, lattice.value(x, z, seed +% 1), RELIEF_CELL_SHARE);
    return ground.options.relief * math.clamp(mixed * 0.5 + 0.5, 0.0 ..= 1.0);
};

/// Looks upwind of each of this tick's columns for the shelter that takes most of its wind.
const Ground.lees_step := fn(ground: *mut Ground, wind: f32x3) {
    let level: f32x2 = .{ wind.x, wind.z };
    let is_blowing := math.length(level) >= LEE_WIND_LEAST;
    let toward: f32x2 = if is_blowing { math.normalize(level) } else { .{ 0.0, 0.0 } };
    for index in 0 .. LEES_PER_TICK {
        let cell := (ground.lee_next + index) % CELL_COUNT;
        ground.grid.lees[cell] = if is_blowing { ground.lee_of(cell, toward) } else { .{} };
    }
    ground.lee_next = (ground.lee_next + LEES_PER_TICK) % CELL_COUNT;
};

const Ground.lee_of := fn(ground: *Ground, cell: u32, toward: f32x2) -> field.GroundLee {
    let base := ground.grid.cells[cell].cover_y;
    let middle := f32x2.{ convert.round_nearest(f32, cell % CELLS), convert.round_nearest(f32, cell / CELLS) } + 0.5;
    let mut calm: f32 = 0.0;
    let mut top_highest := -f32.maximum;
    for step in 1 ..= LEE_CELLS {
        let upwind := math.floor(middle - toward * convert.round_nearest(f32, step));
        let side := convert.round_nearest(f32, CELLS);
        let is_on_grid := upwind.x >= 0.0 and upwind.x < side and upwind.y >= 0.0 and upwind.y < side;
        if not is_on_grid {
            break;
        }
        let shelter := &ground.grid.cells[convert.truncate(u32, upwind.y) * CELLS + convert.truncate(u32, upwind.x)];
        let top := shelter.cover_y + f32.(shelter.rise) * field.RISE_STEP;
        let height := top - base;
        if height < LEE_HEIGHT_LEAST {
            continue;
        }
        // Full right behind the shelter, gone `LEE_REACH` of its heights downwind.
        let far := convert.round_nearest(f32, step) * ground.options.cell_size / (LEE_REACH * height);
        let here := (1.0 - far) * LEE_CALM_MOST;
        if here > 0.0 {
            calm = math.max(calm, here);
            top_highest = math.max(top_highest, top);
        }
    }
    return if calm > 0.0 { .{ top_y = top_highest, calm } } else { .{} };
};

/// What the weather lays down and takes off everywhere in one step. Water and snow are in metres.
const Step := struct {
    seconds: f32;
    rain: f32;
    /// As water.
    snow: f32;
    /// Off any wet surface, and what full sun adds.
    drying: f32;
    drying_sun: f32;
    /// Degrees full sun warms a surface by, and the air's.
    sun_warmth: f32;
    temperature: f32;
    soaking: f32;
    /// Of a difference in level, what flowing closes.
    flow_share: f32;
};

const Step.of := fn(air: *atmosphere.Atmosphere, clock: *sky.SkyClock, wind: f32x3, seconds: f32) -> Step {
    let snow_share := air.snow_share();
    let sun := clock.daylight() * air.sunlight();
    let warmth := math.clamp(air.temperature / DRYING_FULL_DEGREES, DRYING_WARMTH_LEAST ..= DRYING_WARMTH_MOST);
    let blown := 1.0 + math.length(wind) * DRYING_WIND;
    let dryness := 1.0 - math.clamp(air.humidity, 0.0 ..= 1.0);
    return .{
        seconds,
        rain = air.precipitation * (1.0 - snow_share) * RAIN_RATE * seconds,
        snow = air.precipitation * snow_share * SNOW_RATE * seconds,
        drying = DRYING_RATE * dryness * warmth * blown * seconds,
        drying_sun = DRYING_SUN_RATE * sun * seconds,
        sun_warmth = SUN_WARMTH * sun,
        temperature = air.temperature,
        soaking = SOAK_RATE * seconds,
        flow_share = math.min(seconds / FLOW_SECONDS, FLOW_SHARE_MOST),
    };
};

/// From 0 to `most`, and 0 where either is a NaN, so that a damaged save dries up instead of spreading.
const depth_within := fn(depth: f32, most: f32) -> f32 {
    if depth > 0.0 and most > 0.0 {
        return math.min(depth, most);
    }
    return 0.0;
};

/// One surface through one step, without its neighbours. It holds `room` metres of standing water before that runs off.
const Step.apply := fn(step: *Step, sunlit: f32, room: f32, water: *mut f32, snow: *mut f32) {
    let temperature := step.temperature + step.sun_warmth * sunlit;
    let mut wet := *water + step.rain;
    let mut lying := *snow;
    // Snow lies on a surface at freezing and melts as it lands on a warmer one.
    if temperature <= SNOW_LIES_BELOW {
        lying += step.snow * SNOW_PER_WATER;
    } else {
        wet += step.snow;
    }
    if lying > 0.0 and (temperature > 0.0 or step.rain > 0.0) {
        let by_warmth := MELT_RATE * math.max(temperature, 0.0) * step.seconds;
        let by_rain := step.rain * math.max(step.temperature, 0.0) * RAIN_MELT;
        let melted := math.min(lying, by_warmth + by_rain);
        lying -= melted;
        wet += melted / SNOW_PER_WATER;
    }
    // Snow keeps the air off what is under it.
    if lying <= 0.0 {
        wet -= step.drying + step.drying_sun * sunlit;
    }
    if wet > FILM {
        wet = math.max(wet - step.soaking, FILM);
    }
    *water = depth_within(wet, FILM + room);
    *snow = depth_within(lying, SNOW_MOST);
};

const Ground.step := fn(ground: *mut Ground, step: *Step) {
    let spill := ground.options.relief * SPILL_SHARE;
    for cell in 0 .. CELL_COUNT {
        // A low spot lies further under the level at which water runs off, and so holds more.
        let room := math.max(ground.grid.cells[cell].cover_y + spill - ground.height[cell], 0.0);
        step.apply(ground.sunlit[cell], room, &mut ground.water[cell], &mut ground.snow[cell]);
    }
    ground.flow(step.flow_share);
    // Open water takes what fell on it and ran into it, and shows none of it.
    for cell in 0 .. CELL_COUNT {
        if ground.is_water[cell] {
            ground.water[cell] = 0.0;
            ground.snow[cell] = 0.0;
        }
    }
    step.apply(1.0, 0.0, &mut ground.open_water, &mut ground.open_snow);
};

/// How high standing water reaches in a column.
const Ground.level := fn(ground: *Ground, cell: u32) -> f32 {
    return ground.height[cell] + math.max(ground.water[cell] - FILM, 0.0);
};

/// Standing water runs toward lower neighbours, a share of each difference and never more than there is. All of it is
/// worked out before any is moved, so the order of the cells shows nowhere. What a surface at the grid's edge cannot
/// hold runs off by its spill level: nothing crosses the edge.
const Ground.flow := fn(ground: *mut Ground, share: f32) {
    let mut moved: Columns(f32) = .{};
    for cell in 0 .. CELL_COUNT {
        let standing := ground.water[cell] - FILM;
        if standing <= 0.0 {
            continue;
        }
        let level := ground.height[cell] + standing;
        let x := cell % CELLS;
        let z := cell / CELLS;
        let neighbours: (?u32)[4] = .{
            if x + 1 < CELLS { .some(cell + 1) } else { .none },
            if x > 0 { .some(cell - 1) } else { .none },
            if z + 1 < CELLS { .some(cell + CELLS) } else { .none },
            if z > 0 { .some(cell - CELLS) } else { .none },
        };
        let mut wanted: f32[4] = .{};
        let mut total: f32 = 0.0;
        for index in 0 .. neighbours.count {
            if let .some(neighbour) := neighbours[index] {
                // Half the difference levels the two, and a step takes a share of that, so four neighbours cannot take
                // too much.
                wanted[index] = math.max(level - ground.level(neighbour), 0.0) * 0.5 * share;
                total += wanted[index];
            }
        }
        if total <= 0.0 {
            continue;
        }
        let scale := math.min(1.0, standing / total);
        for index in 0 .. neighbours.count {
            if let .some(neighbour) := neighbours[index] {
                moved[cell] -= wanted[index] * scale;
                moved[neighbour] += wanted[index] * scale;
            }
        }
    }
    for cell in 0 .. CELL_COUNT {
        ground.water[cell] = depth_within(ground.water[cell] + moved[cell], f32.maximum);
    }
};

/// A depth as a cell of the grid holds it: a share of `full` in 255 steps.
const share_of := fn(depth: f32, full: f32) -> u8 {
    return convert.saturate(u8, math.round(depth / full * 255.0));
};

/// Writes what lies on each column into the grid that is read.
const Ground.publish := fn(ground: *mut Ground) {
    ground.grid.origin = f32x2.{
        convert.round_nearest(f32, ground.cell_x),
        convert.round_nearest(f32, ground.cell_z),
    } * ground.options.cell_size;
    for cell in 0 .. CELL_COUNT {
        let written := &mut ground.grid.cells[cell];
        written.wetness = share_of(ground.water[cell], FILM);
        written.puddle = share_of(ground.water[cell] - FILM, PUDDLE_FULL);
        written.snow = share_of(ground.snow[cell], SNOW_FULL);
    }
};

/// What lies at a point on its column's surface. Off the grid, what lies on open ground.
pub const Ground.sample := fn(ground: *Ground, position: f32x3) -> GroundSample {
    let .some(cell) := ground.grid.cell_index(position.x, position.z) else {
        return ground.sample_open();
    };
    if ground.grid.is_covered(position) {
        return .{ is_covered = true };
    }
    return .{
        wetness = math.clamp(ground.water[cell] / FILM, 0.0 ..= 1.0),
        puddle = math.max(ground.water[cell] - FILM, 0.0),
        snow = ground.snow[cell],
        sunlit = ground.sunlit[cell],
    };
};

/// What lies on level open ground, for a 2D scene or a sound that has no place.
pub const Ground.sample_open := fn(ground: *Ground) -> GroundSample {
    return .{ wetness = math.clamp(ground.open_water / FILM, 0.0 ..= 1.0), snow = ground.open_snow, sunlit = 1.0 };
};
