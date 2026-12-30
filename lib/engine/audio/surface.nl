//! What a step, a blow, a scrape and a roll sound like on a material, changed by what lies on it, and played where they
//! happen. Every sound is synthesised, so a material needs no recording:
//!
//! ```nya
//! const GRASS_BANK := surface.constant(surface.GRASS);
//!
//! for _ in 0 .. context.state.feet.advance(player.position, player.is_grounded) {
//!     context.state.surfaces.contact_play(.footstep, &GRASS_BANK, .point(player.position));
//! }
//! ```
//!
//! It asks nothing of physics or the world: the caller names the material and hands over the hits and the movements as
//! values, so any world will do.
scope surface;

const arena := scope "std/arena";
const audio := scope "engine/audio";
const convert := scope "std/convert";
const hash := scope "std/hash";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const random := scope "std/random";
const synth := scope "engine/synth";
const time := scope "std/time";

/// Strikes made of each impact, light to heavy. A blow plays the nearest one.
pub const STRIKES: u64 = 3;

/// Impacts one call plays, the hardest first: a pile that collapses is a few blows and a rumble, not sixty voices.
pub const IMPACTS_MAX: u64 = 4;

/// Voices all impacts hold at once. Past it a new blow takes the quietest one's if it is louder.
pub const IMPACT_VOICES: u64 = 12;

/// Things heard dragging or rolling at once, the loudest kept.
pub const SLIDES_MAX: u64 = 4;

/// Banks `Surfaces.bank` keeps, each baked once. A material past them is baked on every call.
const BANKS_MAX: u64 = 32;

/// Two things that close slower than this touch without a sound, in world units a second.
pub const IMPACT_SPEED_MIN: f32 = 0.6;

/// The energy of the quietest blow heard and of the hardest there is, in joules: a pebble dropped a hand's width, a
/// crate off a roof. Loudness rises with the logarithm between them.
const ENERGY_MIN: f32 = 0.05;
const ENERGY_FULL: f32 = 1500.0;
const IMPACT_GAIN_MIN: f32 = 0.1;

/// What two things nothing can move are taken to weigh together, in kilograms.
const MASS_DEFAULT: f32 = 1.0;

/// How fast a blow's claim to its voice falls, seconds for a factor of e.
const RING_S: f32 = 0.25;
const STEAL_FADE: time.Duration = time.milliseconds(15);

/// Water this deep is waded in and the step is the water's; at the second, about a knee, it is at its fullest.
const WADE_DEPTH: f32 = 0.08;
const DEEP_DEPTH: f32 = 0.5;
/// Snow this deep covers what is under it; at the second a step is at its lowest.
const SNOW_DEPTH: f32 = 0.03;
const SNOW_DEEP_DEPTH: f32 = 0.3;
/// How loud a splash lies over the surface's own sound.
const SPLASH_GAIN: f32 = 0.6;
/// What a dusting just short of covering takes off the ground's sound.
const SNOW_MUFFLE: f32 = 0.4;
const DEEP_PITCH: f32 = 0.8;

/// Where a scrape and a roll are at full level, in world units a second.
const SCRAPE_SPEED_FULL: f32 = 4.0;
const ROLL_SPEED_FULL: f32 = 6.0;
/// Something that settles does not slide.
const SLIDE_LEVEL_MIN: f32 = 0.03;
const SLIDE_PITCH_MIN: f32 = 0.8;
const SLIDE_PITCH_MAX: f32 = 1.25;
const SLIDE_FADE: time.Duration = time.milliseconds(120);

const GAIN_VARIATION_DB: f32 = 1.5;
const PITCH_VARIATION_SEMITONES: f32 = 1.0;
/// How big a contact is to a wall.
const CONTACT_RADIUS: f32 = 0.2;
/// How far a contact at full level stands above a silent one.
const PRIORITY_RANGE: f32 = 100.0;

/// The arena of one bank: seconds of samples at any rate.
const BANK_BYTES: u64 = 67108864;

// MATERIALS

/// How a material sounds.
pub const Surface := struct {
    name: String;
    /// A foot, a paw or a wheel that comes down on it. Its noise is also what something dragged over it makes.
    footstep: synth.Sound;
    /// Something that strikes it at a middling blow. Harder and lighter ones are made of it.
    impact: synth.Sound;
};

