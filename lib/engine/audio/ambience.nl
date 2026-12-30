//! A world's own sounds: rain over the ground and under a roof, surf along a shore, birds in a wood, wind round the ear.
//! Each is off until the program chooses it, and each is synthesised from a patch of `Config`.
//!
//! ```nya
//! let mut around := ambience.Ambience.create(.{ switches = .{ has_rain = true, has_wind = true } }, seed)!;
//! around.update(.{ listener = camera.position, rain = weather.intensity, air = .some(&air) }, sources, frame.seconds);
//! ```
//!
//! `levels` says what a moment asks of each sound and plays nothing. Which bird calls when depends on the seed and the
//! moments alone, however the time is cut.
scope ambience;

const arena := scope "std/arena";
const audio := scope "engine/audio";
const convert := scope "std/convert";
const field := scope "engine/field";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const random := scope "std/random";
const surface := scope "engine/audio/surface";
const synth := scope "engine/synth";
const time := scope "std/time";

/// The places round the ear the wind is heard from: upwind, downwind and either side. Each plays its own take at the
/// level of the air there, so a gust is louder where it is and moves across the ears.
pub const WIND_PLACES: u64 = 4;

/// Shores heard at once, in the order the program gives them.
pub const SHORES_MAX: u64 = 8;

/// How long everything takes to come and go.
const FADE: time.Duration = time.milliseconds(800);
const FADE_MS: f32 = 800.0;

/// A cutoff that leaves rain as it is.
const OPEN_HZ: f32 = 16000.0;

/// How far above a surface's own noise rain on it reaches, and the lowest that may leave it: a drop is sharper than a
/// boot on the same ground.
const RAIN_BAND: f32 = 1.5;
const RAIN_MIN_HZ: f32 = 1500.0;

/// The rate the surf plays at on still and on rough water.
const SEA_PITCH_CALM: f32 = 0.85;
const SEA_PITCH_ROUGH: f32 = 1.15;
/// The share of its range over which the sea fades out.
const SEA_FADE: f32 = 0.2;

/// The middle of the dawn chorus, just past a sunrise at 0.25, and how long it lasts either side, in days.
const DAWN: f32 = 0.27;
const DAWN_WIDTH: f32 = 0.06;

/// Under everything a game plays, birds lowest.
const BED_PRIORITY: s32 = -1;
const BIRD_PRIORITY: s32 = -2;

const DRAW_MIN: f32 = 1e-7;
/// Calls one update makes at the most, whatever the time that passed.
const CALLS_MAX: u32 = 64;

const SAMPLES_BYTES: u64 = 67108864;

/// What the weather and the hour may do.
pub const Switches := struct {
    has_wind: b8 = false;
    has_rain: b8 = false;
    /// No birds at night, a chorus at dawn.
    hour_moves_birds: b8 = false;
    rain_quiets_birds: b8 = false;
    wind_quiets_birds: b8 = false;
    wind_roughens_surf: b8 = false;
};

