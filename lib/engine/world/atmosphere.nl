//! The air over the world as one state: how humid and warm it is, what covers the sky, what falls and how it blows. It
//! heads for the air that is arriving, the front. Humid air clouds over, thick cloud over wet air rains the water out,
//! and the wind rises as a front moves in. Wind, drops, ground, sky and fog all read the weather here.
//!
//! ```nya
//! weather.front_set(0.95, -12.0);                      // wet and cold air moves in: it will snow
//! weather.advance(&clock, f64.(tick.seconds));         // once a tick
//! weather.wind_drive(&mut wind);
//! ```
//!
//! It ages by the sky clock's world seconds, and one column of air stands for the whole region.
scope atmosphere;

const convert := scope "std/convert";
const field := scope "engine/field";
const lattice := scope "engine/field/lattice";
const live := scope "std/live";
const math := scope "std/math";
const meta := scope "std/meta";
const shown := scope "engine/shown";
const sky := scope "engine/world/sky";

/// Below so much nothing is said to fall.
pub const PRECIPITATION_TRACE: f32 = 0.02;

/// Degrees Celsius between which what falls turns from all snow to all rain.
pub const SNOW_BELOW: f32 = -0.5;
pub const RAIN_ABOVE: f32 = 2.5;

/// World seconds in which each closes most of the way on what it heads for: the air on its front, the cloud, what
/// falls, the temperature, the wind.
const FRONT_SECONDS: f32 = 1200.0;
const CLOUD_SECONDS: f32 = 900.0;
const PRECIPITATION_SECONDS: f32 = 300.0;
const TEMPERATURE_SECONDS: f32 = 600.0;
const WIND_SECONDS: f32 = 900.0;

/// In which a full downpour would rain all humidity out, were none arriving.
const RAINOUT_SECONDS: f32 = 7200.0;

/// Between which humidities cloud forms, and between which and under which cover it begins to fall.
const CLOUD_HUMIDITY_LOW: f32 = 0.35;
const CLOUD_HUMIDITY_HIGH: f32 = 0.80;
const FALL_HUMIDITY_LOW: f32 = 0.62;
const FALL_HUMIDITY_HIGH: f32 = 0.88;
const FALL_CLOUD_LOW: f32 = 0.50;
const FALL_CLOUD_HIGH: f32 = 0.90;

/// Degrees a full cover takes off a day and keeps in a night, and what falling water cools the air by.
const CLOUD_SHADE: f32 = 6.0;
const CLOUD_BLANKET: f32 = 3.0;
const FALL_CHILL: f32 = 2.0;

/// World seconds of one swing of the front's wander, and how far it moves the humidity at most.
const WANDER_SECONDS: f64 = 10800.0;
const WANDER_REACH: f32 = 0.5;

/// How many times its own a full downpour adds to the front's wind, and a front wholly unlike the air it moves into.
const WIND_STORM: f32 = 1.5;
const WIND_FRONT: f32 = 2.0;

/// World seconds of one swing of the wind's wander, the radians it veers at most and the share it speeds or slackens.
const WIND_WANDER_SECONDS: f64 = 5400.0;
const WIND_VEER: f32 = 0.7;
const WIND_SURGE: f32 = 0.4;

/// Of the sea breeze, what blows back at night, and what a full cover leaves of either.
const BREEZE_NIGHT: f32 = 0.5;
const BREEZE_OVERCAST: f32 = 0.3;

/// How much gusts swing in settled air, and what a downpour and a front add.
const GUST_SETTLED: f32 = 0.25;
const GUST_STORM: f32 = 0.5;
const GUST_FRONT: f32 = 0.6;

/// The longest step the rates are taken in, and the most of them in one tick before they grow longer.
const STEP_SECONDS: f64 = 60.0;
const STEPS_MAX: u32 = 16;

/// How long `settle` runs, far past every rate above.
const SETTLE_SECONDS: f64 = 28800.0;

/// The humidity of a fair front, under which no cloud forms.
const FAIR_HUMIDITY: f32 = 0.2;

/// How often the humidity of a front that falls so hard is halved in on.
const FRONT_HALVINGS: u32 = 10;

/// Of the direct sun, what a full cover lets through, and how late in the closing it takes it: Kasten and Czeplak,
/// 1980.
const OVERCAST_SUNLIGHT: f32 = 0.25;
const COVER_EXPONENT: f32 = 3.4;