/// A plain dull thud, for what nobody described.
pub const PLAIN: Surface = .{
    name = "plain",
    footstep = .{
        length_s = 0.18,
        decay_s = 0.04,
        peak = 0.45,
        tone_hz = .{ from = 140.0, to = 90.0 },
        glide_s = 0.02,
        tone_gain = 0.4,
        partial_gain = 0.2,
        noise_gain = 0.8,
        noise_lowpass_hz = .{ from = 1800.0, to = 600.0 },
        noise_highpass_hz = 100.0,
    },
    impact = .{
        length_s = 0.3,
        attack_s = 0.001,
        decay_s = 0.07,
        tone_hz = .{ from = 120.0, to = 70.0 },
        glide_s = 0.025,
        tone_gain = 0.6,
        partial_gain = 0.25,
        noise_gain = 0.7,
        noise_lowpass_hz = .{ from = 1600.0, to = 450.0 },
        noise_highpass_hz = 60.0,
    },
};

pub const GLASS: Surface = .{
    name = "glass",
    footstep = .{
        length_s = 0.12,
        attack_s = 0.001,
        decay_s = 0.03,
        peak = 0.4,
        tone_hz = .{ from = 1900.0, to = 1700.0 },
        glide_s = 0.01,
        tone_gain = 0.5,
        partial_ratio = 2.76,
        partial_gain = 0.3,
        noise_gain = 0.5,
        noise_lowpass_hz = .{ from = 8000.0, to = 3000.0 },
        noise_highpass_hz = 1200.0,
    },
    impact = .{
        length_s = 0.5,
        attack_s = 0.001,
        decay_s = 0.18,
        tone_hz = .{ from = 2300.0, to = 2200.0 },
        glide_s = 0.01,
        tone_gain = 0.8,
        partial_ratio = 2.76,
        partial_gain = 0.45,
        noise_gain = 0.25,
        noise_lowpass_hz = .{ from = 8000.0, to = 2500.0 },
        noise_highpass_hz = 1500.0,
    },
};

pub const GRASS: Surface = .{
    name = "grass",
    footstep = .{
        length_s = 0.22,
        attack_s = 0.01,
        decay_s = 0.05,
        peak = 0.35,
        tone_hz = .{ from = 100.0, to = 100.0 },
        noise_gain = 1.0,
        noise_lowpass_hz = .{ from = 3400.0, to = 1600.0 },
        noise_highpass_hz = 700.0,
    },
    impact = .{
        length_s = 0.3,
        attack_s = 0.004,
        decay_s = 0.07,
        peak = 0.5,
        tone_hz = .{ from = 110.0, to = 70.0 },
        tone_gain = 0.2,
        partial_gain = 0.1,
        noise_gain = 0.9,
        noise_lowpass_hz = .{ from = 2800.0, to = 1100.0 },
        noise_highpass_hz = 300.0,
    },
};

pub const EARTH: Surface = .{
    name = "earth",
    footstep = .{
        length_s = 0.2,
        attack_s = 0.004,
        decay_s = 0.045,
        peak = 0.45,
        tone_hz = .{ from = 120.0, to = 75.0 },
        glide_s = 0.02,
        tone_gain = 0.35,
        partial_gain = 0.1,
        noise_gain = 0.9,
        noise_lowpass_hz = .{ from = 1300.0, to = 500.0 },
        noise_highpass_hz = 90.0,
    },
    impact = .{
        length_s = 0.32,
        decay_s = 0.08,
        tone_hz = .{ from = 100.0, to = 60.0 },
        glide_s = 0.025,
        tone_gain = 0.55,
        partial_gain = 0.15,
        noise_gain = 0.8,
        noise_lowpass_hz = .{ from = 1100.0, to = 380.0 },
        noise_highpass_hz = 50.0,
    },
};

pub const SAND: Surface = .{
    name = "sand",
    footstep = .{
        length_s = 0.26,
        attack_s = 0.012,
        decay_s = 0.07,
        peak = 0.4,
        tone_hz = .{ from = 100.0, to = 100.0 },
        noise_gain = 1.0,
        noise_lowpass_hz = .{ from = 2600.0, to = 1200.0 },
        noise_highpass_hz = 500.0,
    },
    impact = .{
        length_s = 0.35,
        attack_s = 0.006,
        decay_s = 0.09,
        peak = 0.55,
        tone_hz = .{ from = 90.0, to = 60.0 },
        tone_gain = 0.1,
        noise_gain = 1.0,
        noise_lowpass_hz = .{ from = 3600.0, to = 1500.0 },
        noise_highpass_hz = 600.0,
    },
};

/// A crunch: two close bursts as the crust breaks and packs. What a surface under enough snow sounds like.
pub const SNOW: Surface = .{
    name = "snow",
    footstep = .{
        length_s = 0.3,
        attack_s = 0.006,
        decay_s = 0.09,
        peak = 0.45,
        tone_hz = .{ from = 100.0, to = 100.0 },
        glide_s = 0.04,
        noise_gain = 1.0,
        noise_lowpass_hz = .{ from = 1500.0, to = 500.0 },
        noise_highpass_hz = 150.0,
        notes = 2,
        note_spacing_s = 0.035,
    },
    impact = .{
        length_s = 0.35,
        attack_s = 0.004,
        decay_s = 0.1,
        peak = 0.55,
        tone_hz = .{ from = 80.0, to = 50.0 },
        glide_s = 0.04,
        tone_gain = 0.05,
        noise_gain = 1.0,
        noise_lowpass_hz = .{ from = 1500.0, to = 600.0 },
        noise_highpass_hz = 450.0,
    },
};

