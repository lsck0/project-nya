//! Sound: voices at places in the world, buses with effects, music, captions, and what walls do to all of it.
//!
//! ```nya
//! const JUMP := synth.constant(.sound(.{ length_s = 0.2, tone_hz = .{ from = 300.0, to = 700.0 }, tone_gain = 1.0 }));
//!
//! context.audio.play(&JUMP);
//! context.audio.play(&JUMP, .{ place = .point(enemy.position), priority = 1, caption = "a jump" });
//! context.audio.music_play(context.assets.get(THEME), .{ gain = 0.6 });
//! ```
//!
//! Under `app.run` importing it starts the mixer with the assets, updates it once a frame and stops it at the end. Another
//! loop calls `start`, `update` and `stop` itself. A world with places tells it each frame where the ear is,
//! `listener_set`. Without a mixer every call here is safe and silent, so a game never asks whether there is sound, and
//! the captions still come.
//!
//! The mixer runs on the device's thread, where nothing allocates, locks or waits: `engine/audio/realtime` checks that
//! while compiling, and hands that thread a context with no memory in it. The game's side sends it commands and never
//! touches what it plays. Without a device `update` renders the same samples itself, faster than they sound, and
//! `output_hash` is one number for all of them.
//!
//! `voices` lists what plays, with its bus, level, place and what keeps it from being heard; `unheard` lists the plays
//! that got no voice, with the line that asked and why.
//!
//! Nothing here reads into the simulation, so a tick never depends on what is heard. Under hot reload everything stays:
//! the mixer's state lies in its own arena, and only `device_fill` is held by C, through a stub the reload patches.
scope audio;

const app := scope "engine/app";
const arena := scope "std/arena";
const asset := scope "engine/asset";
const container := scope "std/container";
const convert := scope "std/convert";
const decode := scope "engine/audio/decode";
const error := scope "std/error";
const gpu := scope "engine/gpu";
const handle := scope "std/handle";
const hash := scope "std/hash";
const io := scope "std/io";
const list := scope "std/list";
const live := scope "std/live";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const mixer := scope "engine/audio/mixer";
const propagation := scope "engine/audio/propagation";
const random := scope "std/random";
const synth := scope "engine/synth";
const text := scope "std/text";
const time := scope "std/time";

pub const device := scope "engine/audio/device";
pub const effects := scope "engine/audio/effects";
pub const panner := scope "engine/audio/panner";
pub const realtime := scope "engine/audio/realtime";

pub const .{ Device, Format } := device;
pub const .{ Compressor, Echo, Effects, Equalizer, Limiter, Pass, Reverb } := effects;
pub const .{ Bus } := mixer;
pub const .{ Listener, Plane, PlaneListener, Side } := panner;
pub const .{ Environment, Propagation, Ray, RayCaster, Space } := propagation;

pub const VOICES_MAX: u32 = propagation.VOICES_MAX;
pub const CAPTIONS_MAX: u64 = 4;
/// Longer ones are cut at a whole character.
pub const CAPTION_TEXT_BYTES_MAX: u64 = 160;
pub const CAPTION_SPEAKER_BYTES_MAX: u64 = 32;

/// The plays without a voice that are remembered.
pub const UNHEARD_KEPT: u64 = 64;

/// What is kept of the name and of the reason of a play without a voice.
pub const SOUND_NAME_BYTES_MAX: u64 = 64;
pub const REASON_BYTES_MAX: u64 = 96;

/// The most a play may ask for: 60 dB up, as much of a variation, and four octaves of one.
const GAIN_MAX: f32 = 1000.0;
const VARIATION_DB_MAX: f32 = 60.0;
const VARIATION_SEMITONES_MAX: f32 = 48.0;

/// How long a loop that got no voice waits before it asks again.
const LOOP_RETRY_SECONDS: f64 = 0.25;

/// A caption stays at least this long, since a short sound's could not be read.
const CAPTION_SECONDS_MIN: f64 = 2.0;

/// Sounds the mixer has not let go of yet: those that play and those another took the track from.
const OUTSTANDING_MAX: u64 = 256;

/// How the game's speed is held, two octaves and more either way.
const SPEED_MIN: f32 = 0.1;
const SPEED_MAX: f32 = 4.0;

/// What a wall does to a voice's treble arrives over this.
const PATH_GLIDE_MS: f32 = 50.0;

/// Below 60 dB under full level a voice counts as too far to be heard.
const HEARD_MIN: f32 = 0.001;

/// The most one `update` renders without a device.
const CATCH_UP_SECONDS: f64 = 1.0;

/// FNV-1a's own.
const OUTPUT_HASH_START: u64 = 14695981039346656037;

pub const Error := union {
    out_of_memory;
    /// The system plays no sound, in its own words.
    device: String;
    /// Asked for, or given by a device of the program's own: not 1 to 8 channels, or not 8000 to 192000 Hz.
    format: Format;
    /// The bytes are no sound.
    malformed: String;
    /// A sound of no channels, more than eight, or no samples.
    shape: struct { channels: u32; values: u64; };
    too_long;
    /// The decoding thread did not start.
    thread: error.Error;
    /// `start` was called twice, or a sound was added while nothing runs.
    is_running;
    is_not_running;
};

// WHAT IS PLAYED

/// A sound the mixer holds. Removing it leaves the voices that play it alone.
pub const Sound := handle.Handle(Held);

const Held := struct {
    memory: arena.Arena;
    name: String;
    /// Empty for one that is streamed.
    pcm: synth.Pcm = .{};
    /// The file, for one that is streamed.
    bytes: Slice(*u8) = .{};
    /// The file's own frames per second, for one that is streamed: a loop's start is counted in them.
    bytes_rate_hz: u32 = 0;
    /// Voices the mixer still reads it for.
    users: u32 = 0;
    is_removed: b8 = false;
    object: live.Object = .{};
};

pub const Place := union {
    /// Nowhere in particular: as it was recorded.
    centred;
    /// Nowhere either, but to one side, -1 left to 1 right.
    pan: f32;
    /// In a 2D world, heard by the `PlaneListener`.
    flat: f32x2;
    point: f32x3;
};

/// A number out of its range gets no voice, and `unheard` says which. Nothing here stops the program.
pub const Options := struct {
    bus: Bus = .sound;
    /// 0 is silent, 1000 the most.
    gain: f32 = 1.0;
    /// Above 0. 2 is an octave up and twice as fast.
    pitch: f32 = 1.0;
    /// Each play is up to this far off, either way, so that a sound heard often does not wear. At most 60 and 48.
    gain_variation_db: f32 = 0.0;
    pitch_variation_semitones: f32 = 0.0;
    place: Place = .centred;
    is_loop: b8 = false;
    /// Where a loop goes back to.
    loop_start: time.Duration = .{};
    fade_in: time.Duration = .{};
    /// With every voice taken, one of a lower priority gives way.
    priority: s32 = 0;
    /// How big it is to a wall, in world units, `.none` for `Propagation.radius`.
    radius: ?f32 = .none;
    /// 0 is open.
    lowpass_hz: f32 = 0.0;
    /// Shown while it sounds, for players who read them.
    caption: String = "";
    /// Who says it. With one the caption is a subtitle.
    speaker: String = "";
};

/// Why no voice can play it, `.none` where one can.
const Options.refusal := fn(options: *Options) -> ?Reason {
    let radius := options.radius.or(0.0);
    let is_finite := math.is_finite(options.gain) and math.is_finite(options.pitch) and is_place_finite(options.place)
        and math.is_finite(options.gain_variation_db) and math.is_finite(options.pitch_variation_semitones)
        and math.is_finite(options.lowpass_hz) and math.is_finite(radius);
    if not is_finite {
        return .some(.not_finite);
    }
    if options.gain < 0.0 or options.gain > GAIN_MAX {
        return .some(.out_of_range("gain"));
    }
    if options.pitch <= 0.0 {
        return .some(.out_of_range("pitch"));
    }
    if options.gain_variation_db < 0.0 or options.gain_variation_db > VARIATION_DB_MAX {
        return .some(.out_of_range("gain_variation_db"));
    }
    if options.pitch_variation_semitones < 0.0 or options.pitch_variation_semitones > VARIATION_SEMITONES_MAX {
        return .some(.out_of_range("pitch_variation_semitones"));
    }
    if options.lowpass_hz < 0.0 {
        return .some(.out_of_range("lowpass_hz"));
    }
    if radius < 0.0 {
        return .some(.out_of_range("radius"));
    }
    return if options.bus is .master { .some(.wrong_bus) } else { .none };
};

/// Footsteps, hits, anything heard often: `context.audio.play(&STEP, audio.VARIED)`.
pub const VARIED: Options = .{ gain_variation_db = 2.0, pitch_variation_semitones = 1.0 };

/// A sound that plays. One that has ended, or never began, is ignored by every call that takes it.
pub const Voice := struct {
    index: u32 = 0;
    /// 0 for one that never began.
    generation: u32 = 0;
};

/// The next run gives it to another, so no entity holds one.
pub const Voice.IS_OF_ONE_RUN: b8 = true;

/// What a play that got no voice was kept from.
pub const Reason := union {
    /// The player has turned its bus or everything down to nothing. A loop starts all the same, to be there later.
    muted;
    /// The asset is not there yet.
    not_loaded;
    /// Every voice plays, none of a lower priority.
    outranked;
    /// A NaN or an infinity among the options.
    not_finite;
    /// The option that is below or above what it may be.
    out_of_range: String;
    /// Nothing plays on the master bus by itself.
    wrong_bus;
    /// The sound was removed.
    removed;
    /// The samples or the file are no sound that can be played.
    malformed: text.Fixed(REASON_BYTES_MAX);
    /// More than `OUTSTANDING_MAX` sounds started faster than the mixer runs.
    queue_full;
};

const malformed_of := fn(words: String) -> Reason {
    let mut kept: text.Fixed(REASON_BYTES_MAX) = .{};
    kept.set(words);
    return .malformed(kept);
};

pub const Reason.format := fn(
    reason: *Reason,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    switch *reason {
        case .muted: { out.write("muted")!; };
        case .not_loaded: { out.write("not loaded yet")!; };
        case .outranked: { out.write("every voice plays something more important")!; };
        case .not_finite: { out.write("an option is no finite number")!; };
        case .out_of_range(name): { out.write(f"`{name}` is out of its range")!; };
        case .wrong_bus: { out.write("nothing plays on the master bus")!; };
        case .removed: { out.write("the sound was removed")!; };
        case .malformed(words): { out.write(words.view())!; };
        case .queue_full: { out.write("too many sounds at once")!; };
    }
};

/// It holds words of its own, since a sound may be gone long before anybody looks.
pub const Unheard := struct {
    sound: text.Fixed(SOUND_NAME_BYTES_MAX);
    bus: Bus;
    gain: f32;
    place: Place;
    priority: s32;
    reason: Reason;
    site: meta.Location;
    /// Seconds of updates before it.
    at: f64;
};

// CAPTIONS

