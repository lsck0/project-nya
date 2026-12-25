//! The surface of water as arithmetic: its waves, its ripples, its foam and its glints. The shaders call these same
//! functions, so what floats rides the crest that is drawn.
//!
//! So everything here takes and gives values, never a pointer, and counts in 32 bits, R-091. `flow` wants a cycle over
//! 0, `noise` and `glint` a place within `CELL_MAX`: a pixel that breaks one is discarded without a word.
scope water;

const convert := scope "std/convert";
const math := scope "std/math";

/// One travelling sine: its heading turned off the flow, and the rest against the first's.
const Band := struct {
    turn_cosine: f32;
    turn_sine: f32;
    frequency: f32;
    speed: f32;
    phase: f32;
    weight: f32;
};

/// The swell along the flow, a shorter wave 31 degrees off it, a long roll 68 degrees to the other side and a short
/// chop 112 degrees round. No two are parallel or square, so crests cross and make no grid.
const BANDS: Band[4] = .{
    .{ turn_cosine = 1.0, turn_sine = 0.0, frequency = 1.0, speed = 1.0, phase = 0.0, weight = 0.55 },
    .{ turn_cosine = 0.8572, turn_sine = 0.5150, frequency = 1.7, speed = 1.3, phase = 1.3, weight = 0.35 },
    .{ turn_cosine = 0.3746, turn_sine = -0.9272, frequency = 0.55, speed = 0.7, phase = 2.1, weight = 0.28 },
    .{ turn_cosine = -0.3746, turn_sine = 0.9272, frequency = 2.3, speed = 1.9, phase = 4.4, weight = 0.22 },
};

/// The most a wave lifts the surface, in amplitudes: the weights' sum. What culls water pads by it.
pub const WAVE_PEAK: f32 = 1.40;

/// The surface's root mean square height, in amplitudes. A sea of significant height H has the amplitude H / (4 *
/// this).
pub const WAVE_RMS: f32 = 0.52526;

/// 2^24: from here on an `f32` skips whole numbers.
pub const CELL_MAX: f32 = 16777216.0;

/// The waves of one surface: what lifts the drawn one and what a float rides.
pub const Waves := struct {
    /// Which way the current flows and the waves travel. Level: its y counts for nothing, and none at all is +x.
    flow: f32x3 = .{ 1.0, 0.0, 0.0 };
    /// Radians of phase a second. A crest travels at it over `frequency`.
    speed: f32 = 1.0;
    /// Never more than `WAVE_PEAK` times this over or under the still surface.
    amplitude: f32 = 0.12;
    /// Radians a world unit: larger is shorter waves.
    frequency: f32 = 0.5;
    /// How sharply drawn crests pinch, from round swells at 0 to peaked chop at 1.
    choppiness: f32 = 0.3;
} requires amplitude >= 0.0 and frequency > 0.0 and speed >= 0.0 and choppiness >= 0.0 and choppiness <= 1.0;

const Waves.heading := fn(waves: Waves) -> f32x2 {
    let level: f32x2 = .{ waves.flow.x, waves.flow.z };
    return math.normalize_or(level, .{ 1.0, 0.0 });
};

const Band.direction := fn(band: Band, heading: f32x2) -> f32x2 {
    return .{
        heading.x * band.turn_cosine - heading.y * band.turn_sine,
        heading.x * band.turn_sine + heading.y * band.turn_cosine,
    };
};

/// Less the time, so a crest travels the way its band heads.
const Band.phase_at := fn(band: Band, waves: Waves, direction: f32x2, place: f32x2, seconds: f32) -> f32 {
    let along := math.dot(place, direction) * waves.frequency * band.frequency;
    return along - seconds * waves.speed * band.speed + band.phase;
};

/// How far over its still plane the surface stands at a place on x and z. `seconds` is the game clock's, as the draw's.
pub const Waves.height := fn(waves: Waves, place: f32x2, seconds: f32) -> f32 {
    let heading := waves.heading();
    let mut height: f32 = 0.0;
    for index in 0 .. BANDS.count {
        let band := BANDS[index];
        height += band.height_term(band.phase_at(waves, band.direction(heading), place, seconds));
    }
    return waves.amplitude * height;
};

/// How steeply `height` rises along x and z. The surface's normal is `math.normalize(.{ -slope.x, 1, -slope.y })`.
pub const Waves.slope := fn(waves: Waves, place: f32x2, seconds: f32) -> f32x2 {
    let heading := waves.heading();
    let mut slope: f32x2 = .{ 0.0, 0.0 };
    for index in 0 .. BANDS.count {
        let band := BANDS[index];
        let direction := band.direction(heading);
        slope += band.slope_term(waves, direction, band.phase_at(waves, direction, place, seconds));
    }
    return slope * waves.amplitude;
};