pub const STONE: Surface = .{
    name = "stone",
    footstep = .{
        length_s = 0.16,
        attack_s = 0.001,
        decay_s = 0.035,
        peak = 0.5,
        tone_hz = .{ from = 320.0, to = 180.0 },
        glide_s = 0.012,
        tone_gain = 0.25,
        partial_ratio = 2.3,
        partial_gain = 0.2,
        noise_gain = 0.9,
        noise_lowpass_hz = .{ from = 5200.0, to = 1400.0 },
        noise_highpass_hz = 300.0,
    },
    impact = .{
        length_s = 0.35,
        attack_s = 0.001,
        decay_s = 0.07,
        peak = 0.8,
        tone_hz = .{ from = 240.0, to = 120.0 },
        glide_s = 0.02,
        tone_gain = 0.6,
        partial_ratio = 2.7,
        partial_gain = 0.3,
        noise_gain = 0.7,
        noise_lowpass_hz = .{ from = 4200.0, to = 900.0 },
        noise_highpass_hz = 150.0,
    },
};

/// A splash: wide noise that closes as it falls back, over a small falling bloop. What standing water sounds like.
pub const WATER: Surface = .{
    name = "water",
    footstep = .{
        length_s = 0.5,
        attack_s = 0.008,
        decay_s = 0.14,
        peak = 0.55,
        tone_hz = .{ from = 420.0, to = 180.0 },
        glide_s = 0.06,
        tone_gain = 0.15,
        partial_gain = 0.1,
        noise_gain = 1.0,
        noise_lowpass_hz = .{ from = 3800.0, to = 900.0 },
        noise_highpass_hz = 250.0,
    },
    impact = .{
        length_s = 0.7,
        attack_s = 0.004,
        decay_s = 0.2,
        peak = 0.8,
        tone_hz = .{ from = 300.0, to = 110.0 },
        glide_s = 0.08,
        tone_gain = 0.3,
        partial_gain = 0.15,
        noise_gain = 1.0,
        noise_lowpass_hz = .{ from = 4200.0, to = 700.0 },
        noise_highpass_hz = 150.0,
    },
};

pub const WOOD: Surface = .{
    name = "wood",
    footstep = .{
        length_s = 0.2,
        attack_s = 0.001,
        decay_s = 0.045,
        peak = 0.5,
        tone_hz = .{ from = 210.0, to = 150.0 },
        glide_s = 0.015,
        partial_ratio = 1.6,
        tone_gain = 0.7,
        partial_gain = 0.35,
        noise_gain = 0.5,
        noise_lowpass_hz = .{ from = 2400.0, to = 700.0 },
        noise_highpass_hz = 120.0,
    },
    impact = .{
        length_s = 0.4,
        attack_s = 0.001,
        decay_s = 0.09,
        peak = 0.8,
        tone_hz = .{ from = 170.0, to = 110.0 },
        glide_s = 0.02,
        tone_gain = 0.9,
        partial_ratio = 1.6,
        partial_gain = 0.4,
        noise_gain = 0.45,
        noise_lowpass_hz = .{ from = 2000.0, to = 500.0 },
        noise_highpass_hz = 80.0,
    },
};

/// A surface's samples, `Surface.bake` or `constant`.
pub const Bank := struct {
    name: String;
    footstep: synth.Pcm;
    /// Light to heavy.
    impacts: synth.Pcm[STRIKES];
    /// A harder strike rings brighter and so carries less energy at the same peak. These take the lighter ones down until
    /// no harder blow is heard with less.
    impact_gains: f32[STRIKES];
    /// Loops.
    scrape: synth.Pcm;
    roll: synth.Pcm;
};

/// The middle of a strike's share of 0 to 1.
pub const strike_hardness := fn(strike: u64) -> f32
requires strike < STRIKES
{
    return (convert.round_nearest(f32, strike) + 0.5) / convert.round_nearest(f32, STRIKES);
};

