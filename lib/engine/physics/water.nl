//! Water as numbers: a volume of fluid, how much of a body is under it and what sea a wind raises on it. It knows no
//! solver, so it serves the plane and space alike; `World.float` pushes the bodies.
//!
//! ```nya
//! const POND: water.Volume = .{ min = .{ -8, -4, -8 }, max = .{ 8, 1, 8 }, surface = 0.0, flow = .{ 0.5, 0, 0 } };
//!
//! world.float(slice.of_one(&POND), seconds);  // before each step
//! ```
scope water;

const convert := scope "std/convert";
const math := scope "std/math";

/// The columns a body is cut into on each side, along its own up. Exact for an upright box at any count; a ball or a
/// tilted box comes closer with more.
pub const COLUMNS: u64 = 4;

/// The wind's drift of a water surface as a share of the wind 10 m up, Wu 1983, J. Phys. Oceanogr. 13.
pub const WIND_DRIFT_SHARE: f32 = 0.03;

/// An axis-aligned box of fluid in world units, filled from the side gravity pulls to up to `surface`. In the plane `z`
/// is not read.
pub const Volume := struct {
    min: f32x3;
    max: f32x3;
    /// The still surface on `y`. Past `max` the box is full, below `min` it is dry. A sleeping body in still water is
    /// left asleep, so wake it after a change here.
    surface: f32;
    /// Kilograms per cubic metre. The plane takes its own share of it, as it does of a material's.
    density: f32 = 1000.0;
    /// Per second, by how much of the body is under: how fast its speed against `flow` dies away.
    linear_drag: f32 = 1.5;
    /// The same for its spin.
    angular_drag: f32 = 1.0;
    /// The fluid's own velocity, which drag carries a body toward.
    flow: f32x3 = .{};
    /// The steady wind 10 m up, in world units per second, without its gusts. In space it drifts the surface and raises
    /// its sea there; the plane has no fetch and reads none.
    wind: f32x3 = .{};
    /// Whether the surface function handed to `World.float` already holds the wind's sea.
    is_sea_given: b8 = false;
};

/// The waves a steady wind raises on deep water, in metres and seconds.
pub const Sea := struct {
    /// The mean of the highest third, crest to trough. 0 in calm air or over no water.
    height: f32 = 0.0;
    /// At the spectrum's peak.
    period: f32 = 0.0;
    wavelength: f32 = 0.0;
};

/// In metres, and past the fetch any wind needs for a full sea: more water before the wind raises nothing more.
const FETCH_MAX: f32 = 1e9;

const GRAVITY: f32 = 9.80665;
const HEIGHT_GROWTH: f32 = 1.6e-3;
const PERIOD_GROWTH: f32 = 2.857e-1;
const HEIGHT_FULL: f32 = 2.433e-1;
const PERIOD_FULL: f32 = 8.134;

/// Below it a wind has no direction.
const STILL: f32 = 1e-6;

/// What a wind of `speed` metres per second, measured 10 m up, raises after `fetch` metres of water: the fetch-limited
/// growth laws of the Shore Protection Manual, US Army CERC 1984, equations 3-33 to 3-38, up to a full sea.
pub const Sea.of := fn(speed: f32, fetch: f32) -> Sea
requires math.is_finite(speed) and math.is_finite(fetch)
{
    if speed <= 0.0 {
        return .{};
    }
    return Sea.of_stress(wind_stress(speed), fetch);
};

/// The wind stress factor, equation 3-28a. The laws are fitted to it and not to the wind.
const wind_stress := fn(speed: f32) -> f32 {
    return 0.71 * math.pow(speed, 1.23);
};

/// `Sea.of` for a wind whose stress factor is at hand: the one thing in it that does not change with the fetch.
const Sea.of_stress := fn(stress: f32, fetch: f32) -> Sea {
    if fetch <= 0.0 {
        return .{};
    }
    let run := GRAVITY * fetch / (stress * stress);
    let height := math.min(HEIGHT_GROWTH * math.sqrt(run), HEIGHT_FULL) * stress * stress / GRAVITY;
    let period := math.min(PERIOD_GROWTH * math.cbrt(run), PERIOD_FULL) * stress / GRAVITY;
    return .{ height, period, wavelength = GRAVITY * period * period / math.tau };
};