/// How much faster it blows at the clouds than near the ground, a kilometre over ten metres by Hellmann's law of 1/7.
const CLOUD_WIND_SHEAR: f32 = 1.93;

/// Of the haze, what is mist near saturation; the rest is the veil of what falls.
const HAZE_MIST_SHARE: f32 = 0.55;
const HAZE_HUMIDITY_LOW: f32 = 0.55;

/// The fastest a front's wind and a breeze may be on one axis and the furthest a front from the season in degrees, far
/// past any weather, and what the air comes to under them. Within these no sum or square here overflows.
const FRONT_MOST: f32 = 1.0e6;
const AIR_MOST: f32 = 1.0e8;

/// Whose wander of the seed.
const Channel := enum s32 {
    humidity;
    veer;
    surge;
};

pub const Precipitation := enum u8 {
    none;
    rain;
    snow;
};

/// A plain value: settings hold where it starts, a save where it got to. The default is dry, clear and still. Winds are
/// on x and z, in world units a second.
pub const Atmosphere := struct {
    /// World seconds lived, starting over after a year, by which the wander goes.
    time: f64 = 0.0;
    /// The arriving air: its humidity, how much warmer than the season it is, and its wind in fair weather.
    front_humidity: f32 = 0.0;
    front_warmth: f32 = 0.0;
    front_wind: f32x2 = .{ 0.0, 0.0 };
    /// From the nearest open water toward the land, as long as the afternoon's sea breeze blows. At night half of it
    /// blows back. None inland.
    breeze: f32x2 = .{ 0.0, 0.0 };
    /// How far the front's humidity and wind wander by themselves over hours. 0 is steady.
    variability: f32 = 0.0;
    /// Which wander: two worlds of one seed have the same weather.
    seed: u32 = 0;
    humidity: f32 = 0.0;
    /// Of the sky, how much cloud covers.
    cloud_cover: f32 = 0.0;
    /// How hard it rains or snows, 1 being a downpour.
    precipitation: f32 = 0.0;
    /// Near the ground, in degrees Celsius.
    temperature: f32 = 0.0;
    /// The mean near the ground. Its gusts are `field.Wind`'s.
    wind: f32x2 = .{ 0.0, 0.0 };
    /// How far the wind has carried the clouds.
    cloud_drift: f32x2 = .{ 0.0, 0.0 };
} requires is_share(front_humidity) and is_share(variability) and is_share(humidity) and is_share(cloud_cover)
    and is_share(precipitation) and time >= 0.0 and time <= sky.DAY_SECONDS * f64.(sky.YEAR_DAYS)
    and is_within(front_warmth, FRONT_MOST) and is_within(front_wind.x, FRONT_MOST)
    and is_within(front_wind.y, FRONT_MOST) and is_within(breeze.x, FRONT_MOST) and is_within(breeze.y, FRONT_MOST)
    and is_within(temperature, AIR_MOST) and is_within(wind.x, AIR_MOST) and is_within(wind.y, AIR_MOST)
    and math.is_finite(cloud_drift);

const is_share := fn(number: f32) -> b8 {
    return number >= 0.0 and number <= 1.0;
};

/// False for a NaN.
const is_within := fn(number: f32, most: f32) -> b8 {
    return math.abs(number) <= most;
};

const CLOUD: u64 = 0;
const FALL: u64 = 1;
const HUMIDITY: u64 = 2;
const HUMIDITY_ARRIVING: u64 = 3;
/// One of the two is 0.
const DEGREES_ABOVE: u64 = 4;
const DEGREES_BELOW: u64 = 5;
const WIND_SPEED: u64 = 6;
const WIND_HEADING: u64 = 7;

pub const Atmosphere.KIND: live.Kind = .{
    name = "atmosphere",
    numbers = .{
        .{ name = "cloud cover, thousandths" },
        .{ name = "precipitation, thousandths of a downpour" },
        .{ name = "humidity, thousandths" },
        .{ name = "arriving humidity, thousandths" },
        .{ name = "above 0 C, thousandths of a degree" },
        .{ name = "below 0 C, thousandths of a degree" },
        .{ name = "wind, thousandths of a unit a second" },
        .{ name = "wind blows toward, degrees clockwise from north" },
    },
    // In the order of `Precipitation`.
    states = .{ "dry", "raining", "snowing" },
};