pub const Config := struct {
    switches: Switches = .{};
    rain: synth.Bed = .{
        length_s = 5.0,
        noise_lowpass_hz = 6500.0,
        noise_highpass_hz = 900.0,
        swell_hz = 0.4,
        swell_share = 0.12,
    };
    rain_gain: f32 = 0.55;
    /// What a roof overhead leaves of the rain's level and treble.
    roof_transmission: f32 = 0.35;
    roof_lowpass_hz: f32 = 1200.0;
    sea: synth.Bed = .{
        length_s = 8.0,
        peak = 0.9,
        crossfade_s = 1.2,
        noise_lowpass_hz = 1400.0,
        noise_highpass_hz = 90.0,
        swell_hz = 0.125,
        swell_share = 0.75,
        tone_hz = 50.0,
    };
    sea_gain: f32 = 0.7;
    /// How big a shore is to a wall, and from how far it is heard, in world units.
    sea_radius: f32 = 6.0;
    sea_range: f32 = 80.0;
    /// The share of its level on still water.
    sea_calm: f32 = 0.25;
    /// The wind that makes it as rough as it gets, in world units a second.
    sea_wind_full: f32 = 6.0;
    bird: synth.Sound = .{
        length_s = 0.5,
        attack_s = 0.004,
        decay_s = 0.05,
        peak = 0.5,
        tone_hz = .{ from = 3400.0, to = 2600.0 },
        tone_gain = 1.0,
        partial_gain = 0.15,
        vibrato_hz = 22.0,
        vibrato_semitones = 0.6,
        notes = 3,
        note_step_semitones = 2.0,
        note_spacing_s = 0.11,
    };
    bird_gain: f32 = 0.35;
    /// How much more they call at dawn.
    bird_dawn_boost: f32 = 2.5;
    /// The wind no bird calls in.
    bird_wind_limit: f32 = 9.0;
    wind: synth.Bed = .{
        length_s = 6.0,
        peak = 0.9,
        noise_lowpass_hz = 900.0,
        noise_highpass_hz = 120.0,
        swell_hz = 0.15,
        swell_share = 0.3,
        tone_hz = 55.0,
    };
    wind_gain: f32 = 0.35;
    /// The wind that is as loud as it gets.
    wind_speed_full: f32 = 12.0;
    /// How far round the ear its places are.
    wind_distance: f32 = 6.0;
    /// A gust opens it from the first to the second.
    wind_lowpass_hz: synth.Sweep = .{ from = 300.0, to = 2400.0 };
} requires rain_gain > 0.0 and sea_gain > 0.0 and bird_gain > 0.0 and wind_gain > 0.0 and roof_transmission >= 0.0
    and roof_transmission <= 1.0 and roof_lowpass_hz > 0.0 and roof_lowpass_hz <= OPEN_HZ and sea_radius > 0.0
    and sea_range > 0.0 and sea_calm >= 0.0 and sea_calm <= 1.0 and sea_wind_full > 0.0 and bird_dawn_boost >= 0.0
    and bird_wind_limit > 0.0 and wind_speed_full > 0.0 and wind_distance > 0.0 and wind_lowpass_hz.from > 0.0
    and wind_lowpass_hz.to >= wind_lowpass_hz.from and wind_lowpass_hz.to <= OPEN_HZ;

pub const Kind := enum u8 {
    /// Water that breaks on a shore, along `radius` either side.
    shore;
    /// Birds that call from anywhere within `radius`, a tree or a wood.
    birds;
};

/// Where a world has a sound of its own. A sound plays only where one was placed.
pub const Source := struct {
    kind: Kind;
    position: f32x3;
    radius: f32 = 0.0;
    /// Calls a minute by day, or how rough the water is before any wind, 0 still to 1 breaking.
    rate: f32 = 0.0;
    /// How far off a call is either way, so that a wood is not one bird.
    detune_semitones: f32 = 0.0;
};

/// The world as it stands round the ear.
pub const Moment := struct {
    listener: f32x3;
    /// 0 at night to 1 by day.
    daylight: f32 = 1.0;
    /// The day's phase, 0.25 at sunrise and 0.75 at sunset.
    day_phase: f32 = 0.5;
    /// 0 to 1.
    rain: f32 = 0.0;
    /// What the rain falls on.
    ground: ?*surface.Surface = .none;
    /// How much of the sky is roof, `context.audio.environment().cover`.
    cover: f32 = 0.0;
    /// Without one the air is still.
    air: ?*field.Air = .none;
};

pub const Place := struct {
    position: f32x3 = .{ 0.0, 0.0, 0.0 };
    gain: f32 = 0.0;
    pitch: f32 = 1.0;
    /// 0 is open.
    lowpass_hz: f32 = 0.0;
};

/// What a moment asks of each sound. Distance and walls are the mixer's to take off.
pub const Levels := struct {
    rain_gain: f32 = 0.0;
    rain_lowpass_hz: f32 = 0.0;
    shores: Place[SHORES_MAX] = .{};
    shore_count: u64 = 0;
    /// Shores in range past `SHORES_MAX`.
    shores_dropped: u64 = 0;
    winds: Place[WIND_PLACES] = .{};
    /// At the ear.
    wind_speed: f32 = 0.0;
    /// Calls a second, of every wood together.
    birds: f32 = 0.0;
};

const Moment.wind_speed := fn(moment: *Moment, position: f32x3) -> f32 {
    return if let .some(air) := moment.air { math.length(air.sample(position)) } else { 0.0 };
};

