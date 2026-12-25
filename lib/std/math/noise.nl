//! Noise: values that vary smoothly over a line, a plane or a space, the same ones for the same seed, and points
//! scattered evenly at random. `math.noise` names it. Every position is an `f32`, an `f32x2` or an `f32x3`, in lattice
//! cells, so scale the position to choose the size of what you see. Perlin's noise is 0 at every whole position.
//!
//! ```nya
//! let mut terrain_random := context.random.child("terrain");
//! let terrain := noise.create(&mut terrain_random);
//! let height := terrain.fractal(position * 0.005, .{ count = 6 });
//! let rock := terrain.cells(position * 0.05);
//! ```
//!
//! A seed gives the same world on every target, R-042: the arithmetic is IEEE's, and what `scatter` takes besides,
//! `math.sin`, `math.cos` and `math.sqrt`, is this library's own.
scope noise;

const .{ arena, convert, io, math, random, text } := scope "std";
const error := scope "std/error";
const storage := scope "std/memory";

/// How many lattice cells pass before the noise repeats along an axis.
pub const PERIOD: u32 = 256;

/// Cells either way of the position's own that a feature point is looked for in. The nearest is under two cells off.
const CELL_REACH: s32 = 2;

/// The offsets of those cells along an axis, the position's own first and then by their distance, so that the nearest
/// feature points are found first. Of `-CELL_REACH ..= CELL_REACH`, which is why it holds five.
const CELL_ORDER: s32[5] = .{ 0, -1, 1, -2, 2 };
const CELL_ORDER_COUNT: u64 = 5;

/// Mixed into the seed for the second and the third coordinate of a feature point, so the three do not follow another.
const CELL_SALT_Y: u32 = 0x9E3779B9;
const CELL_SALT_Z: u32 = 0x7F4A7C15;

/// 64 MiB of scratch memory at four bytes a cell.
const SCATTER_CELLS_MAX: u64 = 1 << 24;

/// The middles of a cube's twelve edges, four of them twice so a hash's low bits choose one.
const GRADIENTS: f32x3[16] = .{
    .{ 1.0, 1.0, 0.0 },
    .{ -1.0, 1.0, 0.0 },
    .{ 1.0, -1.0, 0.0 },
    .{ -1.0, -1.0, 0.0 },
    .{ 1.0, 0.0, 1.0 },
    .{ -1.0, 0.0, 1.0 },
    .{ 1.0, 0.0, -1.0 },
    .{ -1.0, 0.0, -1.0 },
    .{ 0.0, 1.0, 1.0 },
    .{ 0.0, -1.0, 1.0 },
    .{ 0.0, 1.0, -1.0 },
    .{ 0.0, -1.0, -1.0 },
    .{ 1.0, 1.0, 0.0 },
    .{ 0.0, -1.0, 1.0 },
    .{ -1.0, 1.0, 0.0 },
    .{ 0.0, -1.0, -1.0 },
};

/// A shuffled table, all that tells one noise from another.
pub const Noise := struct {
    /// Every byte once.
    order: u8[PERIOD];
};

/// Takes one shuffle of 256 from the generator.
pub const create := fn(generator: *mut random.Generator) -> Noise {
    let mut order: u8[PERIOD] = .{};
    for index in 0 .. PERIOD {
        order[index] = convert.exact(u8, index);
    }
    generator.shuffle(order[..]);
    return .{ order };
};

/// `noise 5e1f03a7`, the seed of its cells: enough to tell two apart. The table itself is the field `order`.
pub const Noise.format := fn(noise: *Noise, out: *mut io.Writer, options: text.Options) -> Result(void, error.Error) {
    _ = options;
    out.write(f"noise {noise.seed():0>8x}")!;
};

const Noise.seed := fn(noise: *Noise) -> u32 {
    let mut seed: u32 = 0;
    for index in u32.(0) .. 4 {
        seed |= u32.(noise.order[index]) << (index * 8);
    }
    return seed;
};

/// The table at `index`, which wraps.
const Noise.at := fn(noise: *Noise, index: u32) -> u32 {
    return noise.order[index % PERIOD];
};