/// Writes the air's numbers into its entry on `context.live`. Whoever holds the air opens the object once, calls this
/// on the same thread after a frame's last change and after a load, and closes the object where the air ends. The
/// object stands beside the air, never in what a save or a snapshot copies.
///
/// ```nya
/// let object := context.live.open(&world.Atmosphere.KIND, "air");
/// ```
pub const Atmosphere.show := fn(air: *Atmosphere, object: live.Object) {
    context.live.state_set(object, u64.(meta.enum_value(air.falling())));
    context.live.set(object, CLOUD, shown.thousandths(air.cloud_cover));
    context.live.set(object, FALL, shown.thousandths(air.precipitation));
    context.live.set(object, HUMIDITY, shown.thousandths(air.humidity));
    context.live.set(object, HUMIDITY_ARRIVING, shown.thousandths(air.front_humidity));
    context.live.set(object, DEGREES_ABOVE, shown.thousandths(air.temperature));
    context.live.set(object, DEGREES_BELOW, shown.thousandths(-air.temperature));
    context.live.set(object, WIND_SPEED, shown.thousandths(math.length(air.wind)));
    // A dead calm has no direction, so the last one stays, as it does in `wind_drive`.
    if let .some(degrees) := shown.heading(air.wind) {
        context.live.set(object, WIND_HEADING, degrees);
    }
};

/// The air that moves in: its humidity, clamped to a share, and how much warmer than the season it is, clamped to a
/// million degrees.
pub const Atmosphere.front_set := fn(air: *mut Atmosphere, humidity: f32, warmth: f32)
requires math.is_finite(humidity) and math.is_finite(warmth)
{
    air.front_humidity = math.clamp(humidity, 0.0 ..= 1.0);
    air.front_warmth = math.clamp(warmth, -FRONT_MOST ..= FRONT_MOST);
};

/// Steers for a weather by name: the front that, at the clock's hour, leaves it falling so hard once the air has
/// settled. The air still has to get there: `advance` it, or `settle` it for now. It settles an air ten times over to
/// find the front, about five thousand steps, so it is for the start of a level and a change of weather, and not for a
/// call each frame: one that eases the weather calls it once and `front_set`s along the way.
pub const Atmosphere.front_toward := fn(
    air: *mut Atmosphere,
    clock: *sky.SkyClock,
    wanted: Precipitation,
    intensity: f32 = 1.0,
)
requires is_share(intensity)
{
    if wanted is .none or intensity < PRECIPITATION_TRACE {
        air.front_set(FAIR_HUMIDITY, 0.0);
        return;
    }
    // As cold or mild as it takes under a full cover and its own chill, and no further from the season.
    let season := clock.temperature();
    let swing := CLOUD_SHADE + CLOUD_BLANKET + FALL_CHILL;
    let warmth := if wanted is .snow {
        math.min(SNOW_BELOW - swing - season, 0.0)
    } else {
        math.max(RAIN_ABOVE + swing - season, 0.0)
    };
    // Wetter air never rains less, so the humidity that rains this hard can be halved in on.
    let mut dry: f32 = 0.0;
    let mut wet: f32 = 1.0;
    for _ in 0 .. FRONT_HALVINGS {
        let middle := (dry + wet) * 0.5;
        let mut trial: Atmosphere = .{
            front_humidity = middle,
            front_warmth = warmth,
            humidity = middle,
            temperature = season + warmth,
        };
        trial.settle(clock);
        if trial.precipitation < intensity {
            dry = middle;
        } else {
            wet = middle;
        }
    }
    air.front_set(wet, warmth);
};

/// Moves on by seconds of play.
@trace("atmosphere.advance")
pub const Atmosphere.advance := fn(air: *mut Atmosphere, clock: *sky.SkyClock, seconds: f64)
requires math.is_finite(seconds) and seconds >= 0.0
{
    if seconds == 0.0 {
        return;
    }
    air.run(clock, clock.world_seconds(seconds), true);
    // In seconds of play, so the clouds cross the sky on the wind that bends the grass and not on a day's worth a tick.
    air.cloud_drift += air.wind * CLOUD_WIND_SHEAR * convert.round_nearest(f32, math.min(seconds, sky.DAY_SECONDS));
};

