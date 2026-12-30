//! What plays the samples: a table of functions, as the effect tables of the context are, R-224. `sdl_device()` opens the
//! machine's default loudspeakers and `headless()` none. A simulation sets a table of its own in `context.audio.device`:
//! one that is refused, one that disappears, one that calls late.
scope device;

const atomic := scope "std/atomic";
const c := scope "std/c";
const convert := scope "std/convert";
const log := scope "std/log";
const math := scope "std/math";
const meta := scope "std/meta";
const mixer := scope "engine/audio/mixer";
const profile := scope "std/profile";
const realtime := scope "engine/audio/realtime";
const sdl := scope "sdl";
const sealed := scope "engine/sealed";
const text := scope "std/text";

pub const Format := struct {
    rate_hz: u32 = 48000;
    /// 0 takes what the device has: two for headphones, six for a 5.1 set.
    channels: u32 = 0;
};

pub const Refused := union {
    /// In the system's words.
    refused: String;
    out_of_memory;
};

pub const Device := struct {
    /// What a list calls it, "headless" or the name the system gives the loudspeakers.
    name: String = "";
    /// What the device is asked before the mixer exists: the format it will play.
    prepare: fn(device: *mut Device, wanted: Format) -> Result(Format, Refused);
    /// Calls `mixer.render` from here on, on a thread of its own. `.none` for one that never does, whose samples the game
    /// renders itself.
    start: ?fn(device: *mut Device, mixing: *mut mixer.Mixer) -> Result(void, Refused);
    /// Comes back once no `render` runs or will.
    stop: fn(device: *mut Device);
    /// False while the machine has no loudspeakers. Asked every frame, so it answers at once. Whether the device goes on
    /// calling then is its own affair: where it does not, the game's thread renders until it calls again.
    is_there: fn(device: *mut Device) -> b8;
};

// WITHOUT LOUDSPEAKERS

/// Never calls, so time passes only as `Audio.update` renders it, and the samples are the same on every machine.
pub const headless := fn() -> Device {
    return .{
        name = "headless",
        prepare = headless_prepare,
        start = .none,
        stop = headless_stop,
        is_there = headless_is_there,
    };
};

const headless_prepare := fn(_: *mut Device, wanted: Format) -> Result(Format, Refused) {
    let mut format := wanted;
    if format.channels == 0 {
        format.channels = 2;
    }
    return .value(format);
};

const headless_stop := fn(_: *mut Device) {};

const headless_is_there := fn(_: *mut Device) -> b8 {
    return true;
};

// SDL

/// `raw` is SDL's stream and everything SDL can do with it. `device` stands first, so that the table's functions find
/// the rest from it.
pub const Sdl := struct {
    device: Device;
    raw: ?*mut sdl.SDL_AudioStream = .none;
    arenas: ?sealed.Sealed = .none;
    playing: Playing = .{};
    is_initialized: b8 = false;
    /// The last answer of `sdl_is_there`, and when it is asked again, in SDL's milliseconds.
    is_present: b8 = true;
    asked_next_ms: u64 = 0;
};

/// How often SDL is asked for the loudspeakers there are.
const WATCH_MS: u64 = 500;

/// All the device's thread is handed.
@synchronizes
const Playing := struct {
    mixing: ?*mut mixer.Mixer = .none;
    /// One block in the device's channels.
    samples: f32[mixer.BLOCK_FRAMES * mixer.CHANNELS_MAX] = .{};
    /// Calls that SDL's stream refused, all its memory gone.
    failures: atomic.Atomic(u64) = .{};
    /// Where the thread's spans go, taken before it runs. Without one they are dropped and counted.
    track: ?profile.ReservedTrack = .none;
};

pub const sdl_device := fn() -> Sdl {
    return .{ device = .{ prepare = sdl_prepare, start = .some(sdl_start), stop = sdl_stop, is_there = sdl_is_there } };
};

/// The table is the first field, and fields lie as they are declared.
const sdl_of := fn(device: *mut Device) -> *mut Sdl {
    return meta.cast(*mut Sdl, device);
};

/// In memory of its own, since SDL writes over its words at the next failure.
const reason := fn() -> Refused {
    let .some(words) := sdl.SDL_GetError() else {
        return .refused("SDL gave no reason");
    };
    let borrowed := text.from_c(words).or("SDL gave a reason that is no UTF-8");
    return .refused(f"{borrowed}");
};

const sdl_name := fn() -> String {
    let .some(words) := sdl.SDL_GetAudioDeviceName(sdl.SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK) else {
        return "the default loudspeakers";
    };
    return text.from_c(words).or("a device whose name is no UTF-8");
};

const sdl_prepare := fn(device: *mut Device, wanted: Format) -> Result(Format, Refused) {
    let own := sdl_of(device);
    if not sdl.SDL_InitSubSystem(sdl.SDL_INIT_AUDIO) {
        return .error(reason());
    }
    own.is_initialized = true;
    let mut found: sdl.SDL_AudioSpec = .{ format = sdl.SDL_AUDIO_F32, channels = 0, freq = 0 };
    // A device that does not say is played in stereo, and SDL fits that to it.
    if not sdl.SDL_GetAudioDeviceFormat(sdl.SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK, &mut found, .none) {
        found.channels = 2;
    }
    device.name = sdl_name();
    let channels := convert.checked(u32, found.channels).or(2);
    return .value(
        .{
            rate_hz = wanted.rate_hz,
            channels = if wanted.channels > 0 { wanted.channels } else { math.clamp(
                channels,
                1 ..= mixer.CHANNELS_MAX,
            ) },
        },
    );
};