/// A wave train as a water shader or a surface function takes it, in world units.
pub const Swell := struct {
    amplitude: f32;
    /// Of length 1, along the ground.
    heading: f32x3 = .{ 1, 0, 0 };
    /// Radians per world unit.
    wavenumber: f32 = 0.0;
    /// Radians per second.
    angular_frequency: f32 = 0.0;
};

/// `swell` with the sea on it that `wind` raises over `fetch` world units. The two add as energies, and a sea stronger
/// than the swell sets heading, length and period. `wave_share` is the surface's root mean square height for an
/// amplitude of 1, by the bands the surface is drawn with.
pub const Swell.wind_raise := fn(swell: Swell, wind: f32x3, fetch: f32, wave_share: f32, units_per_meter: f32) -> Swell
requires math.is_finite(fetch) and wave_share > 0.0 and units_per_meter > 0.0
{
    let along: f32x3 = .{ wind.x, 0.0, wind.z };
    let speed := math.length(along);
    if speed <= STILL or fetch <= 0.0 {
        return swell;
    }
    let sea := Sea.of(speed / units_per_meter, fetch / units_per_meter);
    if sea.height <= 0.0 {
        return swell;
    }
    // The significant height is four times the surface's root mean square.
    let before := math.max(swell.amplitude, 0.0);
    let raised := sea.height * units_per_meter / (4.0 * wave_share);
    let amplitude := math.sqrt(before * before + raised * raised);
    if raised <= before {
        return .{
            amplitude,
            heading = swell.heading,
            wavenumber = swell.wavenumber,
            angular_frequency = swell.angular_frequency,
        };
    }
    // Crests then run at the phase speed of deep water.
    return .{
        amplitude,
        heading = along / speed,
        wavenumber = math.tau / (sea.wavelength * units_per_meter),
        angular_frequency = math.tau / sea.period,
    };
};

/// What a volume's wind fixes of its sea at every point of it: the direction it blows along, and the stress factor,
/// which comes of the speed alone. A caller that asks `wave_height` at many points makes it once.
pub const SeaWind := struct {
    along: f32x3;
    stress: f32;
};

/// `.none` where the volume raises no sea of its own: its surface is given, its wind is still or no number.
pub const Volume.sea_wind := fn(volume: *Volume, units_per_meter: f32) -> ?SeaWind
requires units_per_meter > 0.0
{
    if volume.is_sea_given {
        return .none;
    }
    let speed := math.length(f32x3.{ volume.wind.x, 0.0, volume.wind.z });
    // Written so that a wind that is no number is none.
    if not (speed > STILL and math.is_finite(speed)) {
        return .none;
    }
    let stress := wind_stress(speed / units_per_meter);
    // A stress of 0 raises no sea, as a speed of 0 does not.
    if not (stress > 0.0) {
        return .none;
    }
    return .some(.{ along = volume.wind / speed, stress });
};

/// How far the wind's sea stands over the still surface at `point`, `time` seconds into the run: the spectrum's peak as
/// one wave of the same energy, running downwind, its fetch reaching back from `point` to the volume's upwind wall.
pub const Volume.wave_height := fn(volume: *Volume, point: f32x3, time: f64, units_per_meter: f32) -> f32
requires math.is_finite(time) and units_per_meter > 0.0
{
    let .some(wind) := volume.sea_wind(units_per_meter) else {
        return 0.0;
    };
    return volume.wave_height_in(wind, point, time, units_per_meter);
};