/// How far along x and z a drawn crest pulls the point that rests at a place: toward the crest, which peaks it. Added to
/// the place, `height` at the place itself, as the water's vertices are.
pub const Waves.pinch := fn(waves: Waves, place: f32x2, seconds: f32) -> f32x2 {
    let heading := waves.heading();
    let mut pinch: f32x2 = .{ 0.0, 0.0 };
    for index in 0 .. BANDS.count {
        let band := BANDS[index];
        let direction := band.direction(heading);
        pinch += band.pinch_term(direction, band.phase_at(waves, direction, place, seconds));
    }
    return pinch * (waves.amplitude * waves.choppiness);
};

/// What `Waves.height`, `Waves.slope` and `Waves.pinch` give at one place.
pub const WaveSample := struct {
    height: f32;
    slope: f32x2;
    pinch: f32x2;
};

/// All three at once, for a float's buoyancy and normal or a vertex: the heading, and each band's direction and phase,
/// are worked out once and not three times. Each part is what its own function gives.
pub const Waves.sample := fn(waves: Waves, place: f32x2, seconds: f32) -> WaveSample {
    let heading := waves.heading();
    let mut height: f32 = 0.0;
    let mut slope: f32x2 = .{ 0.0, 0.0 };
    let mut pinch: f32x2 = .{ 0.0, 0.0 };
    for index in 0 .. BANDS.count {
        let band := BANDS[index];
        let direction := band.direction(heading);
        let phase := band.phase_at(waves, direction, place, seconds);
        height += band.height_term(phase);
        slope += band.slope_term(waves, direction, phase);
        pinch += band.pinch_term(direction, phase);
    }
    return .{
        height = waves.amplitude * height,
        slope = slope * waves.amplitude,
        pinch = pinch * (waves.amplitude * waves.choppiness),
    };
};

/// What a band adds to the height, to the slope and to the pinch at a phase.
const Band.height_term := fn(band: Band, phase: f32) -> f32 {
    return band.weight * math.sin(phase);
};

const Band.slope_term := fn(band: Band, waves: Waves, direction: f32x2, phase: f32) -> f32x2 {
    return direction * (band.weight * band.frequency * waves.frequency * math.cos(phase));
};

const Band.pinch_term := fn(band: Band, direction: f32x2, phase: f32) -> f32x2 {
    return direction * (band.weight * math.cos(phase));
};

/// Two layers of ripples that scroll along the flow and start over half a cycle apart, so one covers the other's jump.
pub const Flow := struct {
    /// How far along its cycle each layer is, from 0 to 1 and never 1.
    phase_first: f32;
    phase_second: f32;
    /// Of the second layer: 1 where the first starts over, 0 half a cycle on.
    blend: f32;
};

/// The largest `f32` below 1, where a phase stops: just before a whole cycle the difference to it rounds up to 1.
const PHASE_LAST: f32 = 0.99999994;

pub const flow := fn(seconds: f32, cycle_seconds: f32 = 1.0) -> Flow
requires cycle_seconds > 0.0
{
    let cycles := seconds / cycle_seconds;
    let phase_first := math.min(cycles - math.floor(cycles), PHASE_LAST);
    return .{
        phase_first,
        phase_second = math.min(cycles + 0.5 - math.floor(cycles + 0.5), PHASE_LAST),
        blend = math.abs(1.0 - 2.0 * phase_first),
    };
};

pub const Noise := struct {
    /// From 0 to 1.
    value: f32;
    /// How steeply it rises along each axis, which tilts a ripple's normal.
    slope: f32x2;
};

/// A random height at each whole point, smooth between them, its slope unbroken over every cell's edge.
pub const noise := fn(place: f32x2) -> Noise
requires math.abs(place.x) < CELL_MAX and math.abs(place.y) < CELL_MAX
{
    let cell := math.floor(place);
    let x := math.bits(convert.truncate(s32, cell.x));
    let y := math.bits(convert.truncate(s32, cell.y));
    // The cell left of the origin is the last `u32`, and the one after it wraps to 0.
    let low_left := unit(scatter(x, y));
    let low_right := unit(scatter(x +% 1, y));
    let high_left := unit(scatter(x, y +% 1));
    let high_right := unit(scatter(x +% 1, y +% 1));

    let within := place - cell;
    let share := within * within * (3.0 - 2.0 * within);
    let rise := 6.0 * within * (1.0 - within);
    let low := math.lerp(low_left, low_right, share.x);
    let high := math.lerp(high_left, high_right, share.x);
    return .{
        value = math.lerp(low, high, share.y),
        slope = .{ math.lerp(low_right - low_left, high_right - high_left, share.y) * rise.x, (high - low) * rise.y },
    };
};

/// The golden ratio, then murmur3's mixers.
const SCATTER_X: u32 = 0x9E3779B1;
const SCATTER_Y: u32 = 0x85EBCA77;