pub const Caption := struct {
    text: text.Fixed(CAPTION_TEXT_BYTES_MAX);
    speaker: text.Fixed(CAPTION_SPEAKER_BYTES_MAX);
    voice: Voice;
    /// Where it comes from, `.none` for a sound that is nowhere.
    side: ?Side;
    /// Seconds it still stays at least.
    left: f64;
};

pub const Caption.words := fn(caption: *Caption) -> String {
    return caption.text.view();
};

pub const Caption.speaker_words := fn(caption: *Caption) -> String {
    return caption.speaker.view();
};

// THE PLAYER'S SETTINGS

/// What a settings screen offers. The game loads it, hands it over and keeps it.
pub const Player := struct {
    /// 0 to 1, by `Bus`.
    volumes: f32[mixer.BUSES] = .{ 1.0, 1.0, 1.0, 1.0 };
    /// Sounds that are not speech.
    has_captions: b8 = false;
    /// Speech.
    has_subtitles: b8 = true;
    /// Everything in both ears, for a player who hears with one.
    is_mono: b8 = false;
};

/// What the buses do until a game says otherwise: loud moments duck a little, and nothing clips.
const BUS_EFFECTS: Effects[mixer.BUSES] = .{
    .{ compressor = .{ is_enabled = true, threshold_db = -12.0, ratio = 3.0 } },
    .{},
    .{},
    .{ limiter = .{ is_enabled = true } },
};

// THE STATE

/// Reserved for the state and the mixer, not taken from the machine before it is touched.
const STATE_BYTES_MAX: u64 = 64 << 20;

const VOICE: live.Kind = .{
    name = "voice",
    numbers = .{
        .{ name = "gain per mille", is_sampled = false },
        .{ name = "level per mille", measured_only = true },
        .{ name = "let through by walls per mille", measured_only = true },
        .{ name = "doppler per mille of its pitch", measured_only = true },
    },
    states = .{ "playing", "stopping" },
};
const VOICE_GAIN: u64 = 0;
const VOICE_LEVEL: u64 = 1;
const VOICE_WALLS: u64 = 2;
const VOICE_DOPPLER: u64 = 3;
const VOICE_STOPPING: u64 = 1;

/// The mixer and its device, once for the program.
const AUDIO: live.Kind = .{
    name = "audio",
    numbers = .{
        .{ name = "voices", bound = .evicts },
        .{ name = "plays without a voice" },
        .{ name = "voices stolen" },
        .{ name = "commands waiting", bound = .refuses },
        .{ name = "commands refused" },
        .{ name = "stream blocks late" },
        .{ name = "master level per mille" },
        // The device's thread notes these three, and the game's thread writes them here.
        .{ name = "longest device call of a frame", unit = .nanoseconds },
        .{ name = "longest device call per mille of its samples" },
        .{ name = "device calls late" },
    },
    states = .{ "playing", "without a device", "device lost" },
};
const AUDIO_VOICES: u64 = 0;
const AUDIO_UNHEARD: u64 = 1;
const AUDIO_STOLEN: u64 = 2;
const AUDIO_COMMANDS: u64 = 3;
const AUDIO_COMMANDS_REFUSED: u64 = 4;
const AUDIO_UNDERRUNS: u64 = 5;
const AUDIO_LEVEL: u64 = 6;
const AUDIO_CALL: u64 = 7;
const AUDIO_CALL_LOAD: u64 = 8;
const AUDIO_CALLS_LATE: u64 = 9;
const AUDIO_HEADLESS: u64 = 1;
const AUDIO_LOST: u64 = 2;

const SOUND: live.Kind = .{
    name = "sound",
    numbers = .{ .{ name = "bytes", unit = .bytes }, .{ name = "plays" } },
    states = .{ "held", "removed" },
};
const SOUND_BYTES: u64 = 0;
const SOUND_PLAYS: u64 = 1;
const SOUND_REMOVED: u64 = 1;

const Slot := struct {
    is_playing: b8 = false;
    is_stopping: b8 = false;
    is_paused: b8 = false;
    generation: u32 = 0;
    name: String = "";
    options: Options = .{};
    /// The options' own after the variation of this play.
    gain: f32 = 1.0;
    pitch: f32 = 1.0;
    lowpass_hz: f32 = 0.0;
    lowpass_glide_ms: f32 = 0.0;
    doppler: propagation.Doppler = .{};
    /// Last sent.
    control: mixer.Control = .{};
    rate_hz: u32 = 0;
    level: f32 = 0.0;
    began: f64 = 0.0;
    site: meta.Location = .{ file = "", line = 0, column = 0 };
    object: live.Object = .{};
};

/// What the mixer reads for one start, until its event says that it no longer does.
const Outstanding := struct {
    track: u32;
    generation: u32;
    sound: ?Sound;
    stream: ?u32;
    /// Where its samples start, for those the caller holds.
    samples: ?u64;
};

/// Who hears, and what they are shown. It stands beside the state, so that captions come also where nothing can sound.
const Audience := struct {
    player: Player = .{};
    listener: Listener = .{};
    frame: panner.Frame = .{};
    plane_listener: PlaneListener = .{};
    /// The last listener was refused, which the log says once.
    is_refused: b8 = false;
    captions: list.Fixed(Caption, CAPTIONS_MAX) = .{};
};

const State := struct {
    memory: arena.Arena;
    device: *mut Device;
    own_sdl: device.Sdl;
    own_headless: Device;
    mixing: *mut mixer.Mixer;
    streams: decode.Streams = .{};
    sounds: handle.Pool(Held);
    /// Sounds removed whose last voice or stream has not let go yet. Only while there are any does `events_take` walk
    /// the pool for them.
    sounds_removed_count: u64 = 0;
    /// Music last.
    slots: Slot[mixer.TRACKS_MAX] = .{};
    outstanding: list.Fixed(Outstanding, OUTSTANDING_MAX) = .{};
    /// Which of the two music tracks plays or played last.
    music: u32 = 0;
    is_music_paused: b8 = false;

    propagation: Propagation = .{};
    tracer: propagation.Tracer = .{};
    rays: ?*mut RayCaster = .none;
    ear_before: ?f32x3 = .none;
    speed: f32 = 1.0;

    bus_effects: Effects[mixer.BUSES] = BUS_EFFECTS;
    bus_lines: effects.Lines[mixer.BUSES] = .{};
    bus_levels: f32[mixer.BUSES] = .{};
    /// Not told to the mixer yet.
    is_bus_changed: b8[mixer.BUSES] = .{ true, true, true, true };

    /// Memory of voices that still play, freed after the last of them.
    releases: handle.Pool(arena.Arena);
    unheard: container.Ring(Unheard, UNHEARD_KEPT) = .{};
    refused_count: u64 = 0;
    stolen_count: u64 = 0;
    generator: random.Generator;
    /// Seconds of updates.
    now: f64 = 0.0;
    /// Rendered by `update` and `render`, never by a device.
    frames_owed: f64 = 0.0;
    output_hash: u64 = OUTPUT_HASH_START;
    underruns_before: u64 = 0;
    calls_late_before: u64 = 0;
    is_device_lost: b8 = false;
    /// The blocks the mixer had rendered when they last grew, and the seconds since.
    frames_seen: u64 = 0;
    quiet_seconds: f64 = 0.0;
    /// The device does not call, so `update` renders in its place.
    is_taken_over: b8 = false;
    takeover_count: u64 = 0;
    /// The state's own, and the tracer's.
    object: live.Object = .{};
    tracer_object: live.Object = .{};
    /// Who started it.
    site: meta.Location;
};

/// `context.audio`. `device` may be set before the start, by a simulation or a program with loudspeakers of its own.
#context.Field.{ name = "audio" }
pub const Audio := struct {
    device: ?*mut Device = .none;
    state: ?*mut State = .none;
    audience: Audience = .{};
    /// Where the next start goes on counting, so that no `Voice` and no `Sound` of the last run reaches one of the next.
    voice_generation: u32 = 0;
    sound_generation: u32 = 1;
};

pub const StartOptions := struct {
    format: Format = .{};
    /// Never opens a device, whatever the machine has. `Audio.device` set before goes over it.
    is_headless: b8 = false;
    /// `.none` keeps what `player_set` was given last, before the start as well.
    player: ?Player = .none;
    propagation: Propagation = .{};
};

pub const Audio.start := fn(
    audio: *mut Audio,
    options: StartOptions = .{},
    site: meta.Location = meta.caller(),
) -> Result(void, Error) {
    if audio.state is .some(_) {
        return .error(.is_running);
    }
    if let .some(player) := options.player {
        audio.audience.player = player;
    }
    @trace("audio.start") {
        let mut memory := arena.Arena.create(.{ name = "audio", capacity_bytes = STATE_BYTES_MAX }, site)!;
        defer(.error) memory.destroy();
        let state := memory.push_uninitialized(State, 1)!.start;
        state.own_sdl = device.sdl_device();
        state.own_headless = device.headless();
        let output := if let .some(given) := audio.device {
            given
        } else if options.is_headless {
            &mut state.own_headless
        } else {
            &mut state.own_sdl.device
        };
        let format := device_error(output.prepare(output, options.format))!;
        defer(.error) output.stop(output);
        if not mixer.is_format(format.rate_hz, format.channels) {
            return .error(.format(format));
        }
        let mixing := mixer.Mixer.create(&mut memory, format.rate_hz, format.channels)!;
        // Whole before it is stored, since it takes along what `prepare` has written into its place.
        let mut made: State = .{
            memory,
            device = output,
            own_sdl = state.own_sdl,
            own_headless = state.own_headless,
            mixing,
            sounds = .create(.{ name = "audio.sounds", first_generation = audio.sound_generation }),
            releases = .create(.{ name = "audio.releases" }),
            propagation = options.propagation,
            generator = context.random.child("audio"),
            site,
        };
        for slot in made.slots[..] {
            slot.generation = audio.voice_generation;
        }
        *state = made;
        defer(.error) state.sounds.destroy();
        defer(.error) state.releases.destroy();
        state.buses_send(&audio.audience);
        if let .some(begin) := output.start {
            switch state.streams.start() {
                case .value(_): {};
                case .error(failure): { return .error(.thread(failure)); };
            }
            defer(.error) state.streams.stop();
            device_error(begin(output, mixing))!;
        }
        state.device_show();
        state.tracer_object = context.live.open(&propagation.TRACER, "audio", site);
        audio.state = .some(state);
        log.info("sound started", .{ device = output.name, rate_hz = format.rate_hz, channels = format.channels });
    }
};

/// In `context.live`, under the device's name of now.
const State.device_show := fn(state: *mut State) {
    state.object = context.live.open(&AUDIO, state.device.name, state.site);
    context.live.capacity_set(state.object, AUDIO_VOICES, mixer.TRACKS_MAX);
    context.live.state_set(state.object, if state.device.start is .none { AUDIO_HEADLESS } else { 0 });
};