// PERLIN

/// Perlin's improved noise, in about -1 to 1. It repeats every `PERIOD` cells, and a NaN gives a NaN.
pub const Noise.perlin := fn(noise: *Noise, position: f32) -> f32 {
    let cell := lattice(position, PERIOD);
    let left := position - math.floor(position);
    let at_start := slope_along(noise.at(cell), left);
    let at_end := slope_along(noise.at(cell + 1), left - 1.0);
    return math.lerp(at_start, at_end, fade(left));
};

pub const Noise.perlin := fn(noise: *Noise, position: f32x2) -> f32 {
    return noise.perlin_periodic(position, PERIOD, PERIOD);
};

/// `perlin` that repeats every `period_x` cells along x and `period_y` along y, so a picture that many cells wide tiles
/// without a seam.
pub const Noise.perlin_periodic := fn(noise: *Noise, position: f32x2, period_x: u32, period_y: u32) -> f32
requires period_x >= 1 and period_x <= PERIOD and period_y >= 1 and period_y <= PERIOD
{
    // The corners wrap before they are hashed, so both sides of the seam have the same gradients.
    let left := lattice(position.x, period_x);
    let low := lattice(position.y, period_y);
    let right := (left + 1) % period_x;
    let high := (low + 1) % period_y;
    let x := position.x - math.floor(position.x);
    let y := position.y - math.floor(position.y);

    let along_left := noise.at(left);
    let along_right := noise.at(right);
    let at_low := math.lerp(
        slope_along(noise.at(along_left + low), .{ x, y }),
        slope_along(noise.at(along_right + low), .{ x - 1.0, y }),
        fade(x),
    );
    let at_high := math.lerp(
        slope_along(noise.at(along_left + high), .{ x, y - 1.0 }),
        slope_along(noise.at(along_right + high), .{ x - 1.0, y - 1.0 }),
        fade(x),
    );
    return math.lerp(at_low, at_high, fade(y));
};

/// The value alone, which `perlin_with_gradient` also makes but with all that a curl noise reads besides: what `fractal`,
/// `ridged` and `turbulence` over a position in 3D call once for each octave.
pub const Noise.perlin := fn(noise: *Noise, position: f32x3) -> f32 {
    let start: f32x3 = .{ math.floor(position.x), math.floor(position.y), math.floor(position.z) };
    let within := position - start;
    let share: f32x3 = .{ fade(within.x), fade(within.y), fade(within.z) };
    let hashes := corner_hashes(
        noise,
        lattice_of_floor(start.x, PERIOD),
        lattice_of_floor(start.y, PERIOD),
        lattice_of_floor(start.z, PERIOD),
    );
    let mut values: f32[8] = .{};
    for corner in u32.(0) .. 8 {
        let corner_at: f32x3 = .{
            convert.exact(f32, corner & 1),
            convert.exact(f32, (corner >> 1) & 1),
            convert.exact(f32, corner >> 2),
        };
        values[corner] = math.dot(GRADIENTS[hashes[corner] % 16], within - corner_at);
    }
    return math.lerp(
        blend(.{ values[0], values[1], values[2], values[3] }, share.x, share.y),
        blend(.{ values[4], values[5], values[6], values[7] }, share.x, share.y),
        share.z,
    );
};