/// `wave_height` for the wind that `sea_wind` gave.
pub const Volume.wave_height_in := fn(
    volume: *Volume,
    wind: SeaWind,
    point: f32x3,
    time: f64,
    units_per_meter: f32,
) -> f32
requires math.is_finite(time) and units_per_meter > 0.0
{
    let along := wind.along;
    let fetch := math.max(
        math.min(
            fetch_on(along.x, point.x, volume.min.x, volume.max.x),
            fetch_on(along.z, point.z, volume.min.z, volume.max.z),
        ),
        0.0,
    );
    // Capped, since a wall may stand at infinity.
    let sea := Sea.of_stress(wind.stress, math.min(fetch / units_per_meter, FETCH_MAX));
    if sea.height <= 0.0 {
        return 0.0;
    }
    // The energies meet where the significant height squared over 16 is the amplitude squared over 2.
    let amplitude := sea.height / (2.0 * math.sqrt(f32.(2.0)));
    let period: f64 = sea.period;
    let travelled := convert.round_nearest(f32, math.fmod(time, period)) / sea.period;
    let phase := (point.x * along.x + point.z * along.z) / (sea.wavelength * units_per_meter) - travelled;
    return amplitude * units_per_meter * math.sin(phase * math.tau);
};

/// How far back along one axis the wall stands that the wind comes over.
const fetch_on := fn(along: f32, point: f32, low: f32, high: f32) -> f32 {
    if along < -STILL {
        return (high - point) / -along;
    }
    if along > STILL {
        return (low - point) / -along;
    }
    return f32.maximum;
};

/// How deep the still water stands over `point` in space: 0 beside the volume, above its surface and under its floor.
pub const Volume.depth := fn(volume: *Volume, point: f32x3) -> f32 {
    let is_over := point.x >= volume.min.x
        and point.x <= volume.max.x
        and point.z >= volume.min.z
        and point.z <= volume.max.z;
    if not is_over or point.y < volume.min.y {
        return 0.0;
    }
    return math.max(math.min(volume.surface, volume.max.y) - point.y, 0.0);
};

/// The point of the still surface nearest to `point` in space, where the water is heard from. The floor of a dry one.
pub const Volume.nearest := fn(volume: *Volume, point: f32x3) -> f32x3 {
    return .{
        math.clamp(point.x, volume.min.x ..= volume.max.x),
        math.clamp(volume.surface, volume.min.y ..= volume.max.y),
        math.clamp(point.z, volume.min.z ..= volume.max.z),
    };
};

/// What carries the top of a volume in space.
pub const Volume.drift := fn(volume: *Volume) -> f32x3 {
    return volume.flow + f32x3.{ volume.wind.x, 0.0, volume.wind.z } * WIND_DRIFT_SHARE;
};

// WHAT FLOATS

/// A shape that has a volume, by its full sizes in world units.
pub const Outline := union {
    box: f32x3;
    ball: struct { radius: f32; };
    /// Upright; `length` is between the centres of its caps.
    capsule: struct { radius: f32; length: f32; };
};

/// A body as the columns see it: where it stands and its own axes in the world.
pub const Frame := struct {
    position: f32x3;
    axes: f32x3x3;
    outline: Outline;
    /// One column deep, its `z` out of the plane.
    is_planar: b8;
};

pub const Submersion := struct {
    /// Of the shape's volume, 0 to 1.
    fraction: f32 = 0.0;
    /// The middle of what is under, where the lift pushes.
    centre: f32x3 = .{};
};

/// The volume of the shape, its area in the plane.
pub const Frame.measure := fn(frame: *Frame) -> f32 {
    switch frame.outline {
        case .box(size): {
            return if frame.is_planar { size.x * size.y } else { size.x * size.y * size.z };
        };
        case .ball(ball): {
            let disc := math.pi * ball.radius * ball.radius;
            return if frame.is_planar { disc } else { disc * ball.radius * 4.0 / 3.0 };
        };
        case .capsule(capsule): {
            let radius := capsule.radius;
            let disc := math.pi * radius * radius;
            return if frame.is_planar {
                2.0 * radius * capsule.length + disc
            } else {
                disc * capsule.length + disc * radius * 4.0 / 3.0
            };
        };
    }
};