/// Renders all of a surface's sounds into `memory`, the noise drawn from its name, so it sounds the same in every run.
@trace("audio.surface_bake")
pub const Surface.bake := fn(
    surface: *Surface,
    memory: *mut arena.Arena,
    master: synth.Master = .{},
) -> Result(Bank, synth.Error) {
    let mut generator := random.create(.{ seed = hash.fnv1a(surface.name.bytes()), name = "surface" });
    let step: synth.Patch = .sound(surface.footstep);
    let footstep := step.render(&master, "footstep", &mut generator, memory)!;
    let mut impacts: synth.Pcm[STRIKES] = .{};
    let mut energies: f64[STRIKES] = .{};
    for strike in 0 .. STRIKES {
        let patch: synth.Patch = .sound(surface.impact.struck(&master, strike_hardness(strike)));
        impacts[strike] = patch.render(&master, "impact", &mut generator, memory)!;
        for value in impacts[strike].values {
            energies[strike] += f64.(*value) * *value;
        }
    }
    // From the heaviest down, each lighter one with at most the energy of the one above it as it is played.
    let mut impact_gains: f32[STRIKES] = .{ 1.0, 1.0, 1.0 };
    for step_down in 1 .. STRIKES {
        let strike := STRIKES - 1 - step_down;
        let gain: f64 = impact_gains[strike + 1];
        let above := energies[strike + 1] * gain * gain;
        let ratio := if energies[strike] > 0.0 { math.sqrt(above / energies[strike]) } else { 1.0 };
        impact_gains[strike] = convert.round_nearest(f32, math.min(ratio, 1.0));
    }
    let scrape: synth.Patch = .bed(surface.footstep.dragged(.scrape));
    let roll: synth.Patch = .bed(surface.footstep.dragged(.roll));
    return .value(
        .{
            name = surface.name,
            footstep,
            impacts,
            impact_gains,
            scrape = scrape.render(&master, "scrape", &mut generator, memory)!,
            roll = roll.render(&master, "roll", &mut generator, memory)!,
        },
    );
};

/// The same as part of the program: `const STONE_BANK := surface.constant(surface.STONE);`
pub const constant := fn($described: Surface) -> Bank {
    return switch described.bake(meta.arena()) {
        case .value(bank): { bank };
        case .error(failure): { meta.trap(.predicate, f"{failure:?}") };
    };
};

// WHAT LIES ON IT

pub const Weather := struct {
    /// 0 dry to 1 running with water.
    wetness: f32 = 0.0;
    /// In world units, as the next.
    snow_depth: f32 = 0.0;
    water_depth: f32 = 0.0;
} requires math.is_finite(wetness) and math.is_finite(snow_depth) and math.is_finite(water_depth);

pub const Cover := enum u8 {
    /// The surface's own sound.
    bare;
    snow;
    water;
};

/// What a contact with a surface under some weather sounds like.
pub const Heard := struct {
    cover: Cover = .bare;
    gain: f32 = 1.0;
    pitch: f32 = 1.0;
    /// How loud the water's sound lies over it.
    splash_gain: f32 = 0.0;
};

/// Water at wading depth takes the step over, then snow that covers, then the surface's own with a splash by how wet it
/// is.
pub const Weather.heard := fn(weather: *Weather) -> Heard {
    let wetness := math.clamp(weather.wetness, 0.0 ..= 1.0);
    let snow := math.max(weather.snow_depth, 0.0);
    let water := math.max(weather.water_depth, 0.0);
    if water >= WADE_DEPTH {
        let depth := math.clamp((water - WADE_DEPTH) / (DEEP_DEPTH - WADE_DEPTH), 0.0 ..= 1.0);
        return .{
            cover = .water,
            gain = math.lerp(SPLASH_GAIN, 1.0, depth),
            pitch = math.lerp(1.0, DEEP_PITCH, depth),
        };
    }
    let splash_gain := math.max(wetness, water / WADE_DEPTH) * SPLASH_GAIN;
    if snow >= SNOW_DEPTH {
        let depth := math.clamp((snow - SNOW_DEPTH) / (SNOW_DEEP_DEPTH - SNOW_DEPTH), 0.0 ..= 1.0);
        return .{ cover = .snow, pitch = math.lerp(1.0, DEEP_PITCH, depth), splash_gain };
    }
    return .{ gain = 1.0 - SNOW_MUFFLE * (snow / SNOW_DEPTH), splash_gain };
};

// BLOWS

/// Two bodies that met. `a` and `b` are the banks of what they are made of.
pub const Hit := struct {
    a: *Bank;
    b: *Bank;
    /// In kilograms, 0 for one that nothing moves.
    mass_a: f32;
    mass_b: f32;
    /// How fast they closed, in world units a second.
    speed: f32;
    place: audio.Place;
};

/// What the two bring to their meeting in joules: half the reduced mass times the speed squared, which against
/// something nothing moves is the mover's own mass.
pub const Hit.energy := fn(hit: *Hit) -> f32
requires hit.mass_a >= 0.0 and hit.mass_b >= 0.0
{
    let mut mass := MASS_DEFAULT;
    if hit.mass_a > 0.0 and hit.mass_b > 0.0 {
        mass = hit.mass_a * hit.mass_b / (hit.mass_a + hit.mass_b);
    } else if hit.mass_a > 0.0 or hit.mass_b > 0.0 {
        mass = math.max(hit.mass_a, hit.mass_b);
    }
    return 0.5 * mass * hit.speed * hit.speed;
};