/// The value and how fast it changes along each axis: exact, where the difference of two samples loses its digits far
/// from the origin. What a curl noise is made from.
pub const Noise.perlin_with_gradient := fn(noise: *Noise, position: f32x3) -> struct { value: f32; gradient: f32x3; } {
    let start: f32x3 = .{ math.floor(position.x), math.floor(position.y), math.floor(position.z) };
    let within := position - start;
    let share: f32x3 = .{ fade(within.x), fade(within.y), fade(within.z) };
    let share_slope: f32x3 = .{ fade_slope(within.x), fade_slope(within.y), fade_slope(within.z) };
    let hashes := corner_hashes(
        noise,
        lattice_of_floor(start.x, PERIOD),
        lattice_of_floor(start.y, PERIOD),
        lattice_of_floor(start.z, PERIOD),
    );

    // The corner's place is x in bit 0, y in bit 1 and z in bit 2.
    let mut values: f32[8] = .{};
    let mut gradients: f32x3[8] = .{};
    for corner in u32.(0) .. 8 {
        let corner_at: f32x3 = .{
            convert.exact(f32, corner & 1),
            convert.exact(f32, (corner >> 1) & 1),
            convert.exact(f32, corner >> 2),
        };
        gradients[corner] = GRADIENTS[hashes[corner] % 16];
        values[corner] = math.dot(gradients[corner], within - corner_at);
    }

    // The product rule over the blend: the corners' gradients blend as their values do, and to them comes each axis'
    // slope of the fade times the step from one side to the other.
    let across: f32x3 = .{
        blend(
            .{ values[1] - values[0], values[3] - values[2], values[5] - values[4], values[7] - values[6] },
            share.y,
            share.z,
        ),
        blend(
            .{ values[2] - values[0], values[3] - values[1], values[6] - values[4], values[7] - values[5] },
            share.x,
            share.z,
        ),
        blend(
            .{ values[4] - values[0], values[5] - values[1], values[6] - values[2], values[7] - values[3] },
            share.x,
            share.y,
        ),
    };
    let blended := math.lerp(
        blend(.{ gradients[0], gradients[1], gradients[2], gradients[3] }, share.x, share.y),
        blend(.{ gradients[4], gradients[5], gradients[6], gradients[7] }, share.x, share.y),
        share.z,
    );
    let value := math.lerp(
        blend(.{ values[0], values[1], values[2], values[3] }, share.x, share.y),
        blend(.{ values[4], values[5], values[6], values[7] }, share.x, share.y),
        share.z,
    );
    return .{ value, gradient = blended + share_slope * across };
};

/// Between four corners, the first axis running fastest.
const blend := fn(corners: $T[4], first: f32, second: f32) -> T {
    return math.lerp(math.lerp(corners[0], corners[1], first), math.lerp(corners[2], corners[3], first), second);
};

/// The hash of each corner of a cell, the corner's place being x in bit 0, y in bit 1 and z in bit 2. The table is read
/// 2 + 4 + 8 times, each lookup that corners share made once.
const corner_hashes := fn(noise: *Noise, cell_x: u32, cell_y: u32, cell_z: u32) -> u32[8] {
    let mut hashes: u32[8] = .{};
    for x in u32.(0) .. 2 {
        let along_x := noise.at(cell_x + x);
        for y in u32.(0) .. 2 {
            let along_y := noise.at(along_x + cell_y + y);
            for z in u32.(0) .. 2 {
                hashes[x + y * 2 + z * 4] = noise.at(along_y + cell_z + z);
            }
        }
    }
    return hashes;
};

/// The lattice cell a coordinate lies in, wrapped into `0 .. period`, below zero too.
const lattice := fn(coordinate: f32, period: u32) -> u32 {
    return lattice_of_floor(math.floor(coordinate), period);
};

/// `lattice` of a coordinate whose floor is known. `PERIOD` is a power of two, so wrapping into it keeps the low bits.
const lattice_of_floor := fn(floor: f32, period: u32) -> u32 {
    let cell := convert.saturate(s64, floor);
    if period == PERIOD {
        return convert.truncate(u32, cell) & (PERIOD - 1);
    }
    return convert.exact(u32, math.rem_floor(cell, s64.(period)));
};

/// Perlin's fade, flat to the second derivative at both ends, so no cell's edge shows.
const fade := fn(t: f32) -> f32 {
    return t * t * t * (t * (t * 6.0 - 15.0) + 10.0);
};

const fade_slope := fn(t: f32) -> f32 {
    return 30.0 * t * t * (t - 1.0) * (t - 1.0);
};

/// The offset from a corner along the direction the corner's hash chose.
const slope_along := fn(hash: u32, offset: f32) -> f32 {
    return if (hash & 1) == 1 { offset } else { -offset };
};