/// Where its front leaves the air at the clock's hour, without moving the clock or the clouds: for a level that opens
/// in the rain.
pub const Atmosphere.settle := fn(air: *mut Atmosphere, clock: *sky.SkyClock) {
    const RUN_SECONDS: f64 = STEP_SECONDS * f64.(STEPS_MAX);
    for _ in 0 .. convert.truncate(u32, SETTLE_SECONDS / RUN_SECONDS) {
        air.run(clock, RUN_SECONDS, false);
    }
};

const Atmosphere.run := fn(air: *mut Atmosphere, clock: *sky.SkyClock, world_seconds: f64, ages: b8) {
    let season := clock.temperature();
    let daylight := clock.daylight();
    let steps := math.clamp(math.ceil(world_seconds / STEP_SECONDS), 1.0 ..= f64.(STEPS_MAX));
    let step_seconds := world_seconds / steps;
    let step_length := convert.round_nearest(f32, step_seconds);
    let approaches := Approaches.of(step_length);
    for _ in 0 .. convert.truncate(u32, steps) {
        air.step(season, daylight, step_length, approaches);
        if ages {
            air.time = math.fmod(air.time + step_seconds, sky.DAY_SECONDS * f64.(sky.YEAR_DAYS));
        }
    }
};

/// How much of the way a value goes in one step, exact for a step of any length.
const approach := fn(step_seconds: f32, rate_seconds: f32) -> f32 {
    return 1.0 - math.exp(-step_seconds / rate_seconds);
};

/// What `approach` gives for each of the air's values. The steps of a run are of one length, so it is worked out once.
const Approaches := struct {
    front: f32;
    cloud: f32;
    precipitation: f32;
    temperature: f32;
    wind: f32;
};

const Approaches.of := fn(step_seconds: f32) -> Approaches {
    return .{
        front = approach(step_seconds, FRONT_SECONDS),
        cloud = approach(step_seconds, CLOUD_SECONDS),
        precipitation = approach(step_seconds, PRECIPITATION_SECONDS),
        temperature = approach(step_seconds, TEMPERATURE_SECONDS),
        wind = approach(step_seconds, WIND_SECONDS),
    };
};

const Atmosphere.step := fn(
    air: *mut Atmosphere,
    season: f32,
    daylight: f32,
    step_seconds: f32,
    approaches: Approaches,
) {
    // The arriving air replaces what is here, and what falls takes its water along.
    air.humidity += (air.front_humidity_now() - air.humidity) * approaches.front;
    let rained_out := air.precipitation * step_seconds / RAINOUT_SECONDS;
    air.humidity = math.clamp(air.humidity - rained_out, 0.0 ..= 1.0);

    let cloud := math.smoothstep(CLOUD_HUMIDITY_LOW .. CLOUD_HUMIDITY_HIGH, air.humidity);
    air.cloud_cover += (cloud - air.cloud_cover) * approaches.cloud;

    let falling := math.smoothstep(FALL_CLOUD_LOW .. FALL_CLOUD_HIGH, air.cloud_cover)
        * math.smoothstep(FALL_HUMIDITY_LOW .. FALL_HUMIDITY_HIGH, air.humidity);
    air.precipitation += (falling - air.precipitation) * approaches.precipitation;

    // Cloud shades the day and holds the night's warmth, and falling water cools the air it falls through.
    let warmth := season + air.front_warmth - air.cloud_cover * daylight * CLOUD_SHADE
        + air.cloud_cover * (1.0 - daylight) * CLOUD_BLANKET - air.precipitation * FALL_CHILL;
    air.temperature += (warmth - air.temperature) * approaches.temperature;

    air.wind += (air.wind_wanted(daylight) - air.wind) * approaches.wind;
};

/// Smooth and seeded, from -1 to 1, one swing every `period` world seconds.
const Atmosphere.wander := fn(air: *Atmosphere, period: f64, channel: Channel) -> f32 {
    let at := air.time / period;
    let floor := math.floor(at);
    let cell := convert.truncate(s32, floor);
    let row := meta.enum_value(channel);
    let from := lattice.value(cell, row, air.seed);
    let to := lattice.value(cell + 1, row, air.seed);
    return math.lerp(from, to, math.smoothstep(0.0 .. 1.0, convert.round_nearest(f32, at - floor)));
};