pub const Strike := struct {
    /// 0 a blow not heard, 1 the hardest.
    hardness: f32 = 0.0;
    /// Which of a bank's strikes is played.
    index: u64 = 0;
    gain: f32 = 0.0;
};

/// Never quieter, duller or shorter for more energy.
pub const strike_of := fn(energy: f32) -> Strike {
    // Written so that a NaN is no blow.
    if not (energy >= ENERGY_MIN) {
        return .{};
    }
    let span := math.ln(ENERGY_FULL / ENERGY_MIN);
    let hardness := math.clamp(math.ln(energy / ENERGY_MIN) / span, 0.0 ..= 1.0);
    let index := convert.truncate(u64, hardness * convert.round_nearest(f32, STRIKES));
    return .{ hardness, index = math.min(index, STRIKES - 1), gain = math.lerp(IMPACT_GAIN_MIN, 1.0, hardness) };
};

pub const Contact := union {
    footstep;
    impact: Strike;
};

const Ringing := struct {
    voice: audio.Voice = .{};
    gain: f32 = 0.0;
    /// Seconds since it began.
    age: f32 = 0.0;
};

/// Something dragged or rolled, as it moves now. `key` tells it from the others, its entity's bits.
pub const Movement := struct {
    key: u64;
    own: *Bank;
    /// What it lies on, `.none` in the air.
    ground: ?*Bank;
    velocity: f32x3;
    angular_velocity: f32x3;
    /// How far its lowest point is under its centre.
    radius: f32;
    /// Where it touches.
    point: f32x3;
};

pub const Slide := struct {
    /// Each 0 to 1.
    scrape: f32 = 0.0;
    roll: f32 = 0.0;
};

/// The speed of the lowest point over the ground is the scrape, and what of the travel the turning accounts for the
/// roll: all of it for a ball that rolls true, none for a crate that is pushed.
///
/// Silent where a number of it is not finite or the radius is below 0.
pub const Movement.slide := fn(movement: *Movement) -> Slide {
    let is_sound := math.is_finite(movement.radius) and movement.radius >= 0.0 and math.is_finite(movement.velocity)
        and math.is_finite(movement.angular_velocity);
    if movement.ground is .none or not is_sound {
        return .{};
    }
    let travel: f32x3 = .{ movement.velocity.x, 0.0, movement.velocity.z };
    let turned: f32x3 = .{
        movement.angular_velocity.z * movement.radius,
        0.0,
        -movement.angular_velocity.x * movement.radius,
    };
    let slip := math.length(travel + turned);
    if not math.is_finite(slip) {
        return .{};
    }
    let rolled := math.max(math.length(travel) - slip, 0.0);
    return .{
        scrape = math.clamp(slip / SCRAPE_SPEED_FULL, 0.0 ..= 1.0),
        roll = math.clamp(rolled / ROLL_SPEED_FULL, 0.0 ..= 1.0),
    };
};

const Sliding := struct {
    key: ?u64 = .none;
    level: f32 = 0.0;
    scrape: audio.Loop = SLIDE;
    roll: audio.Loop = SLIDE;
};

const SLIDE: audio.Loop = .{ options = .{ is_loop = true, radius = .some(CONTACT_RADIUS) }, fade = SLIDE_FADE };

const SURFACES: live.Kind = .{
    name = "surfaces",
    numbers = .{
        .{ name = "steps" },
        // One for each of the two materials that meet, and none for the splash over them.
        .{ name = "blows" },
        .{ name = "blows refused" },
        .{ name = "blows ringing", bound = .evicts },
        .{ name = "slides sounding", bound = .evicts },
    },
};
const NUMBER_STEPS: u64 = 0;
const NUMBER_BLOWS: u64 = 1;
const NUMBER_REFUSED: u64 = 2;
const NUMBER_RINGING: u64 = 3;
const NUMBER_SLIDES: u64 = 4;

/// The voices of every contact in a world, and the banks of what may lie on any surface. The game keeps one. It holds an
/// arena and voices, so no save copies it, and it shows itself in `context.live`.
pub const Surfaces := struct {
    snow: Bank;
    water: Bank;
    weather: Weather = .{};
    /// Shown for each blow to players who read captions.
    caption: String = "";
    ringing: Ringing[IMPACT_VOICES] = .{};
    slides: Sliding[SLIDES_MAX] = .{};
    /// Blows that found every voice with a louder one, ever.
    dropped: u64 = 0;
    /// What `bank` has baked, by the surface's name.
    banks: list.Fixed(Bank, BANKS_MAX) = .{};
    memory: arena.Arena;
    object: live.Object = .{};
};