pub const Config.levels := fn(config: *Config, switches: Switches, moment: *Moment, sources: Slice(*Source)) -> Levels {
    let mut levels: Levels = .{ wind_speed = moment.wind_speed(moment.listener) };
    let cover := math.clamp(moment.cover, 0.0 ..= 1.0);
    if switches.has_rain {
        let rain := math.clamp(moment.rain, 0.0 ..= 1.0);
        levels.rain_gain = config.rain_gain * rain * math.lerp(1.0, config.roof_transmission, cover);
    }
    // Geometric, so each step of cover takes the same share of the band. The duller of the roof and the ground is heard,
    // and under the open sky a ground whose noise reaches two thirds of `OPEN_HZ` runs no filter.
    let roof_hz := OPEN_HZ * math.pow(config.roof_lowpass_hz / OPEN_HZ, cover);
    let ground := moment.ground.or(&surface.PLAIN);
    let ground_hz := math.clamp(ground.footstep.noise_lowpass_hz.highest() * RAIN_BAND, RAIN_MIN_HZ ..= OPEN_HZ);
    let rain_hz := math.min(roof_hz, ground_hz);
    levels.rain_lowpass_hz = if rain_hz < OPEN_HZ { rain_hz } else { 0.0 };

    if switches.has_wind and let .some(air) := moment.air {
        let wind := air.wind;
        let ways: f32x3[WIND_PLACES] = .{ -wind.direction, wind.direction, -wind.across, wind.across };
        for index in 0 .. WIND_PLACES {
            let position := moment.listener + ways[index] * config.wind_distance;
            let blown := math.clamp(moment.wind_speed(position) / config.wind_speed_full, 0.0 ..= 1.0);
            levels.winds[index] = .{
                position,
                gain = config.wind_gain * blown,
                lowpass_hz = math.lerp(config.wind_lowpass_hz.from, config.wind_lowpass_hz.to, blown),
            };
        }
    }
    for source in sources {
        switch source.kind {
            case .shore: {
                let .some(place) := config.shore_place(switches, moment, source) else {
                    continue;
                };
                if levels.shore_count == SHORES_MAX {
                    levels.shores_dropped += 1;
                    continue;
                }
                levels.shores[levels.shore_count] = place;
                levels.shore_count += 1;
            };
            case .birds: { levels.birds += config.bird_rate(switches, moment, source); };
        }
    }
    return levels;
};

/// The point of a shore nearest the ear, at the shore's own height, `.none` out of range.
const Config.shore_place := fn(config: *Config, switches: Switches, moment: *Moment, source: *Source) -> ?Place {
    let mut offset := moment.listener - source.position;
    offset.y = 0.0;
    let reach := math.length(offset);
    let radius := math.max(source.radius, 0.0);
    let share := if reach > radius { radius / reach } else { 1.0 };
    let position := source.position + offset * share;
    let distance := math.distance(moment.listener, position);
    let closeness := math.clamp((config.sea_range - distance) / (config.sea_range * SEA_FADE), 0.0 ..= 1.0);
    if closeness <= 0.0 {
        return .none;
    }
    let mut roughness := source.rate;
    if switches.wind_roughens_surf {
        roughness += moment.wind_speed(position) / config.sea_wind_full;
    }
    roughness = math.clamp(roughness, 0.0 ..= 1.0);
    return .some(
        .{
            position,
            gain = config.sea_gain * closeness * math.lerp(config.sea_calm, 1.0, roughness),
            pitch = math.lerp(SEA_PITCH_CALM, SEA_PITCH_ROUGH, roughness),
        },
    );
};

/// Calls a second of one wood.
const Config.bird_rate := fn(config: *Config, switches: Switches, moment: *Moment, source: *Source) -> f32 {
    if source.kind != .birds {
        return 0.0;
    }
    let mut rate := math.max(source.rate, 0.0) / 60.0;
    if switches.hour_moves_birds {
        let dawn := math.max(1.0 - math.abs(moment.day_phase - DAWN) / DAWN_WIDTH, 0.0);
        rate *= math.clamp(moment.daylight, 0.0 ..= 1.0) * (1.0 + config.bird_dawn_boost * dawn);
    }
    if switches.rain_quiets_birds {
        rate *= 1.0 - math.clamp(moment.rain, 0.0 ..= 1.0);
    }
    if switches.wind_quiets_birds {
        rate *= math.clamp(1.0 - moment.wind_speed(source.position) / config.bird_wind_limit, 0.0 ..= 1.0);
    }
    return rate;
};