const slope_along := fn(hash: u32, offset: f32x2) -> f32 {
    let x := if (hash & 1) == 1 { -offset.x } else { offset.x };
    let y := if (hash & 2) == 2 { -offset.y } else { offset.y };
    return x + y;
};

// OCTAVES

/// Layers of one noise, each finer and fainter than the one before.
pub const Octaves := struct {
    count: u32 = 4;
    /// How much finer each layer is.
    lacunarity: f32 = 2.0;
    /// How much of the last layer's height each one has.
    gain: f32 = 0.5;
} requires count >= 1 and gain > 0.0;

/// Fractal Brownian motion: hills with smaller hills on them. As high as `perlin`, however many octaves.
pub const Noise.fractal := fn(noise: *Noise, position: $P, octaves: Octaves = .{}) -> f32 {
    return layered(noise, position, octaves, fn(sample) sample);
};

/// Sharp crests where `perlin` crosses zero, in 0 to 1: mountain ridges.
pub const Noise.ridged := fn(noise: *Noise, position: $P, octaves: Octaves = .{}) -> f32 {
    return layered(noise, position, octaves, fn(sample) (1.0 - math.abs(sample)) * (1.0 - math.abs(sample)));
};

/// Sharp valleys where `perlin` crosses zero, from 0 up: billows, smoke.
pub const Noise.turbulence := fn(noise: *Noise, position: $P, octaves: Octaves = .{}) -> f32 {
    return layered(noise, position, octaves, fn(sample) math.abs(sample));
};

const layered := fn(noise: *Noise, position: $P, octaves: Octaves, $shaped: fn(sample: f32) -> f32) -> f32 {
    let mut sum: f32 = 0.0;
    let mut reach: f32 = 0.0;
    let mut amplitude: f32 = 1.0;
    let mut frequency: f32 = 1.0;
    // Where each layer is higher than the last, the sum shrinks instead of the amplitude growing, so neither overflows.
    let fall := math.min(octaves.gain, 1.0);
    let shrink := math.min(1.0 / octaves.gain, 1.0);
    for _ in 0 .. octaves.count {
        let place := position * frequency;
        // A layer too fine for an `f32` has no value anywhere, and `perlin` is 0 on average.
        let sample: f32 = if math.is_finite(place) { noise.perlin(place) } else { 0.0 };
        sum = sum * shrink + shaped(sample) * amplitude;
        reach = reach * shrink + amplitude;
        amplitude *= fall;
        frequency *= octaves.lacunarity;
    }
    return sum / reach;
};

/// `position` pushed by two fields that do not follow each other, by up to about `strength`. Any noise read there bends
/// into swirls.
pub const Noise.warp := fn(noise: *Noise, position: f32x2, strength: f32, octaves: Octaves = .{}) -> f32x2 {
    let push: f32x2 = .{ noise.fractal(position, octaves), noise.fractal(position + f32x2.{ 5.2, 1.3 }, octaves) };
    return position + push * strength;
};

// CELLS

/// Cellular noise at a position, over a lattice with one feature point at random in each cell.
pub const Cell := struct {
    /// To the nearest feature point, in cells.
    nearest: f32;
    /// To the second nearest, never less. The two are close on the edge between two points, and that draws the edges.
    second: f32;
    /// The nearest point's own number, the same all over the region that is nearest to it.
    id: u32;
};

/// Worley's noise. `nearest` is exact, and `second` wherever it is under two cells.
pub const Noise.cells := fn(noise: *Noise, position: f32x2) -> Cell {
    return worley(noise, .{ position.x, position.y, 0.0 }, 0);
};

/// A plane through this is not the noise of an `f32x2`: here the nearest point may lie above or below it.
pub const Noise.cells := fn(noise: *Noise, position: f32x3) -> Cell {
    return worley(noise, position, CELL_REACH);
};

