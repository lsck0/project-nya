//! Where the sun and the moon stand, how light it is and how warm, from a place on the globe, a day and an hour.
//!
//! Its axes are east for +x, up for +y and south for +z.
scope sky;

const convert := scope "std/convert";
const live := scope "std/live";
const math := scope "std/math";
const shown := scope "engine/shown";

/// The shortest a day may be in seconds of play, and the most one advance adds to the clock, some thirty million years.
const DAY_LENGTH_LEAST: f32 = 1.0;
const WORLD_SECONDS_MOST: f64 = 1.0e15;

/// Of a day on the sky's clock, however long it takes in play.
pub const DAY_SECONDS: f64 = 86400.0;
pub const YEAR_DAYS: u32 = 365;

pub const EARTH_TILT_DEGREES: f32 = 23.44;

/// Days of the year, 0 the first of January, about which the declination is 0 and at its highest.
pub const EQUINOX_MARCH_DAY: u32 = 81;
pub const SOLSTICE_JUNE_DAY: u32 = 172;

/// From the December solstice to the first of January.
const SOLSTICE_LEAD_DAYS: f64 = 10.0;

/// Of a day, how far past opposite the sun the moon trails: a few days past full.
const MOON_LAG_DAYS: f64 = 0.04;

/// How short a day or a night gets for `phase`, an hour, so a polar sky still turns.
const SLIVER: f32 = math.tau / 24.0;

/// The largest `f32` below 1, where a phase stops.
const PHASE_LAST: f32 = 0.99999994;

/// Civil twilight: over so many degrees below and above the horizon daylight comes and goes.
const TWILIGHT_DEGREES: f32 = 6.0;

/// The air under a noon sun at the horizon and at the zenith, the day's swing from peak to trough and when it peaks.
const COLD: f32 = -25.0;
const WARM: f32 = 30.0;
const DAILY_SWING: f32 = 10.0;
const WARMEST_SHARE_OF_DAY: f64 = 0.625;

/// Where and when the world is. A plain value: settings hold where it starts, a save where it got to.
pub const SkyClock := struct {
    /// Seconds since local midnight; 43200 is noon.
    time_of_day: f64 = 43200.0;
    day_of_year: u32 = 0;
    /// North of the equator.
    latitude_degrees: f32 = 0.0;
    /// Seconds of play a whole day takes. 86400 is real time.
    day_length: f32 = 1200.0;
    /// How far the axis leans, which makes the seasons. 0 has none.
    tilt_degrees: f32 = EARTH_TILT_DEGREES;
} requires time_of_day >= 0.0 and time_of_day < DAY_SECONDS and day_of_year < YEAR_DAYS
    and day_length >= DAY_LENGTH_LEAST and math.is_finite(day_length)
    and latitude_degrees >= -90.0 and latitude_degrees <= 90.0 and tilt_degrees >= 0.0 and tilt_degrees <= 90.0;

const HOUR: u64 = 0;
const MINUTE: u64 = 1;
const DAY: u64 = 2;
const DAY_LENGTH: u64 = 3;

pub const SkyClock.KIND: live.Kind = .{
    name = "sky clock",
    numbers = .{
        .{ name = "hour" },
        .{ name = "minute" },
        .{ name = "day of the year, from 0" },
        .{ name = "a day in play", unit = .nanoseconds },
    },
};

/// Writes the clock's numbers into its entry on `context.live`. Whoever holds the clock opens the object once, calls
/// this on the same thread after a frame's last change and after a load, and closes the object where the clock ends.
/// The object stands beside the clock, never in what a save or a snapshot copies.
///
/// ```nya
/// let object := context.live.open(&world.SkyClock.KIND, "sky");
/// ```
pub const SkyClock.show := fn(clock: *SkyClock, object: live.Object) {
    let minutes := convert.saturate(u64, clock.time_of_day / 60.0);
    context.live.set(object, HOUR, minutes / 60);
    context.live.set(object, MINUTE, minutes % 60);
    context.live.set(object, DAY, u64.(clock.day_of_year));
    context.live.set(object, DAY_LENGTH, shown.nanoseconds(f64.(clock.day_length)));
};

/// What so many seconds of play are on this clock. Air and ground age by it, so rain and thaw keep their place in a day
/// of a few minutes.
pub const SkyClock.world_seconds := fn(clock: *SkyClock, seconds: f64) -> f64 {
    return math.min(seconds * (DAY_SECONDS / f64.(clock.day_length)), WORLD_SECONDS_MOST);
};