const Draw := enum u8 { wait; wood; azimuth; distance; pitch; };

/// The birds of one seed: a Poisson process whose rate changes, each call waiting out its own share of it.
pub const Birds := struct {
    seed: u64;
    /// Calls so far.
    count: u64 = 0;
    /// The rate summed over the time since the last call.
    due: f32 = 0.0;
};

/// In [0, 1), a function of the seed, the call and which of its draws alone.
const Birds.draw := fn(birds: *Birds, draw: Draw) -> f32 {
    let mut hasher := hash.SipHasher.create((birds.seed, 0));
    hasher.write(meta.bytes(&birds.count));
    hasher.write(u8[_].{ meta.enum_value(draw) }[..]);
    return convert.exact(f32, hasher.finish() >> 40) / 0x1p24;
};

pub const Call := struct {
    position: f32x3;
    pitch: f32;
};

/// The next call that has come due, `.none` when the next bird still waits.
pub const Birds.next := fn(
    birds: *mut Birds,
    config: *Config,
    switches: Switches,
    moment: *Moment,
    sources: Slice(*Source),
    rate: f32,
) -> ?Call {
    let wait := -math.ln(math.max(birds.draw(.wait), DRAW_MIN));
    if birds.due < wait or rate <= 0.0 {
        return .none;
    }
    birds.due -= wait;
    defer birds.count += 1;
    // The wood in whose share of the rate the draw lands, the last one with any where the sum rounds short.
    let mut drawn := birds.draw(.wood) * rate;
    let mut chosen: ?*Source = .none;
    for source in sources {
        let own := config.bird_rate(switches, moment, source);
        if own <= 0.0 {
            continue;
        }
        chosen = .some(source);
        if drawn < own {
            break;
        }
        drawn -= own;
    }
    let wood := chosen?;
    // Evenly over the disc, so its middle is not crowded.
    let azimuth := birds.draw(.azimuth) * math.tau;
    let distance := math.max(wood.radius, 0.0) * math.sqrt(birds.draw(.distance));
    let semitones := (birds.draw(.pitch) * 2.0 - 1.0) * wood.detune_semitones;
    return .some(
        .{
            position = wood.position + .{ math.cos(azimuth) * distance, 0.0, math.sin(azimuth) * distance },
            pitch = synth.semitones_ratio(semitones),
        },
    );
};

const AMBIENCE: live.Kind = .{
    name = "ambience",
    numbers = .{ .{ name = "shores", bound = .refuses }, .{ name = "calls" } },
};
const NUMBER_SHORES: u64 = 0;
const NUMBER_CALLS: u64 = 1;

pub const Captions := struct {
    rain: String = "";
    sea: String = "";
    wind: String = "";
};

pub const Error := union {
    out_of_memory;
    synth: synth.Error;
    audio: audio.Error;
};

pub const Ambience := struct {
    config: Config;
    switches: Switches;
    birds: Birds;
    rain: audio.Loop = .{};
    shores: audio.Loop[SHORES_MAX] = .{};
    winds: audio.Loop[WIND_PLACES] = .{};
    /// `.none` where there is no sound: everything is still worked out, and not heard.
    bird: ?audio.Sound = .none;
    sounds: list.Fixed(audio.Sound, SOUNDS) = .{};
    /// The last update's, for a debug window.
    levels: Levels = .{};
    object: live.Object = .{};
};

const SOUNDS: u64 = 3 + WIND_PLACES;