/// A plane where `reach_z` is 0, whose points then all have the position's own z.
const worley := fn(noise: *Noise, position: f32x3, reach_z: s32) -> Cell
requires math.is_finite(position.x) and math.is_finite(position.y) and math.is_finite(position.z)
{
    let seed := noise.seed();
    let start: f32x3 = .{ math.floor(position.x), math.floor(position.y), math.floor(position.z) };
    let within := position - start;
    // Far out the cell's number wraps, as `perlin`'s does. The distances there are the fraction's, which is 0.
    let cell_x := convert.truncate(u32, convert.saturate(s64, start.x));
    let cell_y := convert.truncate(u32, convert.saturate(s64, start.y));
    let cell_z := convert.truncate(u32, convert.saturate(s64, start.z));

    // Squared until the end.
    let mut nearest := f32.maximum;
    let mut second := f32.maximum;
    let mut id: u32 = 0;
    // The cell the position lies in first, then those around it, so that `second` is tight after a few and the rest
    // fall to the test of their gap.
    let mut gaps_x: f32[CELL_ORDER_COUNT] = .{};
    let mut gaps_y: f32[CELL_ORDER_COUNT] = .{};
    let mut gaps_z: f32[CELL_ORDER_COUNT] = .{};
    for order in 0 .. CELL_ORDER_COUNT {
        gaps_x[order] = gap(CELL_ORDER[order], within.x);
        gaps_y[order] = gap(CELL_ORDER[order], within.y);
        gaps_z[order] = gap(CELL_ORDER[order], within.z);
    }
    let orders_z: u64 = if reach_z == 0 { 1 } else { CELL_ORDER_COUNT };
    for order_z in 0 .. orders_z {
        let z := CELL_ORDER[order_z];
        let gap_z := gaps_z[order_z];
        for order_y in 0 .. CELL_ORDER_COUNT {
            let y := CELL_ORDER[order_y];
            let gap_y := gaps_y[order_y];
            for order_x in 0 .. CELL_ORDER_COUNT {
                // A cell that begins past the second nearest point holds neither of the two. Most of a space's 125 do.
                let gap_x := gaps_x[order_x];
                if gap_x * gap_x + gap_y * gap_y + gap_z * gap_z >= second {
                    continue;
                }
                let x := CELL_ORDER[order_x];
                let at_x := cell_x +% convert.truncate(u32, x);
                let at_y := cell_y +% convert.truncate(u32, y);
                let at_z := cell_z +% convert.truncate(u32, z);
                let hash := cell_hash(at_x, at_y, at_z, seed);
                let to_x := convert.exact(f32, x) + share_of(hash) - within.x;
                let to_y := convert.exact(f32, y)
                    + share_of(cell_hash(at_x, at_y, at_z, seed ^ CELL_SALT_Y))
                    - within.y;
                let mut distance := to_x * to_x + to_y * to_y;
                if reach_z > 0 {
                    let to_z := convert.exact(f32, z)
                        + share_of(cell_hash(at_x, at_y, at_z, seed ^ CELL_SALT_Z))
                        - within.z;
                    distance += to_z * to_z;
                }

                if distance < nearest {
                    second = nearest;
                    nearest = distance;
                    id = hash;
                } else if distance < second {
                    second = distance;
                }
            }
        }
    }
    return .{ nearest = math.sqrt(nearest), second = math.sqrt(second), id };
};

/// How far the cell `offset` away begins from a position `within` its own.
const gap := fn(offset: s32, within: f32) -> f32 {
    if offset > 0 {
        return convert.exact(f32, offset) - within;
    }
    if offset < 0 {
        return within - convert.exact(f32, offset + 1);
    }
    return 0.0;
};

/// murmur3's finalizer over the coordinates, each times an odd constant of its own.
const cell_hash := fn(x: u32, y: u32, z: u32, seed: u32) -> u32 {
    let mut hash := seed ^ (x *% 0x8DA6B343) ^ (y *% 0xD8163841) ^ (z *% 0xCB1AB31F);
    hash = (hash ^ (hash >> 16)) *% 0x85EBCA6B;
    hash = (hash ^ (hash >> 13)) *% 0xC2B2AE35;
    return hash ^ (hash >> 16);
};

/// The top 24 bits, all an `f32` in [0, 1) holds, as such a fraction.
const share_of := fn(hash: u32) -> f32 {
    return convert.exact(f32, hash >> 8) * 0x1p-24;
};