/// The device's thread runs with a context nothing can be allocated from. SDL resamples only where the device refuses
/// the mixer's rate.
const sdl_start := fn(device: *mut Device, mixing: *mut mixer.Mixer) -> Result(void, Refused) {
    let own := sdl_of(device);
    own.is_present = true;
    own.asked_next_ms = 0;
    own.playing.mixing = .some(mixing);
    own.arenas = .some(sealed.Sealed.create()!);
    let .some(arenas) := &mut own.arenas else {
        return .error(.out_of_memory);
    };
    // Sound plays without its spans as well.
    own.playing.track = switch profile.ReservedTrack.create("audio") {
        case .value(track): { .some(track) };
        case .error(failure): {
            log.warn("the device's thread has no track for its spans", .{ reason = failure });
            .none
        };
    };
    let quiet := arenas.context_make();
    let spec: sdl.SDL_AudioSpec = .{
        format = sdl.SDL_AUDIO_F32,
        channels = convert.exact(s32, mixing.channels),
        freq = convert.exact(s32, mixing.rate_hz),
    };
    own.raw = sdl.SDL_OpenAudioDeviceStream(
        sdl.SDL_AUDIO_DEVICE_DEFAULT_PLAYBACK,
        &spec,
        c.callback(device_fill, quiet),
        &mut own.playing,
    );
    let .some(stream) := own.raw else {
        return .error(reason());
    };
    // It opens paused.
    if not sdl.SDL_ResumeAudioStreamDevice(stream) {
        return .error(reason());
    }
};

const sdl_stop := fn(device: *mut Device) {
    let own := sdl_of(device);
    if let .some(stream) := own.raw {
        // It locks the stream, so a call under way ends first, and closes the device it opened.
        sdl.SDL_DestroyAudioStream(stream);
        own.raw = .none;
    }
    if let .some(track) := &mut own.playing.track {
        track.destroy();
        own.playing.track = .none;
    }
    if let .some(arenas) := &mut own.arenas {
        arenas.destroy();
        own.arenas = .none;
    }
    if own.is_initialized {
        sdl.SDL_QuitSubSystem(sdl.SDL_INIT_AUDIO);
        own.is_initialized = false;
    }
};

/// SDL's documentation says that a stream on the default device may move to another as the default changes. It does not say
/// what becomes of the stream while the machine has none, so the list of the loudspeakers tells that.
const sdl_is_there := fn(device: *mut Device) -> b8 {
    let own := sdl_of(device);
    if own.raw is .none {
        return false;
    }
    let now := sdl.SDL_GetTicks();
    if now < own.asked_next_ms {
        return own.is_present;
    }
    own.asked_next_ms = now + WATCH_MS;
    let was_present := own.is_present;
    let mut count: s32 = 0;
    // No list is no answer: SDL had no memory for it.
    if let .some(found) := sdl.SDL_GetAudioPlaybackDevices(&mut count) {
        sdl.SDL_free(found);
        own.is_present = count > 0;
    }
    if own.is_present and not was_present {
        device.name = sdl_name();
    }
    return own.is_present;
};

#realtime.RealTime.{ trusted = true, reason = "it stores a few words of this thread's own context and nothing else" }
@trace(false)
const track_adopt := fn(playing: *Playing) {
    profile.track_adopt(if let .some(track) := &playing.track { .some(track) } else { .none });
};

/// The device's thread, once for every few milliseconds of sound.
#realtime.RealTime
@trace(false)
@c_export("nya_engine_audio_device_fill")
const device_fill := fn(playing: ?*mut Playing, stream: ?*mut sdl.SDL_AudioStream, additional_bytes: s32, _: s32) {
    let .some(own) := playing else {
        return;
    };
    // Before the first span, which would take a track with a lock and memory. This function has none for that reason.
    track_adopt(own);
    let .some(mixing) := own.mixing else {
        return;
    };
    let .some(sink) := stream else {
        return;
    };
    let frame_bytes := 4 * u64.(mixing.channels);
    let wanted := math.div_ceil(convert.saturate(u64, additional_bytes), frame_bytes);
    if wanted == 0 {
        return;
    }
    let began := sdl.SDL_GetTicksNS();
    defer mixing.meters.call_add(sdl.SDL_GetTicksNS() - began, wanted, mixing.rate_hz);
    let mut left := wanted;
    while left > 0 limit none {
        let frames := math.min(left, mixer.BLOCK_FRAMES);
        let samples := own.samples[0 .. frames * mixing.channels];
        mixing.render(samples);
        if not sdl.SDL_PutAudioStreamData(sink, samples.start, convert.exact(s32, frames * frame_bytes)) {
            _ = own.failures.add(1, .relaxed);
            return;
        }
        left -= frames;
    }
};