pub const Ambience.create := fn(
    config: Config,
    seed: u64,
    captions: Captions = .{},
    site: meta.Location = meta.caller(),
) -> Result(Ambience, Error) {
    let object := context.live.open(&AMBIENCE, "ambience", site);
    defer(.error) context.live.close(object);
    context.live.capacity_set(object, NUMBER_SHORES, SHORES_MAX);
    let mut made: Ambience = .{ config, switches = config.switches, birds = .{ seed }, object };
    defer(.error) made.sounds_remove();
    let mut memory := arena.Arena.create(.{ name = "audio.ambience", capacity_bytes = SAMPLES_BYTES })!;
    // The mixer copies what it holds.
    defer memory.destroy();
    let mut generator := random.create(.{ seed, name = "ambience" });
    let rain := made.sound_make("ambience rain", .bed(config.rain), &mut generator, &mut memory, site)!;
    let sea := made.sound_make("ambience sea", .bed(config.sea), &mut generator, &mut memory, site)!;
    made.bird = made.sound_make("ambience bird", .sound(config.bird), &mut generator, &mut memory, site)!;
    made.rain = loop_of(rain, captions.rain, .none);
    for index in 0 .. SHORES_MAX {
        made.shores[index] = loop_of(sea, if index == 0 { captions.sea } else { "" }, .some(config.sea_radius));
    }
    for index in 0 .. WIND_PLACES {
        // The same patch and the next draw of its noise, so that no two places play the same samples.
        let wind := made.sound_make("ambience wind", .bed(config.wind), &mut generator, &mut memory, site)!;
        made.winds[index] = loop_of(wind, if index == 0 { captions.wind } else { "" }, .some(config.wind_distance));
    }
    return .value(made);
};

const loop_of := fn(sound: ?audio.Sound, caption: String, radius: ?f32) -> audio.Loop {
    return .{
        sound,
        options = .{ is_loop = true, priority = BED_PRIORITY, caption, radius },
        fade = FADE,
        lowpass_glide_ms = FADE_MS,
    };
};

const Ambience.sound_make := fn(
    ambience: *mut Ambience,
    name: String,
    patch: synth.Patch,
    generator: *mut random.Generator,
    memory: *mut arena.Arena,
    site: meta.Location,
) -> Result(?audio.Sound, Error) {
    let master: synth.Master = .{};
    let pcm := switch patch.render(&master, name, generator, memory) {
        case .value(rendered): { rendered };
        case .error(failure): { return .error(.synth(failure)); };
    };
    return switch context.audio.sound_add(name, &pcm, site) {
        case .value(sound): {
            if ambience.sounds.push(sound) is .error(_) {
                meta.trap(.unreachable, "there is a place for each");
            }
            .value(.some(sound))
        };
        case .error(.is_not_running): { .value(.none) };
        case .error(failure): { .error(.audio(failure)) };
    };
};

const Ambience.sounds_remove := fn(ambience: *mut Ambience) {
    for sound in ambience.sounds.view() {
        context.audio.sound_remove(*sound);
    }
    ambience.sounds.clear();
};

/// Everything fades out, and its samples go with the last of it.
pub const Ambience.destroy := fn(ambience: *mut Ambience) {
    ambience.rain.stop();
    for shore in ambience.shores[..] {
        shore.stop();
    }
    for wind in ambience.winds[..] {
        wind.stop();
    }
    ambience.sounds_remove();
    context.live.close(ambience.object);
};

/// Once a frame or once a tick. `switches` may change between two calls.
pub const Ambience.update := fn(ambience: *mut Ambience, moment: Moment, sources: Slice(*Source), seconds: f32)
requires math.is_finite(seconds) and seconds >= 0.0
{
    let config := &ambience.config;
    let levels := config.levels(ambience.switches, &moment, sources);
    ambience.levels = levels;
    if levels.shores_dropped > 0 {
        log.gauge("audio.shores_dropped", levels.shores_dropped);
    }
    context.live.set(ambience.object, NUMBER_SHORES, levels.shore_count);
    ambience.rain.drive(.{ gain = levels.rain_gain, lowpass_hz = levels.rain_lowpass_hz });
    for index in 0 .. SHORES_MAX {
        ambience.shores[index].drive(levels.shores[index].drive_of());
    }
    for index in 0 .. WIND_PLACES {
        ambience.winds[index].drive(levels.winds[index].drive_of());
    }
    ambience.birds.due += levels.birds * seconds;
    for _ in 0 .. CALLS_MAX {
        let .some(call) := ambience.birds.next(config, ambience.switches, &moment, sources, levels.birds) else {
            break;
        };
        context.live.add(ambience.object, NUMBER_CALLS);
        if let .some(bird) := ambience.bird {
            _ = context.audio.play(
                bird,
                .{
                    gain = config.bird_gain,
                    pitch = call.pitch,
                    place = .point(call.position),
                    priority = BIRD_PRIORITY,
                },
            );
        }
    }
};

const Place.drive_of := fn(place: *Place) -> audio.Drive {
    return .{ gain = place.gain, pitch = place.pitch, lowpass_hz = place.lowpass_hz, place = .point(place.position) };
};