const device_error := fn(answer: Result($T, device.Refused)) -> Result(T, Error) {
    return switch answer {
        case .value(value): { .value(value) };
        case .error(.refused(reason)): { .error(.device(reason)) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
    };
};

/// Cuts everything off. Fade the master bus first for a soft end.
pub const Audio.stop := fn(audio: *mut Audio) {
    let .some(state) := audio.state else {
        return;
    };
    // The device first: from there on nothing reads a sound or a stream.
    state.device.stop(state.device);
    state.streams.stop();
    for slot in state.slots[..] {
        if slot.is_playing {
            context.live.close(slot.object);
        }
    }
    for (_, held) in state.sounds.walk() {
        context.live.close(held.object);
        held.memory.destroy();
    }
    for (waiting, memory) in state.releases.walk() {
        memory.destroy();
        state.releases.free(waiting);
    }
    state.releases.destroy();
    for slot in state.slots[..] {
        audio.voice_generation = math.max(audio.voice_generation, slot.generation);
    }
    state.sounds.destroy();
    // `destroy` leaves it above every generation the pool gave out.
    audio.sound_generation = state.sounds.first_generation;
    context.live.close(state.tracer_object);
    context.live.close(state.object);
    audio.state = .none;
    let mut memory := state.memory;
    memory.destroy();
};

pub const Audio.is_running := fn(audio: *Audio) -> b8 {
    return audio.state is .some(_);
};

#app.System.{ phase = .asset_open, provides = .of(.sound), is_optional = true }
const audio_open := fn() -> Result(void, Error) {
    let mut is_headless := false;
    if let .some(display) := context.windows.display {
        is_headless = display.capabilities.is_headless;
    }
    return context.audio.start(.{ is_headless });
};

/// Once everything has moved and been drawn, so that a voice is where its picture is. It needs no `.sound`: it is what
/// finds the loudspeakers back, and captions come without any.
#app.System.{ phase = .draw_end }
const audio_follow := fn(frame: app.Frame) {
    context.audio.speed_set(app.game_scale());
    context.audio.update(frame.seconds);
};

#app.System.{ phase = .asset_close }
const audio_close := fn() {
    context.audio.stop();
};

// SOUNDS

/// Holds a copy of the samples.
pub const Audio.sound_add := fn(
    audio: *mut Audio,
    name: String,
    pcm: *synth.Pcm,
    site: meta.Location = meta.caller(),
) -> Result(Sound, Error) {
    let .some(state) := audio.state else {
        return .error(.is_not_running);
    };
    let bytes := pcm.values.count * 4;
    if pcm.channels > mixer.CHANNELS_MAX or pcm.values.count < pcm.channels or pcm.values.count % pcm.channels != 0 {
        return .error(.shape(.{ channels = pcm.channels, values = pcm.values.count }));
    }
    let mut memory := arena.Arena.create(.{ name, capacity_bytes = bytes + name.count + SOUND_SPARE_BYTES }, site)!;
    defer(.error) memory.destroy();
    let mut copied := *pcm;
    copied.values = memory.copy(pcm.values)!;
    return state.sound_hold(memory, name, copied, .{}, 0, site);
};

/// Room for alignment beside the samples and the name.
const SOUND_SPARE_BYTES: u64 = 256;

pub const Loading := enum u8 {
    /// Decoded now and held as samples: short sounds, heard often.
    whole;
    /// Held as it is and decoded while it plays: music and speech. `decode.STREAMS_MAX` play at once.
    streamed;
};

/// Holds an encoded sound: OGG, Opus, FLAC, MP3 or WAV. A streamed one keeps its own copy of `bytes`, unless `is_static`:
/// they are the program's own and stay as they are for the whole run.
pub const Audio.sound_add_encoded := fn(
    audio: *mut Audio,
    name: String,
    bytes: Slice(*u8),
    loading: Loading = .whole,
    is_static: b8 = false,
    site: meta.Location = meta.caller(),
) -> Result(Sound, Error) {
    let .some(state) := audio.state else {
        return .error(.is_not_running);
    };
    return switch loading {
        case .whole: { state.sound_add_whole(name, bytes, site) };
        case .streamed: { state.sound_add_streamed(name, bytes, is_static, site) };
    };
};

/// Decoded in an arena that goes at the end, so that the sound's own arena is as big as its samples and holds no
/// buffer of the decoding's growth.
const State.sound_add_whole := fn(
    state: *mut State,
    name: String,
    bytes: Slice(*u8),
    site: meta.Location,
) -> Result(Sound, Error) {
    let mut decoding := arena.Arena.create(
        .{ name, capacity_bytes = decode.WHOLE_BYTES_MAX + SOUND_SPARE_BYTES },
        site,
    )!;
    defer decoding.destroy();
    let mut pcm: synth.Pcm = .{};
    @trace("audio.decode") {
        let decoded := decode_error(decode.whole(bytes, &mut decoding))!;
        pcm = .{ values = decoded.values, rate_hz = decoded.rate_hz, channels = decoded.channels };
    }
    let capacity_bytes := pcm.values.count * 4 + name.count + SOUND_SPARE_BYTES;
    let mut memory := arena.Arena.create(.{ name, capacity_bytes }, site)!;
    defer(.error) memory.destroy();
    pcm.values = memory.copy(pcm.values)!;
    return state.sound_hold(memory, name, pcm, .{}, 0, site);
};

const State.sound_add_streamed := fn(
    state: *mut State,
    name: String,
    bytes: Slice(*u8),
    is_static: b8,
    site: meta.Location,
) -> Result(Sound, Error) {
    // Opened once here, so that a broken file is refused now and not in the middle of a scene. Its rate is what a
    // loop's start is counted in, so `source_open` does not open the file for it at every play.
    let mut decoder := decode_error(decode.Decoder.open(bytes))!;
    decoder.close();
    let copied_bytes := if is_static { 0 } else { bytes.count };
    let mut memory := arena.Arena.create(
        .{ name, capacity_bytes = copied_bytes + name.count + SOUND_SPARE_BYTES },
        site,
    )!;
    defer(.error) memory.destroy();
    let mut kept: Slice(*u8) = bytes;
    if not is_static {
        kept = memory.copy(bytes)!;
    }
    return state.sound_hold(memory, name, .{}, kept, decoder.rate_hz, site);
};

/// Frees `memory` once no voice reads samples in it, at the latest with `stop`. The voices that do fade out. For samples
/// played with `play(&pcm)` that do not live as long as the program.
pub const Audio.memory_release := fn(audio: *mut Audio, memory: arena.Arena) {
    let mut given := memory;
    let .some(state) := audio.state else {
        given.destroy();
        return;
    };
    for started in state.outstanding.view() {
        if started.reads(&given) {
            audio.voice_stop(.{ index = started.track, generation = started.generation });
        }
    }
    if not state.is_read(&given) {
        given.destroy();
        return;
    }
    if state.releases.insert(given) is .error(_) {
        // The machine has no memory left for a row of a list. Better never freed than freed under the mixer.
        log.error(
            "no memory is left to note an arena its voices still read, so it stays",
            .{ bytes = given.reservation.bytes.count },
        );
    }
};

const Outstanding.reads := fn(started: *Outstanding, memory: *arena.Arena) -> b8 {
    let bytes := memory.reservation.bytes;
    let from := meta.address(bytes.start);
    let .some(at) := started.samples else {
        return false;
    };
    return at >= from and at < from + bytes.count;
};

const State.is_read := fn(state: *State, memory: *arena.Arena) -> b8 {
    for started in state.outstanding.view() {
        if started.reads(memory) {
            return true;
        }
    }
    return false;
};

const decode_error := fn(answer: Result($T, decode.Error)) -> Result(T, Error) {
    return switch answer {
        case .value(value): { .value(value) };
        case .error(.malformed(reason)): { .error(.malformed(reason)) };
        case .error(.empty): { .error(.malformed("a sound without samples")) };
        case .error(.too_long): { .error(.too_long) };
        case .error(.too_many_streams): { .error(.malformed("too many streams play")) };
        case .error(.out_of_memory): { .error(.out_of_memory) };
    };
};

const State.sound_hold := fn(
    state: *mut State,
    memory: arena.Arena,
    name: String,
    pcm: synth.Pcm,
    bytes: Slice(*u8),
    bytes_rate_hz: u32,
    site: meta.Location,
) -> Result(Sound, Error) {
    let mut own := memory;
    let words := own.copy(name.bytes())!;
    let kept := text.from_utf8(words).or("");
    let object := context.live.open(&SOUND, name, site);
    context.live.set(object, SOUND_BYTES, pcm.values.count * 4 + bytes.count);
    let held: Held = .{ memory = own, name = kept, pcm, bytes, bytes_rate_hz, object };
    return switch state.sounds.insert(held, site) {
        case .value(sound): { .value(sound) };
        case .error(_): {
            context.live.close(object);
            .error(.out_of_memory)
        };
    };
};

/// What plays it plays on to its end, and the samples go after that.
pub const Audio.sound_remove := fn(audio: *mut Audio, sound: Sound) {
    let .some(state) := audio.state else {
        return;
    };
    if not state.sounds.contains(sound) {
        return;
    }
    let held := state.sounds.get(sound);
    if held.is_removed {
        return;
    }
    held.is_removed = true;
    state.sounds_removed_count += 1;
    context.live.state_set(held.object, SOUND_REMOVED);
    state.sound_free(sound);
};

/// The last of a removal and the voices to let go of it.
const State.sound_free := fn(state: *mut State, sound: Sound) {
    let held := state.sounds.get(sound);
    if not held.is_removed or held.users > 0 or state.streams.is_busy(held.bytes) {
        return;
    }
    context.live.close(held.object);
    let mut memory := held.memory;
    state.sounds.free(sound);
    state.sounds_removed_count -= 1;
    memory.destroy();
};

/// A sound file of the program: `const THEME := asset.named(audio.Clip, "theme.ogg", .{ loading = .streamed });`
pub const Clip := struct {
    sound: ?Sound = .none;
    pcm: synth.Pcm = .{};
    bytes: Slice(*u8) = .{};
    /// Whether `bytes` are the program's own, which stay: an embedded file. Else they lie in the loader's staging and
    /// the sound takes its own copy, in `upload`.
    is_static: b8 = false;
    name: String = "";
};

pub const Clip.Options := struct {
    loading: Loading = .whole;
};

pub const Clip.Facts := struct {
    bytes: u64 = 0;
};

pub const Clip.asset_name: String = "sound";

/// No decoder runs while compiling, so this knows the file only by its first bytes.
pub const Clip.check := fn(bytes: Slice(*u8), options: *Clip.Options) -> Result(Clip.Facts, String) {
    _ = options;
    for magic in String[_].{ "OggS", "fLaC", "RIFF", "ID3" } {
        if text.starts_with(bytes, magic.bytes()) {
            return .value(.{ bytes = bytes.count });
        }
    }
    // An MP3 without a tag starts with eleven set bits.
    if bytes.count > 2 and bytes[0] == 0xFF and bytes[1] >= 0xE0 {
        return .value(.{ bytes = bytes.count });
    }
    return .error("this is no OGG, Opus, FLAC, WAV or MP3 file");
};

pub const Clip.decode := fn(
    loading: *mut asset.Loading,
    options: *Clip.Options,
    _: ?*Clip.Facts,
) -> Result(Clip, asset.Failure) {
    if options.loading is .streamed {
        // Not copied here: `upload` makes the one copy, from the staging that is still there, unless the bytes stay.
        return .value(.{ bytes = loading.bytes, is_static = loading.is_static, name = loading.path });
    }
    return switch decode.whole(loading.bytes, loading.staging) {
        case .value(whole): {
            .value(
                .{
                    pcm = .{ values = whole.values, rate_hz = whole.rate_hz, channels = whole.channels },
                    name = loading.path,
                },
            )
        };
        case .error(.out_of_memory): { .error(.out_of_memory) };
        case .error(failure): { .error(loading.malformed(f"{failure:?}")) };
    };
};

/// Hands the samples to the mixer. A program without sound has the clip and never hears it.
pub const Clip.upload := fn(clip: *mut Clip, _: *mut asset.Uploads) -> Result(void, asset.Failure) {
    // The bytes lie in the loader's staging, which goes after this, so the clip lets go of them whatever happens.
    let bytes := clip.bytes;
    clip.bytes = .{};
    if not context.audio.is_running() {
        return;
    }
    let added := if bytes.count > 0 {
        context.audio.sound_add_encoded(clip.name, bytes, .streamed, clip.is_static)
    } else {
        context.audio.sound_add(clip.name, &clip.pcm)
    };
    // The samples lay in the loader's own memory, which goes now.
    clip.pcm = .{};
    switch added {
        case .value(sound): { clip.sound = .some(sound); };
        case .error(.out_of_memory): { return .error(.out_of_memory); };
        case .error(failure): { return .error(.malformed(f"{failure:?}")); };
    }
};

/// A reload lands here too: voices of the old version play on to their end.
pub const Clip.release := fn(clip: *mut Clip, _: ?*mut gpu.Device) {
    if let .some(sound) := clip.sound {
        context.audio.sound_remove(sound);
        clip.sound = .none;
    }
};

// PLAYING

const Playable := struct {
    name: String;
    source: mixer.Source = .{};
    sound: ?Sound = .none;
    stream: ?u32 = .none;
    is_loop: b8 = false;
};

/// The samples stay where they are for as long as the voice plays: a constant of `synth.constant` always does, and an
/// arena goes back with `memory_release`.
pub const Audio.play := fn(
    audio: *mut Audio,
    pcm: *synth.Pcm,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Voice {
    return audio.play_any(playable_of(pcm), options, .none, site);
};

const playable_of := fn(pcm: *synth.Pcm) -> Playable {
    return .{
        name = "samples",
        source = .{ values = pcm.values, channels = pcm.channels, rate_hz = pcm.rate_hz },
        is_loop = pcm.is_loop,
    };
};

pub const Audio.play := fn(
    audio: *mut Audio,
    sound: Sound,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Voice {
    return audio.play_any(.{ name = "", sound = .some(sound) }, options, .none, site);
};

/// `context.audio.play(context.assets.get(THEME))`
pub const Audio.play := fn(
    audio: *mut Audio,
    clip: ?*Clip,
    options: Options = .{},
    site: meta.Location = meta.caller(),
) -> Voice {
    if let .some(loaded) := clip and let .some(sound) := loaded.sound {
        return audio.play(sound, options, site);
    }
    let name := if let .some(loaded) := clip { loaded.name } else { "an asset" };
    audio.audience.caption_add(&options, .{});
    audio.unheard_keep(name, &options, .not_loaded, site);
    return .{};
};

/// `track` is a music track to take, or `.none` for a voice. What `is_repeat` asks again is not listed a second time.
const Audio.play_any := fn(
    audio: *mut Audio,
    given: Playable,
    options: Options,
    track: ?u32,
    site: meta.Location,
    is_repeat: b8 = false,
) -> Voice {
    let refusal := options.refusal();
    let .some(state) := audio.state else {
        if refusal is .none {
            audio.audience.caption_add(&options, .{});
        }
        return .{};
    };
    let mut playable := given;
    if let .some(sound) := given.sound {
        if state.sounds.contains(sound) {
            playable.name = state.sounds.get(sound).name;
            playable.is_loop = state.sounds.get(sound).pcm.is_loop;
        }
    }
    if let .some(reason) := refusal {
        if not is_repeat {
            audio.unheard_keep(playable.name, &options, reason, site);
        }
        return .{};
    }
    return switch state.voice_begin(&audio.audience, &mut playable, options, track, site) {
        case .value(voice): {
            audio.audience.caption_add(&options, voice);
            voice
        };
        case .error(reason): {
            // Read whether or not it is heard.
            audio.audience.caption_add(&options, .{});
            // A stream that was opened for it has nobody to close it.
            if let .some(stream) := playable.stream {
                state.streams.close(stream);
            }
            if not is_repeat {
                audio.unheard_keep(playable.name, &options, reason, site);
            }
            .{}
        };
    };
};

const Audio.unheard_keep := fn(
    audio: *mut Audio,
    name: String,
    options: *Options,
    reason: Reason,
    site: meta.Location,
) {
    let .some(state) := audio.state else {
        return;
    };
    let mut kept: text.Fixed(SOUND_NAME_BYTES_MAX) = .{};
    kept.set(name);
    _ = state.unheard.push_overwriting(
        .{
            sound = kept,
            bus = options.bus,
            gain = options.gain,
            place = options.place,
            priority = options.priority,
            reason,
            site,
            at = state.now,
        },
    );
    state.refused_count += 1;
    log.count("audio.unheard", 1);
    switch reason {
        // Part of every game, so they are listed and not logged.
        case .muted, .outranked, .not_loaded: {};
        case _: { log.warn("a sound was not played", .{ sound = name, reason = f"{reason}", site = f"{site}" }); };
    }
};

const is_place_finite := fn(place: Place) -> b8 {
    return switch place {
        case .centred: { true };
        case .pan(pan): { math.is_finite(pan) };
        case .flat(at): { math.is_finite(at) };
        case .point(at): { math.is_finite(at) };
    };
};

/// The options have passed `refusal`.
const State.voice_begin := fn(
    state: *mut State,
    audience: *Audience,
    playable: *mut Playable,
    options: Options,
    track: ?u32,
    site: meta.Location,
) -> Result(Voice, Reason) {
    let is_loop := options.is_loop or playable.is_loop;
    if audience.volume(options.bus) <= 0.0 and not is_loop {
        return .error(.muted);
    }
    // Asked before anything is taken: a voice that gives way must not go for a start that then finds no room.
    if state.outstanding.count == OUTSTANDING_MAX or state.mixing.commands.is_full() {
        return .error(.queue_full);
    }
    let index := if let .some(taken) := track {
        taken
    } else {
        let .some(found) := state.slot_find(options.priority) else {
            return .error(.outranked);
        };
        found
    };
    state.source_open(playable, &options, is_loop)!;
    let slot := &mut state.slots[index];
    if slot.is_playing {
        if track is .none {
            state.stolen_count += 1;
            log.count("audio.stolen", 1);
        }
        context.live.close(slot.object);
    }

    let mut gain := options.gain;
    let mut pitch := options.pitch;
    if options.gain_variation_db > 0.0 {
        let decibels := state.generator.range(-options.gain_variation_db ..= options.gain_variation_db);
        gain *= panner.decibels_gain(decibels);
    }
    if options.pitch_variation_semitones > 0.0 {
        let most := options.pitch_variation_semitones;
        pitch *= synth.semitones_ratio(state.generator.range(-most ..= most));
    }
    // 0 is a voice that never began.
    let generation := math.max(slot.generation +% 1, 1);
    *slot = .{
        is_playing = true,
        generation,
        name = playable.name,
        options,
        gain,
        pitch,
        lowpass_hz = options.lowpass_hz,
        rate_hz = playable.source.rate_hz,
        began = state.now,
        site,
        object = context.live.open(&VOICE, playable.name, site),
    };
    slot.options.is_loop = is_loop;
    // The words belong to the caller, and the caption has its copy.
    slot.options.caption = "";
    slot.options.speaker = "";
    if index < VOICES_MAX {
        state.tracer.paths[index] = .{};
    }
    slot.control = state.control_of(audience, index);

    let is_stream := playable.source.stream is .some(_);
    let start: mixer.Start = .{
        track = index,
        generation,
        bus = options.bus,
        source = playable.source,
        loop_frame = if is_loop and not is_stream { .some(state.loop_frame(playable, &options)) } else { .none },
        fade_in_frames = frames_in(state.mixing.rate_hz, options.fade_in),
        control = slot.control,
    };
    let samples: ?u64 = if playable.sound is .none {
        .some(meta.address(playable.source.values.start))
    } else {
        .none
    };
    let started: Outstanding = .{
        track = index,
        generation,
        sound = playable.sound,
        stream = playable.stream,
        samples,
    };
    if state.mixing.commands.push(.start(start)) is .error(_) or state.outstanding.push(started) is .error(_) {
        meta.trap(.unreachable, "there was room above");
    }
    if let .some(sound) := playable.sound {
        let held := state.sounds.get(sound);
        held.users += 1;
        context.live.add(held.object, SOUND_PLAYS);
    }
    log.count("audio.played", 1);
    return .value(.{ index, generation });
};

/// Finds the samples, and opens the stream of a sound that is not held as samples.
const State.source_open := fn(
    state: *mut State,
    playable: *mut Playable,
    options: *Options,
    is_loop: b8,
) -> Result(void, Reason) {
    let .some(sound) := playable.sound else {
        // The mixer reads it as it is, on a thread that cannot refuse it.
        let source := &playable.source;
        if source.channels == 0 or source.channels > mixer.CHANNELS_MAX or source.rate_hz == 0 {
            return .error(malformed_of(f"samples of {source.channels} channels at {source.rate_hz} Hz"));
        }
        if source.values.count == 0 or source.values.count % source.channels != 0 {
            return .error(malformed_of(f"{source.values.count} samples for {source.channels} channels"));
        }
        return;
    };
    if not state.sounds.contains(sound) or state.sounds.get(sound).is_removed {
        return .error(.removed);
    }
    let held := state.sounds.get(sound);
    if held.bytes.count == 0 {
        playable.source = .{ values = held.pcm.values, channels = held.pcm.channels, rate_hz = held.pcm.rate_hz };
        return;
    }
    // A loop's start is in the file's own frames, whose rate `sound_add_streamed` found when it opened the file.
    let loop_frame := if is_loop { .some(frames_in(held.bytes_rate_hz, options.loop_start)) } else { .none };
    switch state.streams.open(held.bytes, .{ name = held.name, loop_frame }) {
        case .value(opened): {
            playable.stream = .some(opened.index);
            playable.source = .{ stream = .some(opened.queue), channels = opened.channels, rate_hz = opened.rate_hz };
        };
        case .error(failure): { return .error(malformed_of(f"{failure:?}")); };
    }
};

const State.loop_frame := fn(_: *State, playable: *Playable, options: *Options) -> u64 {
    let frames := playable.source.values.count / playable.source.channels;
    return math.min(frames_in(playable.source.rate_hz, options.loop_start), frames - 1);
};

const frames_in := fn(rate_hz: u32, duration: time.Duration) -> u64 {
    return convert.round_nearest(u64, math.max(duration.seconds(), 0.0) * rate_hz);
};

/// A free voice, or the one of the lowest priority if that is under `priority`.
const State.slot_find := fn(state: *State, priority: s32) -> ?u32 {
    let mut lowest: u32 = 0;
    for index in 0 .. VOICES_MAX {
        if not state.slots[index].is_playing {
            return .some(index);
        }
        if state.slots[index].options.priority < state.slots[lowest].options.priority {
            lowest = index;
        }
    }
    return if state.slots[lowest].options.priority < priority { .some(lowest) } else { .none };
};

// A VOICE THAT PLAYS

const Audio.slot := fn(audio: *mut Audio, voice: Voice) -> ?*mut Slot {
    let .some(state) := audio.state else {
        return .none;
    };
    if voice.generation == 0 or voice.index >= mixer.TRACKS_MAX {
        return .none;
    }
    let slot := &mut state.slots[voice.index];
    return if slot.is_playing and slot.generation == voice.generation { .some(slot) } else { .none };
};

/// Also while it fades out.
pub const Audio.voice_is_playing := fn(audio: *mut Audio, voice: Voice) -> b8 {
    return audio.slot(voice) is .some(_);
};

// Each of these is heard from the next `update`, all of one frame at once and without a step.

pub const Audio.voice_gain_set := fn(audio: *mut Audio, voice: Voice, gain: f32)
requires math.is_finite(gain) and gain >= 0.0
{
    if let .some(slot) := audio.slot(voice) {
        slot.gain = math.min(gain, GAIN_MAX);
    }
};

pub const Audio.voice_pitch_set := fn(audio: *mut Audio, voice: Voice, pitch: f32)
requires math.is_finite(pitch) and pitch > 0.0
{
    if let .some(slot) := audio.slot(voice) {
        slot.pitch = pitch;
    }
};

pub const Audio.voice_place_set := fn(audio: *mut Audio, voice: Voice, place: Place)
requires is_place_finite(place)
{
    if let .some(slot) := audio.slot(voice) {
        slot.options.place = place;
    }
};

/// 0 Hz opens it. A wall in the way filters as well, and the lower of the two is heard.
pub const Audio.voice_lowpass_set := fn(audio: *mut Audio, voice: Voice, lowpass_hz: f32, glide_ms: f32 = 50.0)
requires math.is_finite(lowpass_hz) and lowpass_hz >= 0.0 and math.is_finite(glide_ms) and glide_ms >= 0.0
{
    if let .some(slot) := audio.slot(voice) {
        slot.lowpass_hz = lowpass_hz;
        slot.lowpass_glide_ms = glide_ms;
    }
};

pub const Audio.voice_pause_set := fn(audio: *mut Audio, voice: Voice, is_paused: b8) {
    if let .some(slot) := audio.slot(voice) {
        slot.is_paused = is_paused;
    }
};

/// Without a fade it still takes the 3 ms that keep it from clicking. Asked again, the shorter fade holds. A stop is never
/// lost, however busy the mixer is.
pub const Audio.voice_stop := fn(audio: *mut Audio, voice: Voice, fade_out: time.Duration = .{}) {
    let .some(state) := audio.state else {
        return;
    };
    let .some(slot) := audio.slot(voice) else {
        return;
    };
    state.mixing.stop(voice.index, voice.generation, frames_in(state.mixing.rate_hz, fade_out));
    slot.is_stopping = true;
    context.live.state_set(slot.object, VOICE_STOPPING);
};

/// Every sound of the world and the interface. Music plays on.
pub const Audio.sounds_stop := fn(audio: *mut Audio, fade_out: time.Duration = .{}) {
    let .some(state) := audio.state else {
        return;
    };
    for index in 0 .. VOICES_MAX {
        audio.voice_stop(.{ index, generation = state.slots[index].generation }, fade_out);
    }
};

/// A looping sound that comes and goes with a level: an engine, rain, a scrape. `drive` it once a frame.
pub const Loop := struct {
    sound: ?Sound = .none;
    options: Options = .{ is_loop = true };
    /// How long it takes to come and to go.
    fade: time.Duration = time.milliseconds(120);
    lowpass_glide_ms: f32 = 50.0;
    voice: Voice = .{};
    /// What the voice plays.
    source: LoopSource = .none;
    /// When it last got no voice, in seconds of updates. It asks again after a while and not every frame.
    refused_at: ?f64 = .none;
};

const LoopSource := union {
    none;
    sound: Sound;
    /// The address of samples the caller holds.
    samples: u64;
};

/// One that is no finite number leaves a voice that plays as it is.
pub const Drive := struct {
    /// 0 ends it, and the next above starts it again.
    gain: f32;
    pitch: f32 = 1.0;
    lowpass_hz: f32 = 0.0;
    place: Place = .centred;
};

pub const Loop.drive := fn(loop_: *mut Loop, to: Drive, site: meta.Location = meta.caller()) {
    if let .some(sound) := loop_.sound {
        loop_.follow(.{ name = "", sound = .some(sound) }, to, site);
    }
};

/// The same for samples the caller holds, in place of `sound`.
pub const Loop.drive := fn(loop_: *mut Loop, pcm: *synth.Pcm, to: Drive, site: meta.Location = meta.caller()) {
    loop_.follow(playable_of(pcm), to, site);
};

/// Another source than the last fades in as the one before fades out.
const Loop.follow := fn(loop_: *mut Loop, playable: Playable, to: Drive, site: meta.Location) {
    if to.gain <= 0.0 {
        loop_.stop();
        return;
    }
    let audio := &mut context.audio;
    let source: LoopSource = if let .some(sound) := playable.sound {
        .sound(sound)
    } else {
        .samples(meta.address(playable.source.values.start))
    };
    if source != loop_.source {
        loop_.stop();
        loop_.source = source;
    }
    let mut options := loop_.options;
    options.is_loop = true;
    options.gain = to.gain;
    options.pitch = to.pitch;
    options.lowpass_hz = to.lowpass_hz;
    options.place = to.place;
    options.fade_in = loop_.fade;
    if audio.voice_is_playing(loop_.voice) {
        if options.refusal() is .none {
            audio.voice_gain_set(loop_.voice, to.gain);
            audio.voice_pitch_set(loop_.voice, to.pitch);
            audio.voice_place_set(loop_.voice, to.place);
            audio.voice_lowpass_set(loop_.voice, to.lowpass_hz, loop_.lowpass_glide_ms);
        }
        return;
    }
    let mut now: f64 = 0.0;
    if let .some(state) := audio.state {
        now = state.now;
        // A mixer that was started again counts its time from the front.
        if let .some(at) := loop_.refused_at and now >= at and now - at < LOOP_RETRY_SECONDS {
            return;
        }
    }
    loop_.voice = audio.play_any(playable, options, .none, site, loop_.refused_at is .some(_));
    loop_.refused_at = if loop_.voice.generation > 0 { .none } else { .some(now) };
};

pub const Loop.stop := fn(loop_: *mut Loop) {
    context.audio.voice_stop(loop_.voice, loop_.fade);
    loop_.voice = .{};
    loop_.refused_at = .none;
};

// MUSIC

pub const MusicOptions := struct {
    gain: f32 = 1.0;
    is_loop: b8 = true;
    /// An intro ends here: the loop goes back to it, not to the start.
    loop_start: time.Duration = .{};
    /// In place of whatever plays. Under `crossfade` both take this long.
    fade_in: time.Duration = .{};
    is_crossfade: b8 = false;
};

/// One piece at a time. `is_crossfade` lets the one before fade out under the new one, which begins at its start.
pub const Audio.music_play := fn(
    audio: *mut Audio,
    sound: Sound,
    options: MusicOptions = .{},
    site: meta.Location = meta.caller(),
) -> Voice {
    return audio.music_play_any(.{ name = "", sound = .some(sound) }, options, site);
};

/// The samples stay where they are for as long as they play.
pub const Audio.music_play := fn(
    audio: *mut Audio,
    pcm: *synth.Pcm,
    options: MusicOptions = .{},
    site: meta.Location = meta.caller(),
) -> Voice {
    return audio.music_play_any(playable_of(pcm), options, site);
};

pub const Audio.music_play := fn(
    audio: *mut Audio,
    clip: ?*Clip,
    options: MusicOptions = .{},
    site: meta.Location = meta.caller(),
) -> Voice {
    if let .some(loaded) := clip and let .some(sound) := loaded.sound {
        return audio.music_play(sound, options, site);
    }
    return audio.play(clip, .{ bus = .music, gain = options.gain }, site);
};

const Audio.music_play_any := fn(
    audio: *mut Audio,
    playable: Playable,
    options: MusicOptions,
    site: meta.Location,
) -> Voice {
    let .some(state) := audio.state else {
        return .{};
    };
    let before := state.music_voice();
    let is_crossing := options.is_crossfade and audio.voice_is_playing(before);
    // On its own track it takes the place of the old piece as it starts.
    let track := if is_crossing { 1 - state.music } else { state.music };
    let played := audio.play_any(
        playable,
        .{
            bus = .music,
            gain = options.gain,
            is_loop = options.is_loop,
            loop_start = options.loop_start,
            fade_in = options.fade_in,
        },
        .some(VOICES_MAX + track),
        site,
    );
    // The old piece plays on where the new one cannot be played.
    if played.generation > 0 {
        state.music = track;
        state.is_music_paused = false;
        let fade_out := if is_crossing { options.fade_in } else { .{} };
        for other in VOICES_MAX .. mixer.TRACKS_MAX {
            if other != played.index {
                audio.voice_stop(.{ index = other, generation = state.slots[other].generation }, fade_out);
            }
        }
    }
    return played;
};

const State.music_voice := fn(state: *State) -> Voice {
    let index := VOICES_MAX + state.music;
    return .{ index, generation = state.slots[index].generation };
};

/// The piece that plays, for a pitch, a filter or its place in `voices`.
pub const Audio.music_voice := fn(audio: *Audio) -> Voice {
    let .some(state) := audio.state else {
        return .{};
    };
    return state.music_voice();
};

pub const Audio.music_stop := fn(audio: *mut Audio, fade_out: time.Duration = .{}) {
    let .some(state) := audio.state else {
        return;
    };
    for track in VOICES_MAX .. mixer.TRACKS_MAX {
        audio.voice_stop(.{ index = track, generation = state.slots[track].generation }, fade_out);
    }
};

/// It goes on from the same place.
pub const Audio.music_pause_set := fn(audio: *mut Audio, is_paused: b8) {
    let .some(state) := audio.state else {
        return;
    };
    state.is_music_paused = is_paused;
    for track in VOICES_MAX .. mixer.TRACKS_MAX {
        state.slots[track].is_paused = is_paused;
    }
};

/// False while it is paused.
pub const Audio.music_is_playing := fn(audio: *mut Audio) -> b8 {
    let .some(state) := audio.state else {
        return false;
    };
    return not state.is_music_paused and audio.voice_is_playing(state.music_voice());
};

// THE EAR

/// Refused, with a line in the log, where forward is no direction or a number is not finite: the ear then stays as it was.
pub const Audio.listener_set := fn(audio: *mut Audio, listener: Listener) {
    let audience := &mut audio.audience;
    let frame := if math.is_finite(listener.position) { listener.frame(&audience.frame) } else { .none };
    let .some(found) := frame else {
        // Once, since it is set in every frame.
        if not audience.is_refused {
            log.error(
                "a listener that is nowhere or looks nowhere is not taken",
                .{ position = listener.position, forward = listener.forward, up = listener.up },
            );
        }
        audience.is_refused = true;
        return;
    };
    audience.is_refused = false;
    audience.listener = listener;
    audience.frame = found;
};

pub const Audio.listener := fn(audio: *Audio) -> Listener {
    return audio.audience.listener;
};

pub const Audio.plane_listener_set := fn(audio: *mut Audio, listener: PlaneListener)
requires math.is_finite(listener.position)
{
    audio.audience.plane_listener = listener;
};

pub const Audio.plane_listener := fn(audio: *Audio) -> PlaneListener {
    return audio.audience.plane_listener;
};

/// How fast the game runs. The sound bus slows and deepens with it; music and the interface do not. A NaN is 1.
/// Under `app.run` it follows `app.game_scale` every frame, so only a program with a loop of its own calls this.
pub const Audio.speed_set := fn(audio: *mut Audio, speed: f32) {
    if let .some(state) := audio.state {
        state.speed = if math.is_nan(speed) { 1.0 } else { math.clamp(speed, SPEED_MIN ..= SPEED_MAX) };
    }
};

/// Who answers the rays, `.none` to stop. It stays where it is until then.
pub const Audio.rays_set := fn(audio: *mut Audio, caster: ?*mut RayCaster) {
    if let .some(state) := audio.state {
        state.rays = caster;
        state.tracer.reset();
        state.is_bus_changed[meta.enum_value(Bus.sound)] = true;
    }
};

pub const Audio.propagation_set := fn(audio: *mut Audio, settings: Propagation) {
    let .some(state) := audio.state else {
        return;
    };
    if state.propagation.space != settings.space or not settings.is_enabled {
        state.tracer.reset();
        state.ear_before = .none;
        for slot in state.slots[..] {
            slot.doppler = .{};
        }
    }
    state.propagation = settings;
    state.is_bus_changed[meta.enum_value(Bus.sound)] = true;
};

pub const Audio.propagation := fn(audio: *Audio) -> Propagation {
    return if let .some(state) := audio.state { state.propagation } else { .{} };
};

/// The room round the ear, as its rays see it.
pub const Audio.environment := fn(audio: *Audio) -> Environment {
    return if let .some(state) := audio.state { state.tracer.environment } else { .{} };
};

// THE BUSES

/// A number out of its range is brought into it, `effects.Effects.bounded`.
pub const Audio.effects_set := fn(audio: *mut Audio, bus: Bus, chosen: Effects) {
    if let .some(state) := audio.state {
        state.bus_effects[meta.enum_value(bus)] = chosen.bounded();
        state.is_bus_changed[meta.enum_value(bus)] = true;
    }
};

pub const Audio.effects := fn(audio: *Audio, bus: Bus) -> Effects {
    return if let .some(state) := audio.state { state.bus_effects[meta.enum_value(bus)] } else { .{} };
};

pub const Audio.player_set := fn(audio: *mut Audio, player: Player) {
    audio.audience.player = player;
    if let .some(state) := audio.state {
        state.is_bus_changed = .{ true, true, true, true };
    }
};

pub const Audio.player := fn(audio: *Audio) -> Player {
    return audio.audience.player;
};

/// What the player leaves of a bus. A NaN from a broken settings file is silence and not noise.
const Audience.volume := fn(audience: *Audience, bus: Bus) -> f32 {
    let own := audience.player.volumes[meta.enum_value(bus)];
    let all := audience.player.volumes[meta.enum_value(Bus.master)];
    let both := if bus is .master { all } else { own * all };
    return if math.is_nan(both) { 0.0 } else { math.clamp(both, 0.0 ..= 1.0) };
};

/// Whether the room is measured, and so drives the sound bus.
const State.has_room := fn(state: *State) -> b8 {
    return state.propagation.is_enabled and state.propagation.has_environment and state.rays is .some(_);
};

/// Tells the mixer what has changed about the buses. The memory an effect needs is taken here, on the game's thread.
const State.buses_send := fn(state: *mut State, audience: *Audience) {
    for index in 0 .. mixer.BUSES {
        if not state.is_bus_changed[index] {
            continue;
        }
        let bus := Bus.from_value(convert.exact(u8, index)).or(.master);
        let mut settings: effects.Settings = .{
            effects = state.bus_effects[index],
            is_mono = audience.player.is_mono and bus is .master,
        };
        if bus is .sound and state.has_room() {
            settings.effects.reverb = state.tracer.environment.reverb;
            settings.reflections = state.tracer.reflections;
        }
        if state.bus_lines[index].ensure(&settings, &mut state.memory) is .error(_) {
            log.warn("no memory for the effects of a bus", .{ bus });
            continue;
        }
        settings.lines = state.bus_lines[index];
        // The master's volume stands on the master alone.
        let own := audience.player.volumes[index];
        let gain := if math.is_nan(own) { 0.0 } else { math.clamp(own, 0.0 ..= 1.0) };
        // A full queue keeps the mark, so the next update sends it again.
        state.is_bus_changed[index] = state.mixing.settings.push(.{ bus, gain, settings }) is .error(_);
    }
};

// CAPTIONS

const Audience.caption_add := fn(audience: *mut Audience, options: *Options, voice: Voice) {
    let is_speech := options.speaker.count > 0;
    let is_wanted := if is_speech { audience.player.has_subtitles } else { audience.player.has_captions };
    if options.caption.count == 0 or not is_wanted {
        return;
    }
    let mut caption: Caption = .{
        text = .{},
        speaker = .{},
        voice,
        side = audience.side_of(options.place),
        left = CAPTION_SECONDS_MIN,
    };
    caption.text.set(options.caption);
    caption.speaker.set(options.speaker);
    // The same words again stay where they stand.
    for shown in audience.captions.view() {
        if shown.text == caption.text and shown.speaker == caption.speaker {
            *shown = caption;
            return;
        }
    }
    if audience.captions.count == CAPTIONS_MAX {
        _ = audience.captions.remove(0);
    }
    if audience.captions.push(caption) is .error(_) {
        meta.trap(.unreachable, "one was taken out");
    }
};

const Audience.captions_update := fn(audience: *mut Audience, state: ?*State, seconds: f64) {
    let mut index: u64 = 0;
    while index < audience.captions.count limit iterations CAPTIONS_MAX {
        let caption := &mut audience.captions[index];
        caption.left -= seconds;
        let mut place: ?Place = .none;
        if let .some(running) := state {
            let slot := &running.slots[caption.voice.index];
            if slot.is_playing and slot.generation == caption.voice.generation {
                place = .some(slot.options.place);
            }
        }
        if caption.left <= 0.0 and place is .none {
            _ = audience.captions.remove(index);
            continue;
        }
        if let .some(at) := place {
            caption.side = audience.side_of(at);
        }
        index += 1;
    }
};

const Audience.side_of := fn(audience: *Audience, place: Place) -> ?Side {
    return switch place {
        case .centred, .pan(_): { .none };
        case .flat(at): { .some(panner.side(audience.plane_listener.relative(at))) };
        case .point(at): { .some(panner.side(audience.listener.relative(&audience.frame, at))) };
    };
};

/// What to show now, the oldest first. They hold until the next `update`.
pub const Audio.captions := fn(audio: *Audio) -> Slice(*Caption) {
    return audio.audience.captions.view();
};

// ONE FRAME

/// Hears where everything is now, sends the mixer what changed and lets go of what ended. Without a device it renders
/// `seconds` of sound.
pub const Audio.update := fn(audio: *mut Audio, seconds: f32)
requires math.is_finite(seconds) and seconds >= 0.0
{
    let audience := &mut audio.audience;
    let .some(state) := audio.state else {
        audience.captions_update(.none, seconds);
        return;
    };
    @trace("audio.update") {
        state.now += seconds;
        state.events_take();
        state.world_follow(audience, seconds);
        for index in 0 .. mixer.TRACKS_MAX {
            state.slot_send(audience, index);
        }
        audience.captions_update(.some(state), seconds);
        if state.has_room() {
            state.is_bus_changed[meta.enum_value(Bus.sound)] = true;
        }
        state.buses_send(audience);
        state.meters_take();
        if state.device.start is .none {
            state.frames_owed += math.min(f64.(seconds), CATCH_UP_SECONDS) * state.mixing.rate_hz;
            state.owed_render();
        } else {
            state.streams.wake_up();
            state.device_watch();
            state.silence_watch(seconds);
        }
    }
};

/// Lets go of everything the mixer no longer reads.
const State.events_take := fn(state: *mut State) {
    // What the mixer lets go of is all that frees an arena a voice read, so they are looked at only after an event.
    let mut has_let_go := false;
    for _ in 0 .. mixer.COMMANDS_MAX {
        let .some(happened) := state.mixing.events.pop() else {
            break;
        };
        for index in 0 .. state.outstanding.count {
            let started := state.outstanding[index];
            if started.track != happened.track or started.generation != happened.generation {
                continue;
            }
            has_let_go = true;
            _ = state.outstanding.remove_swap(index);
            // Before the sound goes, which takes its name along. The track may play another by now.
            if happened.ending is .not_finite {
                let name := if let .some(sound) := started.sound { state.sounds.get(sound).name } else { "samples" };
                log.error("a sound held a sample that is no number or far too loud, and was cut", .{ sound = name });
            }
            if let .some(stream) := started.stream {
                state.streams.close(stream);
            }
            if let .some(sound) := started.sound {
                state.sounds.get(sound).users -= 1;
                state.sound_free(sound);
            }
            break;
        }
        let slot := &mut state.slots[happened.track];
        if slot.is_playing and slot.generation == happened.generation {
            slot.is_playing = false;
            context.live.close(slot.object);
        }
    }
    // A stream closes on its own thread, after the last voice has let go of the sound, so a removed sound is looked at
    // for as long as there is one.
    if state.sounds_removed_count > 0 {
        for (sound, held) in state.sounds.walk() {
            if held.is_removed {
                state.sound_free(sound);
            }
        }
    }
    if has_let_go and state.releases.count > 0 {
        for (waiting, memory) in state.releases.walk() {
            if not state.is_read(memory) {
                memory.destroy();
                state.releases.free(waiting);
            }
        }
    }
};

/// Doppler and rays, for the voices of the space that is traced.
const State.world_follow := fn(state: *mut State, audience: *Audience, seconds: f32) {
    let settings := &state.propagation;
    let ear := state.ear(audience);
    let velocity: f32x3 = if let .some(before) := state.ear_before and seconds > 0.0 {
        (ear.position - before) / seconds
    } else {
        .{ 0.0, 0.0, 0.0 }
    };
    state.ear_before = .some(ear.position);
    let moving: propagation.Moving = .{ position = ear.position, velocity };
    let mut emitters: propagation.Emitter[VOICES_MAX] = .{};
    for index in 0 .. VOICES_MAX {
        let slot := &mut state.slots[index];
        let .some(position) := state.traced_position(slot) else {
            continue;
        };
        slot.doppler.follow(settings, &moving, position, seconds);
        // Heard in the head, a sound of the interface has no wall to pass.
        emitters[index] = .{ position, radius = slot.options.radius, is_active = slot.options.bus is .sound };
    }
    if settings.is_enabled and let .some(caster) := state.rays {
        @trace("audio.rays") {
            state.tracer.step(settings, caster, &ear, &emitters, seconds);
        }
        log.gauge("audio.rays", state.tracer.rays_cast);
    }
    state.tracer.show(settings, state.tracer_object);
};

const State.ear := fn(state: *State, audience: *Audience) -> propagation.Ear {
    return switch state.propagation.space {
        case .space: { .{ position = audience.listener.position, right = audience.frame.right } };
        case .plane: {
            let at := audience.plane_listener.position;
            .{ position = .{ at.x, at.y, 0.0 }, right = .{ 1.0, 0.0, 0.0 } }
        };
    };
};

/// Where a voice stands in the space that is traced, `.none` for one in the other or in neither.
const State.traced_position := fn(state: *State, slot: *Slot) -> ?f32x3 {
    if not slot.is_playing {
        return .none;
    }
    return switch slot.options.place {
        case .point(at): { if state.propagation.space is .space { .some(at) } else { .none } };
        case .flat(at): {
            if state.propagation.space is .plane { .some(.{ at.x, at.y, 0.0 }) } else { .none }
        };
        case _: { .none };
    };
};

/// Everything known about a voice, as the mixer takes it. Where places too far apart for the numbers leave none, it is
/// silent: the mixer runs where nothing can be refused.
const State.control_of := fn(state: *State, audience: *Audience, index: u32) -> mixer.Control {
    let control := state.control_heard(audience, index);
    return if control.is_finite() { control } else { .{ gain = 0.0, is_paused = control.is_paused } };
};

const State.control_heard := fn(state: *State, audience: *Audience, index: u32) -> mixer.Control {
    let slot := &state.slots[index];
    let mut control: mixer.Control = .{
        gain = slot.gain,
        ratio = slot.pitch,
        lowpass_hz = slot.lowpass_hz,
        lowpass_glide_ms = slot.lowpass_glide_ms,
        is_paused = slot.is_paused,
    };
    if slot.options.bus is .sound {
        control.ratio *= state.speed;
    }
    let mut path: propagation.Path = .{};
    if state.traced_position(slot) is .some(_) {
        control.ratio *= slot.doppler.ratio;
        if index < VOICES_MAX and state.propagation.is_enabled {
            path = state.tracer.paths[index];
        }
    }
    let relative: f32x3 = switch slot.options.place {
        case .centred: { return control; };
        case .pan(pan): {
            control.placement = .balance(panner.balance(pan));
            return control;
        };
        case .flat(at): { audience.plane_listener.relative(at + .{ path.offset.x, path.offset.y }) };
        case .point(at): { audience.listener.relative(&audience.frame, at + path.offset) };
    };
    let heard := panner.heard(relative);
    control.gain *= heard.gain * path.gain;
    control.placement = if state.mixing.channels == 2 {
        .ears(heard.ears)
    } else {
        .speakers(panner.speakers(relative, state.mixing.channels))
    };
    // The duller of the game's filter and the wall's: one does not undo the other.
    if let .some(muffled_hz) := path.lowpass_hz(state.propagation.lowpass_hz) {
        if control.lowpass_hz <= 0.0 or muffled_hz < control.lowpass_hz {
            control.lowpass_hz = muffled_hz;
            control.lowpass_glide_ms = PATH_GLIDE_MS;
        }
    }
    return control;
};

/// Only what changed crosses to the mixer, so a still scene costs it nothing.
const State.slot_send := fn(state: *mut State, audience: *Audience, index: u32) {
    let slot := &mut state.slots[index];
    if not slot.is_playing {
        return;
    }
    let control := state.control_of(audience, index);
    if control == slot.control {
        return;
    }
    let command: mixer.Command = .control(.{ track = index, generation = slot.generation, control });
    if state.mixing.commands.push(command) is .value(_) {
        slot.control = control;
    }
};

const State.meters_take := fn(state: *mut State) {
    let meters := &state.mixing.meters;
    let mut playing: u32 = 0;
    for index in 0 .. mixer.TRACKS_MAX {
        let slot := &mut state.slots[index];
        if not slot.is_playing {
            continue;
        }
        playing += 1;
        slot.level = mixer.peak_take(&meters.peaks[index]);
        if live.IS_MEASURING {
            context.live.set(slot.object, VOICE_GAIN, convert.saturate(u64, slot.control.gain * 1000.0));
            context.live.set(slot.object, VOICE_LEVEL, convert.saturate(u64, slot.level * 1000.0));
            let walls := if index < VOICES_MAX { state.tracer.paths[index].gain } else { 1.0 };
            context.live.set(slot.object, VOICE_WALLS, convert.saturate(u64, walls * 1000.0));
            context.live.set(slot.object, VOICE_DOPPLER, convert.saturate(u64, slot.doppler.ratio * 1000.0));
        }
    }
    for index in 0 .. mixer.BUSES {
        state.bus_levels[index] = mixer.peak_take(&meters.bus_peaks[index]);
    }
    log.gauge("audio.voices", playing);
    let underruns := meters.underruns.load(.relaxed);
    if underruns > state.underruns_before {
        log.count("audio.underruns", underruns - state.underruns_before);
        log.warn("a stream ran dry", .{ blocks = underruns - state.underruns_before });
        state.underruns_before = underruns;
    }
    let calls_late := meters.calls_late.load(.relaxed);
    if calls_late > state.calls_late_before {
        log.count("audio.calls_late", calls_late - state.calls_late_before);
        log.warn("the device's thread was too slow", .{ calls = calls_late - state.calls_late_before });
        state.calls_late_before = calls_late;
    }
    // A frame in which the device did not call keeps what the last call took.
    let call_ns := meters.call_ns.exchange(0, .relaxed);
    let call_load := meters.call_load.exchange(0, .relaxed);
    let object := state.object;
    if call_ns > 0 {
        log.gauge("audio.call_load", call_load);
        context.live.set(object, AUDIO_CALL, call_ns);
        context.live.set(object, AUDIO_CALL_LOAD, call_load);
    }
    let commands := state.mixing.commands.statistics();
    let master := state.bus_levels[meta.enum_value(Bus.master)];
    context.live.set(object, AUDIO_VOICES, playing);
    context.live.set(object, AUDIO_UNHEARD, state.refused_count);
    context.live.set(object, AUDIO_STOLEN, state.stolen_count);
    context.live.capacity_set(object, AUDIO_COMMANDS, commands.capacity);
    context.live.set(object, AUDIO_COMMANDS, commands.waiting);
    context.live.set(object, AUDIO_COMMANDS_REFUSED, commands.refused);
    context.live.set(object, AUDIO_UNDERRUNS, underruns);
    context.live.set(object, AUDIO_LEVEL, convert.saturate(u64, master * 1000.0));
    context.live.set(object, AUDIO_CALLS_LATE, calls_late);
};

/// How long a device may leave the mixer standing, and the most one update counts of it: a program that was stopped for a
/// while comes back to a device that has not had its turn yet.
const QUIET_SECONDS_MAX: f64 = 1.0;
const QUIET_STEP_SECONDS_MAX: f64 = 0.1;

/// Some devices stop calling once they are gone. Without a call no sound ends, no stop is seen and no memory comes back, so
/// after a while the game's thread renders for nobody, until the device calls again.
const State.silence_watch := fn(state: *mut State, seconds: f32) {
    let mixing := state.mixing;
    if state.is_taken_over and mixing.is_wanted() {
        mixing.give_back();
        state.is_taken_over = false;
        state.frames_seen = mixing.meters.frames.load(.relaxed);
        state.quiet_seconds = 0.0;
        // Once, as its silence is told once: `takeovers` counts the rest.
        if state.takeover_count == 1 {
            log.info("the sound device calls again", .{ device = state.device.name });
        }
        return;
    }
    if not state.is_taken_over {
        let frames := mixing.meters.frames.load(.relaxed);
        if frames != state.frames_seen {
            state.frames_seen = frames;
            state.quiet_seconds = 0.0;
            return;
        }
        state.quiet_seconds += math.min(f64.(seconds), QUIET_STEP_SECONDS_MAX);
        if state.quiet_seconds < QUIET_SECONDS_MAX or not mixing.take() {
            return;
        }
        state.is_taken_over = true;
        state.frames_owed = 0.0;
        state.takeover_count += 1;
        log.count("audio.takeovers", 1);
        if state.takeover_count == 1 {
            log.warn("the sound device has stopped calling, so sounds go on unheard", .{ device = state.device.name });
        }
    }
    state.frames_owed += math.min(f64.(seconds), CATCH_UP_SECONDS) * state.mixing.rate_hz;
    state.owed_render();
};

const State.device_watch := fn(state: *mut State) {
    let is_lost := not state.device.is_there(state.device);
    if is_lost != state.is_device_lost {
        state.is_device_lost = is_lost;
        context.live.state_set(state.object, if is_lost { AUDIO_LOST } else { 0 });
        app.facility_set(.sound, not is_lost);
        if not is_lost {
            // Others than before, perhaps, and an object keeps the name it was opened with.
            context.live.close(state.object);
            state.device_show();
        }
        if is_lost {
            log.warn("the loudspeakers are gone", .{ device = state.device.name });
        } else {
            log.info("the loudspeakers are back", .{ device = state.device.name });
        }
    }
};

// WITHOUT A DEVICE

/// Renders what plays into `out`, in the mixer's own channels and rate, on this thread.
pub const Audio.render := fn(audio: *mut Audio, out: Slice(*mut f32)) -> Result(void, Error) {
    let .some(state) := audio.state else {
        return .error(.is_not_running);
    };
    if state.device.start is .some(_) {
        return .error(.is_running);
    }
    @trace("audio.render") {
        state.samples_render(out);
    }
};

const State.samples_render := fn(state: *mut State, out: Slice(*mut f32)) {
    let run := mixer.BLOCK_FRAMES * state.mixing.channels;
    let mut done: u64 = 0;
    while done < out.count limit none {
        let piece := out[done .. math.min(done + run, out.count)];
        // With a device the decoder has a thread of its own.
        if state.device.start is .none {
            state.streams.fill();
            state.mixing.render(piece);
        } else {
            state.mixing.taken_render(piece);
        }
        // One number after the other, so it does not matter how the samples were cut.
        for value in piece {
            state.output_hash = hash.fnv1a(meta.bytes(value), state.output_hash);
        }
        done += piece.count;
    }
};

const State.owed_render := fn(state: *mut State) {
    let mut samples: f32[mixer.BLOCK_FRAMES * mixer.CHANNELS_MAX] = .{};
    let mut frames := convert.truncate(u64, state.frames_owed);
    state.frames_owed -= convert.round_nearest(f64, frames);
    @trace("audio.render") {
        while frames > 0 limit none {
            let count := math.min(frames, mixer.BLOCK_FRAMES);
            state.samples_render(samples[0 .. count * state.mixing.channels]);
            frames -= count;
        }
    }
};

/// Of every sample rendered without a device since the start. The same calls give the same number on every machine, as
/// long as no sound was decoded: the decoders are C, whose rounding is theirs.
pub const Audio.output_hash := fn(audio: *Audio) -> u64 {
    return if let .some(state) := audio.state { state.output_hash } else { 0 };
};

/// 32 bit float samples as the bytes of a WAV file, to listen to what a test rendered.
pub const wave := fn(memory: *mut arena.Arena, pcm: *synth.Pcm) -> Result(Slice(*u8), arena.OutOfMemory)
requires pcm.values.count <= 1000000000
{
    let mut out: u8[] = .create(memory);
    let bytes := convert.exact(u32, pcm.values.count * 4);
    let frame_bytes := pcm.channels * 4;
    out.reserve(44 + u64.(bytes))!;
    out.append("RIFF".bytes())!;
    little_add(&mut out, 36 + bytes, 4)!;
    out.append("WAVEfmt ".bytes())!;
    little_add(&mut out, 16, 4)!;
    // Float samples.
    little_add(&mut out, 3, 2)!;
    little_add(&mut out, pcm.channels, 2)!;
    little_add(&mut out, pcm.rate_hz, 4)!;
    little_add(&mut out, pcm.rate_hz * frame_bytes, 4)!;
    little_add(&mut out, frame_bytes, 2)!;
    little_add(&mut out, 32, 2)!;
    out.append("data".bytes())!;
    little_add(&mut out, bytes, 4)!;
    // Every target is little-endian, R-012, so the samples' own bytes are the file's.
    out.append(samples_bytes(pcm.values))!;
    return .value(out.items);
};

/// The bytes of a run of samples.
const samples_bytes := fn(values: Slice(*f32)) -> Slice(*u8) {
    if values.count == 0 {
        return .{};
    }
    let first := meta.bytes(&values[0]);
    return .{ start = first.start, count = first.count * values.count };
};

const little_add := fn(out: *mut u8[], word: u32, count: u32) -> Result(void, arena.OutOfMemory) {
    for index in 0 .. count {
        out.push(convert.exact(u8, (word >> (8 * index)) & 0xFF))!;
    }
};

// WHAT A DEVELOPER SEES

/// Why a voice that plays cannot be heard.
pub const Silence := enum u8 {
    muted;
    paused;
    gain;
    distance;
    /// Behind something solid.
    occluded;
    /// A stream whose samples have not come yet.
    starved;
    device_lost;
};

pub const VoiceRow := struct {
    voice: Voice;
    name: String;
    bus: Bus;
    is_music: b8;
    is_loop: b8;
    is_stopping: b8;
    priority: s32;
    place: Place;
    side: ?Side;
    /// As asked for.
    gain: f32;
    /// With distance and walls, before the bus.
    gain_heard: f32;
    /// With the game's speed and the Doppler shift.
    pitch_heard: f32;
    /// 0 is open.
    lowpass_hz: f32;
    path: propagation.Path;
    /// The loudest sample since the update before.
    level: f32;
    /// Into the sound, in seconds of it.
    position: f64;
    age: f64;
    /// `.none` for one that is heard.
    silence: ?Silence;
    site: meta.Location;
};

pub const Audio.voices := fn(audio: *Audio, memory: *mut arena.Arena) -> Result(Slice(*VoiceRow), arena.OutOfMemory) {
    let mut rows: VoiceRow[] = .create(memory);
    let .some(state) := audio.state else {
        return .value(rows.items);
    };
    for index in 0 .. mixer.TRACKS_MAX {
        let slot := &state.slots[index];
        if not slot.is_playing {
            continue;
        }
        let frame := state.mixing.meters.positions[index].load(.relaxed);
        rows.push(
            .{
                voice = .{ index, generation = slot.generation },
                name = slot.name,
                bus = slot.options.bus,
                is_music = index >= VOICES_MAX,
                is_loop = slot.options.is_loop,
                is_stopping = slot.is_stopping,
                priority = slot.options.priority,
                place = slot.options.place,
                side = audio.audience.side_of(slot.options.place),
                gain = slot.gain,
                gain_heard = slot.control.gain,
                pitch_heard = slot.control.ratio,
                lowpass_hz = slot.control.lowpass_hz,
                path = if index < VOICES_MAX { state.tracer.paths[index] } else { .{} },
                level = slot.level,
                position = convert.round_nearest(f64, frame) / slot.rate_hz,
                age = state.now - slot.began,
                silence = state.silence_of(&audio.audience, index),
                site = slot.site,
            },
        )!;
    }
    return .value(rows.items);
};

const State.silence_of := fn(state: *State, audience: *Audience, index: u32) -> ?Silence {
    let slot := &state.slots[index];
    if state.is_device_lost {
        return .some(.device_lost);
    }
    if audience.volume(slot.options.bus) <= 0.0 {
        return .some(.muted);
    }
    if slot.is_paused {
        return .some(.paused);
    }
    if slot.gain < HEARD_MIN {
        return .some(.gain);
    }
    if slot.control.gain < HEARD_MIN {
        // Whichever of the two takes more away.
        let walls := if index < VOICES_MAX { state.tracer.paths[index].gain } else { 1.0 };
        let is_wall := walls * walls * slot.gain < slot.control.gain;
        return .some(if is_wall { .occluded } else { .distance });
    }
    let is_begun := state.mixing.meters.positions[index].load(.relaxed) > 0;
    let mut is_stream := false;
    for started in state.outstanding.view() {
        let is_own := started.track == index and started.generation == slot.generation;
        is_stream = is_stream or (is_own and started.stream is .some(_));
    }
    return if is_stream and not is_begun { .some(.starved) } else { .none };
};

/// The last plays that got no voice, oldest first.
pub const Audio.unheard := fn(audio: *Audio, memory: *mut arena.Arena) -> Result(Slice(*Unheard), arena.OutOfMemory) {
    let mut rows: Unheard[] = .create(memory);
    if let .some(state) := audio.state {
        for play in state.unheard {
            rows.push(*play)!;
        }
    }
    return .value(rows.items);
};

pub const BusRow := struct {
    bus: Bus = .sound;
    volume: f32 = 0.0;
    /// The loudest sample since the update before, 1 is full scale.
    level: f32 = 0.0;
    voices: u32 = 0;
    /// What runs, the room's reverb included.
    effects: Effects = .{};
};

pub const Audio.buses := fn(audio: *Audio) -> BusRow[mixer.BUSES] {
    let mut rows: BusRow[mixer.BUSES] = .{};
    for index in 0 .. mixer.BUSES {
        let bus := Bus.from_value(convert.exact(u8, index)).or(.master);
        rows[index].bus = bus;
        let .some(state) := audio.state else {
            continue;
        };
        let row := &mut rows[index];
        row.volume = audio.audience.player.volumes[index];
        row.level = state.bus_levels[index];
        row.effects = state.bus_effects[index];
        if bus is .sound and state.has_room() {
            row.effects.reverb = state.tracer.environment.reverb;
        }
        for slot in state.slots[..] {
            row.voices += if slot.is_playing and (slot.options.bus == bus or bus is .master) { 1 } else { 0 };
        }
    }
    return rows;
};

pub const Statistics := struct {
    device: String = "";
    rate_hz: u32 = 0;
    channels: u32 = 0;
    is_headless: b8 = false;
    is_device_lost: b8 = false;
    /// Rendered since the start.
    frames: u64 = 0;
    voices: u32 = 0;
    /// Held by the mixer, those that were stopped or replaced and not let go yet among them.
    outstanding: u64 = 0;
    unheard: u64 = 0;
    stolen: u64 = 0;
    /// Blocks a stream was too late for.
    underruns: u64 = 0;
    /// Calls of the device that took longer than their samples play for.
    calls_late: u64 = 0;
    /// Times the device stopped calling and the game's thread rendered in its place.
    takeovers: u64 = 0;
    sounds: u64 = 0;
    sound_bytes: u64 = 0;
    rays: u32 = 0;
    commands: realtime.QueueStatistics = .{ waiting = 0, capacity = 0, peak = 0, pushed = 0, refused = 0 };
};

pub const Audio.statistics := fn(audio: *mut Audio) -> Statistics {
    let .some(state) := audio.state else {
        return .{};
    };
    let mut counted: Statistics = .{
        device = state.device.name,
        rate_hz = state.mixing.rate_hz,
        channels = state.mixing.channels,
        is_headless = state.device.start is .none,
        is_device_lost = state.is_device_lost,
        frames = state.mixing.meters.frames.load(.relaxed),
        outstanding = state.outstanding.count,
        unheard = state.refused_count,
        stolen = state.stolen_count,
        underruns = state.mixing.meters.underruns.load(.relaxed),
        calls_late = state.mixing.meters.calls_late.load(.relaxed),
        takeovers = state.takeover_count,
        rays = state.tracer.rays_cast,
        commands = state.mixing.commands.statistics(),
    };
    for slot in state.slots[..] {
        counted.voices += if slot.is_playing { 1 } else { 0 };
    }
    for (_, held) in state.sounds.walk() {
        counted.sounds += 1;
        counted.sound_bytes += held.pcm.values.count * 4 + held.bytes.count;
    }
    return counted;
};

/// All of it as lines: the mixer, the buses, every voice, every play without one.
pub const Audio.write := fn(audio: *mut Audio, out: *mut io.Writer) -> Result(void, error.Error) {
    let numbers := audio.statistics();
    if not audio.is_running() {
        out.write("sound: not running\n")!;
        return;
    }
    out.write(
        f"sound: {numbers.device}, {numbers.channels} channels at {numbers.rate_hz} Hz, {numbers.voices} voices, {numbers.stolen} stolen, {numbers.unheard} unheard, {numbers.underruns} underruns, {numbers.calls_late} late calls, {numbers.takeovers} takeovers\n",
    )!;
    for row in audio.buses()[..] {
        out.write(f"  bus {row.bus}: volume {row.volume:.2}, level {row.level:.3}, {row.voices} voices\n")!;
    }
    for row in audio.voices(&mut context.temporary)! {
        let why := if let .some(silence) := row.silence { f", not heard: {silence}" } else { "" };
        out.write(
            f"  {row.voice.index} {row.name} on {row.bus}: {row.place:?}, gain {row.gain:.2} heard {row.gain_heard:.3}, level {row.level:.3}, {row.position:.2} s in, from {row.site}{why}\n",
        )!;
    }
    for play in audio.unheard(&mut context.temporary)! {
        out.write(f"  not played at {play.at:.2} s: {play.sound} on {play.bus}, {play.reason}, from {play.site}\n")!;
    }
};