pub const Surfaces.create := fn(site: meta.Location = meta.caller()) -> Result(Surfaces, synth.Error) {
    let object := context.live.open(&SURFACES, "surfaces", site);
    defer(.error) context.live.close(object);
    context.live.capacity_set(object, NUMBER_RINGING, IMPACT_VOICES);
    context.live.capacity_set(object, NUMBER_SLIDES, SLIDES_MAX);
    let mut memory := arena.Arena.create(.{ name = "audio.surfaces", capacity_bytes = BANK_BYTES }, site)!;
    defer(.error) memory.destroy();
    let snow := SNOW.bake(&mut memory)!;
    let water := WATER.bake(&mut memory)!;
    return .value(.{ snow, water, memory, object });
};

/// Everything fades out. The samples go once the mixer has let go of the last voice, so no bank of it may be played from
/// here on.
pub const Surfaces.destroy := fn(surfaces: *mut Surfaces) {
    surfaces.silence();
    context.audio.memory_release(surfaces.memory);
    context.live.close(surfaces.object);
};

/// The bank of `described`, baked on the first call and the same one on every call after, so a level that asks again does
/// not take another 1 MB of the arena. Surfaces are told apart by their name.
pub const Surfaces.bank := fn(surfaces: *mut Surfaces, described: *Surface) -> Result(Bank, synth.Error) {
    for baked in surfaces.banks.view() {
        if baked.name == described.name {
            return .value(*baked);
        }
    }
    let baked := described.bake(&mut surfaces.memory)!;
    // With every place taken it is the caller's alone, as it was before banks were kept.
    _ = surfaces.banks.push(baked);
    return .value(baked);
};

/// One contact at `place`, a little off in level and pitch each time.
pub const Surfaces.contact_play := fn(
    surfaces: *mut Surfaces,
    contact: Contact,
    bank: *Bank,
    place: audio.Place,
    gain: f32 = 1.0,
    caption: String = "",
) -> audio.Voice
requires math.is_finite(gain) and gain >= 0.0
{
    let heard := surfaces.weather.heard();
    let covering: *Bank = switch heard.cover {
        case .bare: { bank };
        case .snow: { &surfaces.snow };
        case .water: { &surfaces.water };
    };
    let voice := surfaces.layer_play(contact, covering, place, gain * heard.gain, heard.pitch, caption);
    // A blow without a voice makes no splash either, so the limit holds for both.
    if voice.generation == 0 {
        return voice;
    }
    context.live.add(surfaces.object, if contact is .impact(_) { NUMBER_BLOWS } else { NUMBER_STEPS });
    if heard.splash_gain > 0.0 {
        _ = surfaces.layer_play(contact, &surfaces.water, place, gain * heard.splash_gain, 1.0, "");
    }
    return voice;
};

const Surfaces.layer_play := fn(
    surfaces: *mut Surfaces,
    contact: Contact,
    bank: *Bank,
    place: audio.Place,
    gain: f32,
    pitch: f32,
    caption: String,
) -> audio.Voice {
    let mut options: audio.Options = .{
        gain,
        pitch,
        place,
        caption,
        gain_variation_db = GAIN_VARIATION_DB,
        pitch_variation_semitones = PITCH_VARIATION_SEMITONES,
        radius = .some(CONTACT_RADIUS),
    };
    let .impact(strike) := contact else {
        return context.audio.play(&bank.footstep, options);
    };
    options.gain *= strike.gain * bank.impact_gains[strike.index];
    options.priority = convert.truncate(s32, strike.gain * PRIORITY_RANGE);
    if options.gain <= 0.0 {
        return .{};
    }
    let .some(index) := surfaces.ringing_find(options.gain) else {
        surfaces.dropped += 1;
        context.live.set(surfaces.object, NUMBER_REFUSED, surfaces.dropped);
        log.count("audio.impacts_dropped", 1);
        return .{};
    };
    let voice := context.audio.play(&bank.impacts[strike.index], options);
    // The one before goes only once the new one is there.
    if voice.generation > 0 {
        context.audio.voice_stop(surfaces.ringing[index].voice, STEAL_FADE);
        surfaces.ringing[index] = .{ voice, gain = options.gain };
    }
    return voice;
};

/// A place for a blow of `gain`: a free one, or that of the blow that rings quietest by now.
const Surfaces.ringing_find := fn(surfaces: *mut Surfaces, gain: f32) -> ?u64 {
    let mut quietest: u64 = 0;
    let mut lowest: f32 = f32.maximum;
    for index in 0 .. IMPACT_VOICES {
        let ringing := &surfaces.ringing[index];
        if not context.audio.voice_is_playing(ringing.voice) {
            return .some(index);
        }
        let level := ringing.gain * math.exp(-ringing.age / RING_S);
        if level < lowest {
            lowest = level;
            quietest = index;
        }
    }
    if lowest >= gain {
        return .none;
    }
    return .some(quietest);
};

