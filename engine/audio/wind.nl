//! Wind in things: a bed where the ear is, and places that rustle, a tree or a flag, each as loud as the air there. One
//! looping sound plays them all.
//!
//! ```nya
//! let mut rustle: wind.WindSound = .{ sound = LEAVES };
//! let tree := rustle.place_add(.{ position = tree_top, reach = 12.0 })!;
//! rustle.update(&air);
//! ```
scope wind;

const audio := scope "engine/audio";
const field := scope "engine/field";
const live := scope "std/live";
const math := scope "std/math";
const time := scope "std/time";

pub const PLACES_MAX: u64 = 16;

/// The share of a place's reach within which it is heard whole.
const REACH_WHOLE: f32 = 0.25;

pub const Options := struct {
    /// The loudest it gets, and the wind that takes, in world units a second.
    gain: f32 = 0.5;
    speed_full: f32 = 12.0;
    /// The treble of a breath and of a gale, in hertz: a gust opens it.
    lowpass_still_hz: f32 = 400.0;
    lowpass_full_hz: f32 = 4000.0;
    /// The share of `gain` heard at the ear itself. 0 leaves the places alone.
    bed: f32 = 0.5;
    fade: time.Duration = time.milliseconds(400);
    lowpass_glide_ms: f32 = 400.0;
} requires gain >= 0.0 and gain <= 1.0 and speed_full > 0.0 and lowpass_still_hz >= 0.0 and lowpass_full_hz >= 0.0
    and bed >= 0.0 and bed <= 1.0;

pub const Place := struct {
    position: f32x3;
    /// Leaves are louder than the crest of a dune.
    gain: f32 = 1.0;
    /// How far it is heard, in world units.
    reach: f32 = 20.0;
} requires math.is_finite(position) and gain >= 0.0 and reach > 0.0;

pub const Level := struct {
    gain: f32 = 0.0;
    lowpass_hz: f32 = 0.0;
};

/// Nothing in still air, and never quieter for more wind.
pub const Options.level := fn(options: *Options, blown: f32x3) -> Level
requires math.is_finite(blown)
{
    let share := math.clamp(math.length(blown) / options.speed_full, 0.0 ..= 1.0);
    return .{
        gain = share * options.gain,
        lowpass_hz = math.lerp(options.lowpass_still_hz, options.lowpass_full_hz, share),
    };
};

/// A place as an ear `distance` away hears it, before the mixer's own distance: nothing from its reach on.
pub const Place.level := fn(place: *Place, options: *Options, blown: f32x3, distance: f32) -> Level {
    let whole := place.reach * REACH_WHOLE;
    let mut level := options.level(blown);
    level.gain *= place.gain * (1.0 - math.smoothstep(whole .. place.reach, distance));
    return level;
};

const Placed := struct {
    place: Place;
    voice: audio.Loop;
};

pub const WindSound := struct {
    /// A loop.
    sound: audio.Sound;
    options: Options = .{};
    is_enabled: b8 = true;
    bed: audio.Loop = .{};
    places: (?Placed)[PLACES_MAX] = .{};
};

const WindSound.loop_make := fn(wind: *WindSound) -> audio.Loop {
    return .{ sound = .some(wind.sound), fade = wind.options.fade, lowpass_glide_ms = wind.options.lowpass_glide_ms };
};

/// The number `place_remove` takes.
pub const WindSound.place_add := fn(wind: *mut WindSound, place: Place) -> Result(u64, union { full; }) {
    for index in 0 .. PLACES_MAX {
        if wind.places[index] is .none {
            wind.places[index] = .some(.{ place, voice = wind.loop_make() });
            return .value(index);
        }
    }
    return .error(.full);
};

pub const WindSound.place_remove := fn(wind: *mut WindSound, index: u64)
requires index < PLACES_MAX
{
    if let .some(placed) := &mut wind.places[index] {
        placed.voice.stop();
    }
    wind.places[index] = .none;
};

/// Once a frame, after the air has moved. Switched off it fades out once and asks the air nothing.
pub const WindSound.update := fn(wind: *mut WindSound, air: *field.Air) {
    if not wind.is_enabled {
        wind.silence();
        return;
    }
    let ear := context.audio.listener().position;
    if wind.bed.sound is .none {
        wind.bed = wind.loop_make();
    }
    let here := wind.options.level(air.sample(ear));
    wind.bed.drive(.{ gain = here.gain * wind.options.bed, lowpass_hz = here.lowpass_hz });
    for slot in wind.places[..] {
        let .some(placed) := slot else {
            continue;
        };
        let place := &placed.place;
        let level := place.level(&wind.options, air.sample(place.position), math.distance(ear, place.position));
        placed.voice.drive(.{ gain = level.gain, lowpass_hz = level.lowpass_hz, place = .point(place.position) });
    }
};

pub const WindSound.silence := fn(wind: *mut WindSound) {
    wind.bed.stop();
    for slot in wind.places[..] {
        if let .some(placed) := slot {
            placed.voice.stop();
        }
    }
};

/// How wind is listed in `context.live`.
pub const WindSound.KIND: live.Kind = .{
    name = "wind sound",
    numbers = .{ .{ name = "places", bound = .refuses }, .{ name = "places heard" } },
    states = .{ "still", "blowing", "off" },
};
const NUMBER_PLACES: u64 = 0;
const NUMBER_HEARD: u64 = 1;

/// Writes it into `object`. Wind is a plain value that a save may copy, so whoever holds it opens the object of the kind
/// `WindSound.KIND` and keeps it beside it, calls this on the same thread after the `update` of a frame, and closes it where
/// the wind ends. "Blowing" is the bed at the ear.
pub const WindSound.show := fn(wind: *WindSound, object: live.Object) {
    let mut placed_count: u64 = 0;
    let mut heard_count: u64 = 0;
    for slot in wind.places[..] {
        let .some(placed) := slot else {
            continue;
        };
        placed_count += 1;
        heard_count += if context.audio.voice_is_playing(placed.voice.voice) { 1 } else { 0 };
    }
    let is_blowing := context.audio.voice_is_playing(wind.bed.voice);
    context.live.state_set(object, if not wind.is_enabled { 2 } else if is_blowing { 1 } else { 0 });
    context.live.capacity_set(object, NUMBER_PLACES, PLACES_MAX);
    context.live.set(object, NUMBER_PLACES, placed_count);
    context.live.set(object, NUMBER_HEARD, heard_count);
};