/// Cuts the shape into columns along its own up and measures what of each is inside `volume`, `down` being the sign of
/// gravity on `y`. `surface_at` is the surface's height where a column stands.
pub const Frame.submersion := fn(
    frame: *Frame,
    volume: *Volume,
    down: f32,
    $surface_at: fn(point: f32x3) -> f32,
) -> Submersion {
    let half := frame.half();
    let radius := switch frame.outline {
        case .box(_): { 0.0 };
        case .ball(ball): { ball.radius };
        case .capsule(capsule): { capsule.radius };
    };
    let straight := if let .capsule(capsule) := frame.outline { capsule.length * 0.5 } else { 0.0 };
    let deep_count := if frame.is_planar { 1 } else { COLUMNS };
    let width_x := 2.0 * half.x / convert.exact(f32, COLUMNS);
    let width_z := if frame.is_planar { 1.0 } else { 2.0 * half.z / convert.exact(f32, COLUMNS) };

    let mut total: f32 = 0.0;
    let mut submerged: f32 = 0.0;
    let mut moment: f32x3 = .{};
    for column in 0 .. COLUMNS {
        for row in 0 .. deep_count {
            let x := (convert.exact(f32, column) + 0.5) * width_x - half.x;
            let z := if frame.is_planar { 0.0 } else { (convert.exact(f32, row) + 0.5) * width_z - half.z };
            let mut reach := half.y;
            if radius > 0.0 {
                let across := radius * radius - x * x - z * z;
                if across <= 0.0 {
                    continue;
                }
                reach = math.sqrt(across) + straight;
            }
            let size := width_x * width_z * 2.0 * reach;
            total += size;

            let base := frame.position + frame.axes[0] * x + frame.axes[2] * z;
            let low := base - frame.axes[1] * reach;
            let high := base + frame.axes[1] * reach;
            let .some((inside_from, inside_to)) := volume.segment_inside(low, high, frame.is_planar) else {
                continue;
            };

            // Depth changes evenly along the column, so where it is 0 is one division.
            let mut from := inside_from;
            let mut to := inside_to;
            let surface := surface_at(base);
            let depth_low := (low.y - surface) * down;
            let depth_high := (high.y - surface) * down;
            if depth_low < 0.0 and depth_high < 0.0 {
                continue;
            }
            if depth_low < 0.0 {
                from = math.max(from, depth_low / (depth_low - depth_high));
            }
            if depth_high < 0.0 {
                to = math.min(to, depth_low / (depth_low - depth_high));
            }
            if to <= from {
                continue;
            }
            let under := size * (to - from);
            submerged += under;
            moment += (low + (high - low) * ((from + to) * 0.5)) * under;
        }
    }
    if submerged <= 0.0 or total <= 0.0 {
        return .{ centre = frame.position };
    }
    return .{ fraction = math.clamp(submerged / total, 0.0 ..= 1.0), centre = moment / submerged };
};

/// Half of the box around the shape, in its own frame.
const Frame.half := fn(frame: *Frame) -> f32x3 {
    return switch frame.outline {
        case .box(size): { size * 0.5 };
        case .ball(ball): { f32x3.{ ball.radius, ball.radius, ball.radius } };
        case .capsule(capsule): {
            f32x3.{ capsule.radius, capsule.length * 0.5 + capsule.radius, capsule.radius }
        };
    };
};

/// Along a line that runs less than this on an axis, it is wholly between that axis's two walls or wholly outside.
const PARALLEL: f32 = 1e-9;

/// The part of the way from `low` to `high` inside the volume's box, `.none` when none is.
const Volume.segment_inside := fn(volume: *Volume, low: f32x3, high: f32x3, is_planar: b8) -> ?(f32, f32) {
    let run := high - low;
    let axes_count := if is_planar { 2 } else { 3 };
    let mut from: f32 = 0.0;
    let mut to: f32 = 1.0;
    for axis in 0 .. axes_count {
        if math.abs(run[axis]) < PARALLEL {
            if low[axis] < volume.min[axis] or low[axis] > volume.max[axis] {
                return .none;
            }
            continue;
        }
        let first := (volume.min[axis] - low[axis]) / run[axis];
        let second := (volume.max[axis] - low[axis]) / run[axis];
        from = math.max(from, math.min(first, second));
        to = math.min(to, math.max(first, second));
        if to <= from {
            return .none;
        }
    }
    return .some((from, to));
};