/// Plays the hardest `IMPACTS_MAX` of the hits, both bodies of each, and returns how many it played.
pub const Surfaces.impacts_play := fn(surfaces: *mut Surfaces, hits: Slice(*Hit)) -> u32 {
    let mut chosen: u64[IMPACTS_MAX] = .{};
    let mut energies: f32[IMPACTS_MAX] = .{};
    let mut count: u64 = 0;
    for index in 0 .. hits.count {
        let energy := if hits[index].speed >= IMPACT_SPEED_MIN { hits[index].energy() } else { 0.0 };
        if not (energy >= ENERGY_MIN) {
            continue;
        }
        // Into its place among the hardest so far. Of two equal ones the first stays first.
        let mut place := count;
        while place > 0 and energies[place - 1] < energy limit iterations IMPACTS_MAX {
            place -= 1;
        }
        if place == IMPACTS_MAX {
            continue;
        }
        count = math.min(count + 1, IMPACTS_MAX);
        let mut later := count - 1;
        while later > place limit iterations IMPACTS_MAX {
            chosen[later] = chosen[later - 1];
            energies[later] = energies[later - 1];
            later -= 1;
        }
        chosen[place] = index;
        energies[place] = energy;
    }
    let mut played: u32 = 0;
    for index in 0 .. count {
        let hit := &hits[chosen[index]];
        let contact: Contact = .impact(strike_of(energies[index]));
        // A crate on stone is the crate's knock and the stone's crack. A material on itself is one sound, and either way
        // it is one caption.
        let voice := surfaces.contact_play(contact, hit.a, hit.place, 1.0, surfaces.caption);
        if meta.address(hit.a) != meta.address(hit.b) {
            _ = surfaces.contact_play(contact, hit.b, hit.place);
        }
        played += if voice.generation > 0 { 1 } else { 0 };
    }
    return played;
};

/// Follows everything that may drag or roll: the ground's grit under it, and its own body turning over. Call it once a
/// frame with all of them; what is no longer among them loses its voices. Returns how many are heard.
pub const Surfaces.update := fn(surfaces: *mut Surfaces, movements: Slice(*Movement), seconds: f32) -> u32 {
    let mut ringing_count: u64 = 0;
    for ringing in surfaces.ringing[..] {
        ringing.age += seconds;
        ringing_count += if context.audio.voice_is_playing(ringing.voice) { 1 } else { 0 };
    }
    let mut is_seen: b8[SLIDES_MAX] = .{};
    let is_present := surfaces.slides_present(movements);
    let heard := surfaces.weather.heard();
    for movement in movements {
        let slide := movement.slide();
        let level := math.max(slide.scrape, slide.roll);
        let .some(index) := surfaces.slide_place(movement.key, level, &is_present, &is_seen) else {
            continue;
        };
        is_seen[index] = true;
        let sliding := &mut surfaces.slides[index];
        sliding.level = level;
        let own_ground := movement.ground.or(movement.own);
        let under: *Bank = switch heard.cover {
            case .bare: { own_ground };
            case .snow: { &surfaces.snow };
            case .water: { &surfaces.water };
        };
        slide_drive(&mut sliding.scrape, &under.scrape, movement.point, slide.scrape * heard.gain);
        slide_drive(&mut sliding.roll, &movement.own.roll, movement.point, slide.roll);
    }
    let mut heard_count: u32 = 0;
    for index in 0 .. SLIDES_MAX {
        let sliding := &mut surfaces.slides[index];
        if not is_seen[index] {
            sliding.release();
        }
        let is_heard := context.audio.voice_is_playing(sliding.scrape.voice)
            or context.audio.voice_is_playing(sliding.roll.voice);
        heard_count += if is_heard { 1 } else { 0 };
    }
    context.live.set(surfaces.object, NUMBER_RINGING, ringing_count);
    context.live.set(surfaces.object, NUMBER_SLIDES, heard_count);
    return heard_count;
};

/// Which slides hold the key of one of `movements`, found in one pass over them.
const Surfaces.slides_present := fn(surfaces: *Surfaces, movements: Slice(*Movement)) -> b8[SLIDES_MAX] {
    let mut is_present: b8[SLIDES_MAX] = .{};
    for movement in movements {
        for index in 0 .. SLIDES_MAX {
            let .some(held) := surfaces.slides[index].key else {
                continue;
            };
            if held == movement.key {
                is_present[index] = true;
            }
        }
    }
    return is_present;
};