const Atmosphere.front_humidity_now := fn(air: *Atmosphere) -> f32 {
    if air.variability <= 0.0 {
        return air.front_humidity;
    }
    let wander := air.wander(WANDER_SECONDS, .humidity) * air.variability * WANDER_REACH;
    return math.clamp(air.front_humidity + wander, 0.0 ..= 1.0);
};

/// How unlike the air here the arriving one is: a front moving in, which is when the wind rises.
const Atmosphere.change := fn(air: *Atmosphere) -> f32 {
    return math.clamp(math.abs(air.front_humidity - air.humidity), 0.0 ..= 1.0);
};

const Atmosphere.wind_wanted := fn(air: *Atmosphere, daylight: f32) -> f32x2 {
    let rise := 1.0 + air.precipitation * WIND_STORM + air.change() * WIND_FRONT;
    let mut veer: f32 = 0.0;
    let mut surge: f32 = 1.0;
    if air.variability > 0.0 {
        veer = air.wander(WIND_WANDER_SECONDS, .veer) * air.variability * WIND_VEER;
        surge = 1.0 + air.wander(WIND_WANDER_SECONDS, .surge) * air.variability * WIND_SURGE;
    }
    let cosine := math.cos(veer);
    let sine := math.sin(veer);
    let turned: f32x2 = .{
        air.front_wind.x * cosine - air.front_wind.y * sine,
        air.front_wind.x * sine + air.front_wind.y * cosine,
    };
    // The land heats faster than the water by day and cools faster by night, unless cloud keeps the sun off both.
    let sun := math.lerp(1.0, BREEZE_OVERCAST, math.clamp(air.cloud_cover, 0.0 ..= 1.0));
    let breeze := (daylight - (1.0 - daylight) * BREEZE_NIGHT) * sun;
    return turned * rise * surge + air.breeze * breeze;
};

/// Of what falls, how much is snow, by the air's temperature.
pub const Atmosphere.snow_share := fn(air: *Atmosphere) -> f32 {
    return 1.0 - math.smoothstep(SNOW_BELOW .. RAIN_ABOVE, air.temperature);
};

pub const Atmosphere.falling := fn(air: *Atmosphere) -> Precipitation {
    if air.precipitation < PRECIPITATION_TRACE {
        return .none;
    }
    return if air.snow_share() > 0.5 { .snow } else { .rain };
};

/// How far the air hides what is far: mist and the veil of what falls. Never less as either rises.
pub const Atmosphere.haze := fn(air: *Atmosphere) -> f32 {
    let mist := math.smoothstep(HAZE_HUMIDITY_LOW .. 1.0, air.humidity);
    return math.clamp(mist * HAZE_MIST_SHARE + air.precipitation * (1.0 - HAZE_MIST_SHARE), 0.0 ..= 1.0);
};

/// Of the sun's direct light, how much the clouds let through. Thin broken cloud passes most of it, and the last of the
/// sky to close takes most of it.
pub const Atmosphere.sunlight := fn(air: *Atmosphere) -> f32 {
    let cover := math.clamp(air.cloud_cover, 0.0 ..= 1.0);
    return 1.0 - (1.0 - OVERCAST_SUNLIGHT) * math.pow(cover, COVER_EXPONENT);
};

/// The mean wind near the ground as a velocity.
pub const Atmosphere.wind_velocity := fn(air: *Atmosphere) -> f32x3 {
    return .{ air.wind.x, 0.0, air.wind.y };
};

/// How much gusts swing the wind: steady in settled air, squally as a front moves in and under what falls.
pub const Atmosphere.gustiness := fn(air: *Atmosphere) -> f32 {
    let squall := math.clamp(air.precipitation, 0.0 ..= 1.0) * GUST_STORM + air.change() * GUST_FRONT;
    return math.clamp(GUST_SETTLED + squall, 0.0 ..= 1.0);
};

/// Makes the wind blow as the air does, its clock and the gusts under way left alone. Once a tick.
pub const Atmosphere.wind_drive := fn(air: *Atmosphere, wind: *mut field.Wind) {
    let velocity := air.wind_velocity();
    let speed := math.length(velocity);
    // A dead calm has no direction, so the wind keeps the last.
    wind.turn(if speed > 1.0e-6 { velocity } else { wind.direction }, speed, air.gustiness());
};