/// Moves on by seconds of play, over midnight and new year.
pub const SkyClock.advance := fn(clock: *mut SkyClock, seconds: f64)
requires math.is_finite(seconds) and seconds >= 0.0
{
    let mut time := clock.time_of_day + clock.world_seconds(seconds);
    let mut days := math.floor(time / DAY_SECONDS);
    time -= days * DAY_SECONDS;
    // Rounding may land on the next midnight, which then is that midnight.
    if time >= DAY_SECONDS {
        time -= DAY_SECONDS;
        days += 1.0;
    }
    clock.time_of_day = math.max(time, 0.0);
    let day := (u64.(clock.day_of_year) + convert.truncate(u64, days)) % u64.(YEAR_DAYS);
    clock.day_of_year = convert.exact(u32, day);
};

/// Toward the sun. Its y is the sine of the sun's height, negative below the horizon.
pub const SkyClock.sun_direction := fn(clock: *SkyClock) -> f32x3 {
    return clock.direction_to(clock.declination(), clock.hour_angle());
};

/// Toward the moon, opposite the sun on the sky's band, so a winter moon rides high where the sun stays low.
pub const SkyClock.moon_direction := fn(clock: *SkyClock) -> f32x3 {
    let lag := convert.round_nearest(f32, 0.5 + MOON_LAG_DAYS) * math.tau;
    return clock.direction_to(-clock.declination(), clock.hour_angle() - lag);
};

/// The day from 0 to 1 for a sky painted by its hours: 0.25 at this day's sunrise, 0.5 at noon, 0.75 at its sunset, at
/// any latitude and date. A polar day keeps a sliver of night, and a polar night one of day.
pub const SkyClock.phase := fn(clock: *SkyClock) -> f32 {
    let hour_angle := clock.hour_angle();
    let sunset := clock.sunset_hour_angle();
    let phase := if hour_angle < -sunset {
        0.25 - 0.25 * (-sunset - hour_angle) / (math.pi - sunset)
    } else if hour_angle <= sunset {
        0.5 + 0.25 * hour_angle / sunset
    } else {
        0.75 + 0.25 * (hour_angle - sunset) / (math.pi - sunset)
    };
    return math.clamp(phase, 0.0 ..= PHASE_LAST);
};

/// How light the sun makes it: 0 below civil twilight, 1 from six degrees up.
pub const SkyClock.daylight := fn(clock: *SkyClock) -> f32 {
    let height := math.degrees(math.asin(math.clamp(clock.sun_direction().y, -1.0 ..= 1.0)));
    return math.smoothstep(-TWILIGHT_DEGREES .. TWILIGHT_DEGREES, height);
};

/// In degrees Celsius: warm where and when the noon sun stands high, warmest in the afternoon. For a game to read, and
/// no climate.
pub const SkyClock.temperature := fn(clock: *SkyClock) -> f32 {
    let noon_height := math.max(math.cos(math.radians(clock.latitude_degrees) - clock.declination()), 0.0);
    let daily := math.cos((clock.day_share() - WARMEST_SHARE_OF_DAY) * math.tau);
    return math.lerp(COLD, WARM, noon_height) + 0.5 * DAILY_SWING * convert.round_nearest(f32, daily);
};

const SkyClock.day_share := fn(clock: *SkyClock) -> f64 {
    return clock.time_of_day / DAY_SECONDS;
};

/// 0 at noon, negative in the morning.
const SkyClock.hour_angle := fn(clock: *SkyClock) -> f32 {
    return convert.round_nearest(f32, clock.day_share() - 0.5) * math.tau;
};

/// The sun's, on a circular orbit: 0 at an equinox, the tilt at the June solstice.
const SkyClock.declination := fn(clock: *SkyClock) -> f32 {
    let days := f64.(clock.day_of_year) + clock.day_share() + SOLSTICE_LEAD_DAYS;
    let turn := math.cos(days * math.tau / f64.(YEAR_DAYS));
    return math.radians(-clock.tilt_degrees) * convert.round_nearest(f32, turn);
};

const SkyClock.direction_to := fn(clock: *SkyClock, declination: f32, hour_angle: f32) -> f32x3 {
    let latitude := math.radians(clock.latitude_degrees);
    let across := math.cos(declination) * math.cos(hour_angle);
    let east := -math.cos(declination) * math.sin(hour_angle);
    let north := math.cos(latitude) * math.sin(declination) - math.sin(latitude) * across;
    let up := math.sin(latitude) * math.sin(declination) + math.cos(latitude) * across;
    return math.normalize(.{ east, up, -north });
};

const SkyClock.sunset_hour_angle := fn(clock: *SkyClock) -> f32 {
    let latitude := math.radians(clock.latitude_degrees);
    let declination := clock.declination();
    let across := math.cos(latitude) * math.cos(declination);
    let along := math.sin(latitude) * math.sin(declination);
    // At a pole the sun circles at one height: up the whole day, or not at all.
    let sunset: f32 = if across > 1.0e-6 {
        math.acos(math.clamp(-along / across, -1.0 ..= 1.0))
    } else if along > 0.0 {
        math.pi
    } else {
        0.0
    };
    return math.clamp(sunset, SLIVER ..= math.pi - SLIVER);
};