// SCATTER

pub const ScatterOptions := struct {
    minimum: f32x2;
    maximum: f32x2;
    /// Between two points where the density is 1.
    distance_min: f32;
    /// Between two points as the density nears 0. `.none` is `distance_min`, which leaves the density no say but where
    /// it is 0.
    distance_max: ?f32 = .none;
    /// Bridson's k: how often a place is looked for beside each point before it is given up. More fills tighter.
    attempts: u32 = 30;
    /// Stops there, and says so.
    count_max: u32;
};

pub const Scattered := struct {
    /// In the order they were placed.
    points: Slice(*f32x2);
    /// Places looked at, those that were refused included.
    candidates: u64;
    /// `count_max` ended it, so the region has room left on one side.
    is_full: b8;
};

pub const ScatterError := union {
    /// The maximum is not above the minimum along both axes, or one is not finite.
    region_empty;
    /// The smallest distance is not above zero, or the largest is below it or not finite.
    distances_invalid;
    /// No attempts at all.
    attempts_zero;
    /// The region holds more squares of the smallest distance than the grid may have.
    region_too_large: struct { cells: f64; };
    /// `memory`, or the scratch arena, had no room.
    out_of_memory;
};

/// Points at random and no two nearer than the distance, their count left to the region. The same generator state and
/// options give the same points.
pub const scatter := fn(
    generator: *mut random.Generator,
    memory: *mut arena.Arena,
    options: ScatterOptions,
) -> Result(Scattered, ScatterError) {
    return scatter_with_density(generator, memory, options, fn(_) 1.0);
};

/// `density` says how close points may come, from `distance_max` near 0 to `distance_min` at 1, and nothing is placed
/// where it is 0, below it or a NaN. Of a pair, the larger distance counts.
///
/// Bridson's "Fast Poisson Disk Sampling in Arbitrary Dimensions", 2007.
pub const scatter_with_density := fn(
    generator: *mut random.Generator,
    memory: *mut arena.Arena,
    options: ScatterOptions,
    $density: fn(point: f32x2) -> f32,
) -> Result(Scattered, ScatterError) {
    let size := options.maximum - options.minimum;
    let distance_min := options.distance_min;
    let distance_max := options.distance_max.or(distance_min);
    // Each is asked for what it must be, so a NaN is refused as well.
    if not (size.x > 0.0 and size.y > 0.0 and math.is_finite(size.x) and math.is_finite(size.y)) {
        return .error(.region_empty);
    }
    if not (distance_min > 0.0 and distance_max >= distance_min and math.is_finite(distance_max)) {
        return .error(.distances_invalid);
    }
    if options.attempts == 0 {
        return .error(.attempts_zero);
    }

    // A square whose diagonal is the smallest distance never holds two points.
    let side := distance_min / math.sqrt(2.0);
    let columns_wanted := math.ceil(f64.(size.x) / side);
    let rows_wanted := math.ceil(f64.(size.y) / side);
    if columns_wanted * rows_wanted > convert.exact(f64, SCATTER_CELLS_MAX) {
        return .error(.region_too_large(.{ cells = columns_wanted * rows_wanted }));
    }
    let columns := math.max(convert.exact(u32, columns_wanted), 1);
    let rows := math.max(convert.exact(u32, rows_wanted), 1);

    // As many points as squares is the most there can be. The points are placed in scratch, and the ones that were
    // placed are copied into `memory` once the run is over, so that the room for the rest does not stay in it.
    let count_max := math.min(options.count_max, columns * rows);
    let working := arena.scratch(memory);
    let mark := working.scope_begin();
    defer working.scope_end(mark);
    let points := working.push_uninitialized(f32x2, count_max)!;
    let mut run: Scatter = .{
        minimum = options.minimum,
        side,
        columns,
        rows,
        // No two points are ever further apart than this and in each other's way.
        reach = convert.exact(
            u32,
            math.min(math.ceil(distance_max / side), convert.exact(f32, math.max(columns, rows))),
        ),
        squares = working.push_slice(u32, columns * rows)!,
        points,
        // Read only at the points that were placed, and each one is written as it is.
        distances = working.push_uninitialized(f32, count_max)!,
    };
    // Read only below `active_count`, and each is written as it is counted in.
    let active := working.push_uninitialized(u32, count_max)!;
    let mut active_count: u32 = 0;
    let mut candidates: u64 = 0;

    // The first point goes wherever the density has one.
    for _ in 0 .. options.attempts {
        if run.count > 0 or count_max == 0 {
            break;
        }
        let point: f32x2 = .{
            generator.range(options.minimum.x .. options.maximum.x),
            generator.range(options.minimum.y .. options.maximum.y),
        };
        candidates += 1;
        if run.place(point, density(point), distance_min, distance_max) {
            active[0] = 0;
            active_count = 1;
        }
    }

    while active_count > 0 and run.count < count_max limit iterations 2 * SCATTER_CELLS_MAX {
        let chosen := generator.below(active_count);
        let from := active[chosen];
        let mut is_placed := false;
        for _ in 0 .. options.attempts {
            // Between one and two distances off, every part of that ring's area equally likely.
            let turn := generator.unit(f32) * math.tau;
            let away := run.distances[from] * math.sqrt(1.0 + 3.0 * generator.unit(f32));
            let point := points[from] + f32x2.{ math.cos(turn), math.sin(turn) } * away;
            candidates += 1;
            let is_inside := point.x >= options.minimum.x
                and point.x <= options.maximum.x
                and point.y >= options.minimum.y
                and point.y <= options.maximum.y;
            if is_inside and run.place(point, density(point), distance_min, distance_max) {
                active[active_count] = run.count - 1;
                active_count += 1;
                is_placed = true;
                break;
            }
        }
        if not is_placed {
            active_count -= 1;
            active[chosen] = active[active_count];
        }
    }
    let placed := memory.push_uninitialized(f32x2, run.count)!;
    storage.copy(placed, points[0 .. run.count]);
    return .value(.{ points = placed, candidates, is_full = active_count > 0 and run.count == count_max });
};