/// Its own place, else a free one, else the quietest one's if this is louder.
const Surfaces.slide_place := fn(
    surfaces: *mut Surfaces,
    key: u64,
    level: f32,
    is_present: *b8[SLIDES_MAX],
    is_seen: *b8[SLIDES_MAX],
) -> ?u64 {
    for index in 0 .. SLIDES_MAX {
        let .some(held) := surfaces.slides[index].key else {
            continue;
        };
        if held == key {
            return .some(index);
        }
    }
    // Something that settles and holds no slide takes none, and no slide is looked at for it.
    if level < SLIDE_LEVEL_MIN {
        return .none;
    }
    let mut spare: ?u64 = .none;
    let mut quietest: ?u64 = .none;
    for index in 0 .. SLIDES_MAX {
        let sliding := &surfaces.slides[index];
        if sliding.key is .none {
            spare = .some(index);
            continue;
        }
        if is_seen[index] {
            continue;
        }
        if not is_present[index] {
            spare = .some(index);
        }
        let lowest := if let .some(found) := quietest { surfaces.slides[found].level } else { level };
        if sliding.level < lowest {
            quietest = .some(index);
        }
    }
    let taken := if spare is .some(_) { spare } else { quietest };
    if let .some(index) := taken {
        surfaces.slides[index].release();
        surfaces.slides[index].key = .some(key);
    }
    return taken;
};

const slide_drive := fn(sounding: *mut audio.Loop, pcm: *synth.Pcm, point: f32x3, level: f32) {
    if level < SLIDE_LEVEL_MIN {
        sounding.stop();
        return;
    }
    let pitch := math.lerp(SLIDE_PITCH_MIN, SLIDE_PITCH_MAX, level);
    sounding.drive(pcm, .{ gain = level, pitch, place = .point(point) });
};

const Sliding.release := fn(sliding: *mut Sliding) {
    sliding.scrape.stop();
    sliding.roll.stop();
    *sliding = .{};
};

/// Fades out every scrape and roll, and every blow.
pub const Surfaces.silence := fn(surfaces: *mut Surfaces) {
    for sliding in surfaces.slides[..] {
        sliding.release();
    }
    for ringing in surfaces.ringing[..] {
        context.audio.voice_stop(ringing.voice, STEAL_FADE);
        *ringing = .{};
    }
    context.live.set(surfaces.object, NUMBER_RINGING, 0);
    context.live.set(surfaces.object, NUMBER_SLIDES, 0);
};

// FEET

/// A walker's stride, counted off the ground it covers. It is part of the simulation: a step depends on where the walker
/// goes and on nothing of the sound.
pub const Feet := struct {
    /// World units from one foot coming down to the next.
    stride: f32 = 0.8;
    travelled: f32 = 0.0;
    /// `.none` before the first call, which only notes where it stands.
    before: ?struct { position: f32x3; is_grounded: b8; } = .none;
} requires stride > 0.0;

/// How many feet came down on the way to `position`: one for each stride of ground, and one for landing. Height is no
/// ground, so a jump is no step.
pub const Feet.advance := fn(feet: *mut Feet, position: f32x3, is_grounded: b8) -> u32 {
    let last := feet.before;
    feet.before = .some(.{ position, is_grounded });
    let .some(before) := last else {
        return 0;
    };
    // In the air the stride is kept, so the foot that was about to fall still falls after a hop.
    if not is_grounded {
        return 0;
    }
    let mut steps: u32 = 0;
    if not before.is_grounded {
        feet.travelled = 0.0;
        steps += 1;
    }
    let moved := position - before.position;
    feet.travelled += math.length(f32x2.{ moved.x, moved.z });
    let strides := math.floor(feet.travelled / feet.stride);
    feet.travelled -= strides * feet.stride;
    return math.add_saturate(steps, convert.saturate(u32, strides));
};

/// How feet are listed in `context.live`.
pub const Feet.KIND: live.Kind = .{
    name = "feet",
    numbers = .{ .{ name = "way to the next step in thousandths", bound = .overwrites } },
    states = .{ "not placed", "on the ground", "in the air" },
};

/// Writes them into `object`. A save copies feet, so whoever holds them opens the object of the kind `Feet.KIND` and keeps it
/// beside them, calls this on the same thread after the last `advance` of a frame, and closes it where the feet end.
/// The steps heard are counted by `Surfaces`.
pub const Feet.show := fn(feet: *Feet, object: live.Object) {
    let state: u64 = if let .some(before) := feet.before { if before.is_grounded { 1 } else { 2 } } else { 0 };
    context.live.state_set(object, state);
    context.live.capacity_set(object, 0, 1000);
    context.live.set(object, 0, convert.saturate(u64, feet.travelled / feet.stride * 1000.0));
};