const scatter := fn(x: u32, y: u32) -> u32 {
    let mut mixed := (x *% SCATTER_X) ^ (y *% SCATTER_Y);
    mixed ^= mixed >> 15;
    mixed = mixed *% 0x2C1B3C6D;
    mixed ^= mixed >> 12;
    mixed = mixed *% 0x297A2D39;
    return mixed ^ (mixed >> 15);
};

/// The top 24 bits, which an `f32` holds exactly, from 0 to 1 and never 1.
const unit := fn(mixed: u32) -> f32 {
    return convert.round_nearest(f32, mixed >> 8) / CELL_MAX;
};

/// Lapping lines in a shore's foam between the waterline and its reach, and how many pass a second.
const FOAM_LAPS: f32 = 3.0;
const FOAM_LAP_SPEED: f32 = 0.22;

/// Of the foam's reach, what is solid lace from the waterline on.
const FOAM_EDGE: f32 = 0.07;

/// How far the noise moves an edge of foam, as a share of what it cuts.
const FOAM_BREAKUP: f32 = 0.22;

/// How much foam lies on water `depth` deep over its bed: solid at the waterline, then lines that run in to it and thin
/// out, none past `reach`. `roughness`, from 0 to 1, breaks the edges.
pub const foam_shore := fn(depth: f32, reach: f32, seconds: f32, roughness: f32) -> f32 {
    if reach <= 0.0 or depth >= reach {
        return 0.0;
    }
    let across := math.clamp(depth / reach, 0.0 ..= 1.0);
    let torn := math.clamp(roughness, 0.0 ..= 1.0);
    let broken := torn * FOAM_BREAKUP;
    let edge := 1.0 - math.smoothstep(FOAM_EDGE * 0.5 .. FOAM_EDGE + broken, across);

    // Places of one phase run toward the waterline as time passes; each line is a soft ridge a fifth of a lap wide.
    let lap := across * FOAM_LAPS + seconds * FOAM_LAP_SPEED + broken;
    let ridge := math.abs(2.0 * (lap - math.floor(lap)) - 1.0);
    let line := math.smoothstep(0.6 .. 0.9, ridge) * math.smoothstep(0.25 .. 0.6, torn);
    // Gone at the reach, so the foam never ends on a line.
    let fade := (1.0 - across) * (1.0 - across);
    return math.clamp(math.max(edge, line * fade), 0.0 ..= 1.0);
};

/// How much foam rides a wave whose height is `crest`, a share of the peak from -1 to 1: none under `threshold`, all of
/// it `softness` above. `roughness`, from 0 to 1, tears the cap.
pub const foam_crest := fn(crest: f32, threshold: f32, softness: f32, roughness: f32) -> f32 {
    let torn := crest + (math.clamp(roughness, 0.0 ..= 1.0) - 1.0) * FOAM_BREAKUP;
    return math.smoothstep(threshold .. threshold + math.max(softness, 0.001), torn);
};

/// Of the glint cells, how many catch the sun where the surface mirrors it exactly.
const GLINT_DENSITY: f32 = 0.45;

/// A glint's radius in its cell, the rim it fades over, and how far its centre strays.
const GLINT_RADIUS: f32 = 0.22;
const GLINT_RIM: f32 = 0.10;
const GLINT_STRAY: f32 = 0.32;

/// Radians a second the slowest and the fastest twinkle at, and the least of its peak one dims to.
const GLINT_RATE_LEAST: f32 = 1.5;
const GLINT_RATE_MOST: f32 = 5.0;
const GLINT_DIM: f32 = 0.55;

/// How brightly the glint cell under a place catches the sun. `alignment`, from 0 to 1, is how exactly the surface
/// there mirrors the sun to the eye: 0 lights no cell.
pub const glint := fn(place: f32x2, seconds: f32, alignment: f32) -> f32
requires math.abs(place.x) < CELL_MAX and math.abs(place.y) < CELL_MAX
{
    let cell := math.floor(place);
    let mixed := scatter(math.bits(convert.truncate(s32, cell.x)), math.bits(convert.truncate(s32, cell.y)));
    // Three draws of one value: which cells light first, where in its cell a glint lies, when it peaks.
    let rank := unit(mixed);
    let side := unit(mixed *% SCATTER_X);
    let moment := unit(mixed *% SCATTER_Y);
    if rank >= math.clamp(alignment, 0.0 ..= 1.0) * GLINT_DENSITY {
        return 0.0;
    }
    let centre: f32x2 = .{ 0.5 + (side - 0.5) * GLINT_STRAY, 0.5 + (moment - 0.5) * GLINT_STRAY };
    let aside := math.length(place - cell - centre);
    let round := 1.0 - math.smoothstep(GLINT_RADIUS - GLINT_RIM .. GLINT_RADIUS, aside);
    let rate := math.lerp(GLINT_RATE_LEAST, GLINT_RATE_MOST, side);
    let twinkle := math.lerp(GLINT_DIM, 1.0, 0.5 + 0.5 * math.sin(seconds * rate + moment * math.tau));
    return round * twinkle;
};