/// The points so far, and in a grid over the region which of them each square holds.
const Scatter := struct {
    minimum: f32x2;
    side: f32;
    columns: u32;
    rows: u32;
    /// Squares either way that a point in the way may stand in.
    reach: u32;
    /// The index of the square's point plus one, 0 while it is empty.
    squares: Slice(*mut u32);
    points: Slice(*mut f32x2);
    /// What each point keeps around itself.
    distances: Slice(*mut f32);
    count: u32 = 0;
};

/// Whether `point` had room and is now one of them.
const Scatter.place := fn(run: *mut Scatter, point: f32x2, density: f32, distance_min: f32, distance_max: f32) -> b8 {
    // Asked this way round, a NaN places nothing.
    if not (density > 0.0) {
        return false;
    }
    let distance := math.lerp(distance_max, distance_min, math.min(density, 1.0));
    let column := math.min(convert.truncate(u32, (point.x - run.minimum.x) / run.side), run.columns - 1);
    let row := math.min(convert.truncate(u32, (point.y - run.minimum.y) / run.side), run.rows - 1);
    if run.squares[row * run.columns + column] != 0 {
        return false;
    }

    let last_row := math.min(row + run.reach, run.rows - 1);
    let last_column := math.min(column + run.reach, run.columns - 1);
    for near_row in math.subtract_saturate(row, run.reach) ..= last_row {
        for near_column in math.subtract_saturate(column, run.reach) ..= last_column {
            let held := run.squares[near_row * run.columns + near_column];
            if held == 0 {
                continue;
            }
            // As a share of the distance, whose own square may leave the range.
            let apart := (run.points[held - 1] - point) / math.max(distance, run.distances[held - 1]);
            if math.dot(apart, apart) < 1.0 {
                return false;
            }
        }
    }
    run.points[run.count] = point;
    run.distances[run.count] = distance;
    run.count += 1;
    run.squares[row * run.columns + column] = run.count;
    return true;
};
