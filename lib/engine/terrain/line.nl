//! The ground of a 2D scene: heights at even steps of x, so it never doubles back and traps nothing beneath itself.
scope line;

const arena := scope "std/arena";
const convert := scope "std/convert";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const noise := scope "std/math/noise";
const random := scope "std/random";

/// The most steps a line has, which a file cannot take past what a chain of bodies is good for.
const STEPS_MOST: f32 = 1048576.0;

pub const TerrainLineOptions := struct {
    /// It lies from minus this to this.
    half_width: f32 = 2400.0;
    /// Between two points. Less is a finer line and a longer chain of bodies.
    step: f32 = 28.0;
    /// The height the line goes up and down around, and how far at most.
    base: f32 = 260.0;
    amplitude: f32 = 110.0;
    /// Of the noise, for each world unit.
    frequency: f32 = 0.0018;
    octaves: noise.Octaves = .{};
} requires step > 0.0 and half_width * 2.0 >= step and math.is_finite(half_width * 2.0)
    and half_width * 2.0 / step <= STEPS_MOST and frequency > 0.0 and math.is_finite(frequency)
    and math.is_finite(base) and math.is_finite(amplitude);

pub const TerrainLine := struct {
    options: TerrainLineOptions;
    /// From left to right, in world units: the chain a static body takes as it is.
    points: Slice(*mut f32x2);
    /// Of all points, for placing things over the ground.
    lowest: f32;
    highest: f32;
};

/// Level at `base` until it is generated.
pub const TerrainLine.create := fn(
    memory: *mut arena.Arena,
    options: TerrainLineOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(TerrainLine, arena.OutOfMemory) {
    let count := convert.truncate(u64, options.half_width * 2.0 / options.step) + 1;
    let points := memory.push_uninitialized(f32x2, count, site)!;
    for index in 0 .. count {
        points[index] = .{ -options.half_width + convert.round_nearest(f32, index) * options.step, options.base };
    }
    return .value(.{ options, points, lowest = options.base, highest = options.base });
};

/// Draws the line anew in the same memory. One seed of the generator gives one line; a body made from the old one is
/// made again by whoever holds it.
@trace("terrain.generate")
pub const TerrainLine.generate := fn(line: *mut TerrainLine, generator: *mut random.Generator) {
    let seed := generator.seed;
    let hills := noise.create(generator);
    line.lowest = f32.maximum;
    line.highest = -f32.maximum;
    for point in line.points {
        let height := hills.fractal(point.x * line.options.frequency, line.options.octaves);
        point.y = line.options.base + height * line.options.amplitude;
        line.lowest = math.min(line.lowest, point.y);
        line.highest = math.max(line.highest, point.y);
    }
    log.info(
        "a terrain line was generated",
        .{ points = line.points.count, seed = f"{seed:?}", lowest = line.lowest, highest = line.highest },
    );
};

/// The ground at an x, straight between the points beside it and level past the ends. At a NaN it is a NaN.
pub const TerrainLine.height_at := fn(line: *TerrainLine, x: f32) -> f32 {
    let last := line.points.count - 1;
    let steps := (x + line.options.half_width) / line.options.step;
    let along := math.clamp(steps, 0.0 ..= convert.round_nearest(f32, last));
    let left := math.min(convert.saturate(u64, along), last - 1);
    let share := along - convert.round_nearest(f32, left);
    return math.lerp(line.points[left].y, line.points[left + 1].y, share);
};
