//! The mixer: up to 34 tracks, resampled, faded, placed and filtered, through four buses into one block of samples. The
//! device's thread runs it while a game plays, and any thread runs the same function without a device, so what a test
//! renders is what a player hears.
//!
//! It runs where nothing may wait. The game reaches it by `commands` and `settings` and hears back by `events`, three
//! queues neither side waits on, and by `meters`, single numbers. A stop has a word of its own for each track, since a
//! queue may be full and a stop must not get lost. Nothing else of it may be touched while it runs.
//!
//! One thread renders at a time, by `owner`. A device that stops calling loses its place to the game's thread, `take`, and
//! has it back with its next call, so what is stopped ends and what is freed goes whatever the device does.
//!
//! It always renders blocks of `BLOCK_FRAMES`, however many frames the device asks for, so the samples are the same for
//! every size of buffer. A command takes effect at the start of a block.
scope mixer;

const arena := scope "std/arena";
const atomic := scope "std/atomic";
const convert := scope "std/convert";
const effects := scope "engine/audio/effects";
const math := scope "std/math";
const meta := scope "std/meta";
const panner := scope "engine/audio/panner";
const propagation := scope "engine/audio/propagation";
const realtime := scope "engine/audio/realtime";
const storage := scope "std/memory";

/// 2.7 ms at 48 kHz.
pub const BLOCK_FRAMES: u64 = 128;
pub const CHANNELS_MAX: u32 = effects.CHANNELS_MAX;

/// Two for music, which crosses from one to the other.
pub const MUSIC_TRACKS: u32 = 2;
pub const TRACKS_MAX: u32 = propagation.VOICES_MAX + MUSIC_TRACKS;

pub const COMMANDS_MAX: u64 = 1024;
pub const SETTINGS_MAX: u64 = 64;

/// The fastest a source is read, in its own frames for each frame out: four octaves up at one rate.
pub const STEP_MAX: f64 = 16.0;
const STEP_MIN: f64 = 1.0 / 1024.0;

/// 180 dB over full level. What is louder is no sound, and enough of it would be an infinity in every filter after it.
const SAMPLE_MAX: f32 = 1e9;

pub const Bus := enum u8 {
    /// Every sound of the world. The one a filter for a player under water stands on.
    sound;
    /// Both music tracks.
    music;
    /// Clicks and chimes of the interface, apart so that a filter over the world leaves a menu clear.
    ui;
    /// Everything, after the others.
    master;
};

pub const BUSES: u64 = 4;
const MASTER: u64 = meta.enum_value(Bus.master);

/// Where a track's samples come from. They stay as they are until the event that ends the track.
pub const Source := struct {
    /// Interleaved, and empty for a stream.
    values: Slice(*f32) = .{};
    channels: u32 = 1;
    rate_hz: u32 = 48000;
    stream: ?*realtime.SampleQueue = .none;
};

pub const Placement := union {
    /// Nowhere: each channel to its own loudspeaker.
    spread;
    /// What the left and the right loudspeakers keep.
    balance: f32x2;
    /// A point, heard through two ears.
    ears: panner.Ears;
    /// A point among more loudspeakers than two, or one alone.
    speakers: f32[panner.SPEAKERS_MAX];
};

/// Everything about a track that may change while it plays. All of it eases over a block.
pub const Control := struct {
    gain: f32 = 1.0;
    /// 2 is an octave up and twice as fast.
    ratio: f32 = 1.0;
    placement: Placement = .spread;
    /// 0 is no filter.
    lowpass_hz: f32 = 0.0;
    lowpass_glide_ms: f32 = 0.0;
    is_paused: b8 = false;
};

/// Whether the mixer can work with it: a NaN in one of them would stay in every filter it passes.
pub const Control.is_finite := fn(control: *Control) -> b8 {
    let is_placed := switch control.placement {
        case .spread: { true };
        case .balance(sides): { math.is_finite(sides) };
        case .ears(ears): {
            math.is_finite(ears.gain) and math.is_finite(ears.delay_s) and math.is_finite(ears.lowpass_hz)
        };
        case .speakers(gains): {
            let mut sum: f32 = 0.0;
            for gain in gains[..] {
                sum += *gain * 0.0;
            }
            not math.is_nan(sum)
        };
    };
    return is_placed and math.is_finite(control.gain) and math.is_finite(control.ratio)
        and math.is_finite(control.lowpass_hz) and math.is_finite(control.lowpass_glide_ms);
};

pub const Start := struct {
    track: u32;
    /// The game's own count of what played here. It comes back in the event, so an old end is never taken for a new one.
    generation: u32;
    bus: Bus;
    source: Source;
    /// The frame a loop goes back to. A stream loops by itself.
    loop_frame: ?u64 = .none;
    fade_in_frames: u64 = 0;
    control: Control = .{};
};

pub const Command := union {
    /// Whatever the track played ends first.
    start: Start;
    control: struct { track: u32; generation: u32; control: Control; };
};

pub const Ending := enum u8 {
    /// It came to its end.
    finished;
    stopped;
    /// Another sound took its track.
    replaced;
    /// Its samples held a NaN, an infinity or a level over `SAMPLE_MAX`, which would have stayed in every filter after it.
    not_finite;
};

/// A track that ended. The mixer no longer reads its source.
pub const Event := struct {
    track: u32;
    generation: u32;
    ending: Ending;
};

pub const BusSettings := struct {
    bus: Bus;
    /// After the effects, eased over a block. A volume of the player's, so it changes no threshold of theirs.
    gain: f32 = 1.0;
    settings: effects.Settings;
};

/// Numbers the mixer leaves for whoever looks.
@synchronizes
pub const Meters := struct {
    /// The source frame each track stands on.
    positions: atomic.Atomic(u64)[TRACKS_MAX] = .{};
    /// The loudest sample since somebody last took it, the bits of an `f32`.
    peaks: atomic.Atomic(u32)[TRACKS_MAX] = .{};
    bus_peaks: atomic.Atomic(u32)[BUSES] = .{};
    /// Ever rendered.
    frames: atomic.Atomic(u64) = .{};
    /// Blocks a stream had no samples for.
    underruns: atomic.Atomic(u64) = .{};
    tracks: atomic.Atomic(u32) = .{};
    /// The longest call of a device since somebody last took it, in nanoseconds, and the largest share a call took of the
    /// time its samples play for, in thousandths. Both stay 0 without a device.
    call_ns: atomic.Atomic(u64) = .{};
    call_load: atomic.Atomic(u64) = .{};
    /// Calls that took longer than their samples play for, ever.
    calls_late: atomic.Atomic(u64) = .{};
};

/// Notes a call of the device that made `frames` in `took_ns`. A span would read the context, which this thread may not.
#realtime.RealTime
pub const Meters.call_add := fn(meters: *Meters, took_ns: u64, frames: u64, rate_hz: u32)
requires frames > 0
{
    let load := math.multiply_saturate(took_ns, rate_hz) / (frames * 1_000_000);
    // A reader that takes them between the look and the store may miss this call, never count one twice.
    if took_ns > meters.call_ns.load(.relaxed) {
        meters.call_ns.store(took_ns, .relaxed);
    }
    if load > meters.call_load.load(.relaxed) {
        meters.call_load.store(load, .relaxed);
    }
    if load > 1000 {
        _ = meters.calls_late.add(1, .relaxed);
    }
};

const peak_raise := fn(peak: *atomic.Atomic(u32), value: f32) {
    if value > convert.from_bits(f32, peak.load(.relaxed)) {
        peak.store(convert.bits(value), .relaxed);
    }
};

/// The peak since the last call.
pub const peak_take := fn(peak: *atomic.Atomic(u32)) -> f32 {
    return convert.from_bits(f32, peak.exchange(0, .relaxed));
};

// RESAMPLING

/// Frames of a source that make one frame out, and the positions between two of them that are worked out beforehand.
/// Between those the kernel is interpolated. It is the same for every ratio, so a sound played faster than it was made
/// folds what lies over half the rate back into what is heard.
const TAPS: u64 = 16;
const PHASES: u64 = 128;

/// Frames of a source that lie before the one a track stands on in what a block reads.
const TAPS_BEFORE: u64 = TAPS / 2 - 1;

/// A windowed sinc, computed while compiling.
const KERNEL: f32[(PHASES + 1) * TAPS] = kernel_make();

const kernel_make := fn() -> f32[(PHASES + 1) * TAPS] {
    let mut kernel: f32[(PHASES + 1) * TAPS] = .{};
    for phase in 0 .. PHASES + 1 {
        let fraction := convert.exact(f64, phase) / convert.exact(f64, PHASES);
        let mut sum: f64 = 0.0;
        let mut taps: f64[TAPS] = .{};
        for tap in 0 .. TAPS {
            let distance := convert.exact(f64, tap) - convert.exact(f64, TAPS / 2 - 1) - fraction;
            taps[tap] = sinc(distance) * window(distance / convert.exact(f64, TAPS / 2));
            sum += taps[tap];
        }
        for tap in 0 .. TAPS {
            kernel[phase * TAPS + tap] = convert.round_nearest(f32, taps[tap] / sum);
        }
    }
    return kernel;
};

const sinc := fn(x: f64) -> f64 {
    return if math.abs(x) < 1e-9 { 1.0 } else { math.sin(math.pi * x) / (math.pi * x) };
};

/// Blackman's window over -1 to 1.
const window := fn(x: f64) -> f64 {
    if math.abs(x) >= 1.0 {
        return 0.0;
    }
    return 0.42 + 0.5 * math.cos(math.pi * x) + 0.08 * math.cos(math.tau * x);
};

/// The most frames of a source one block reads.
const REACH_FRAMES: u64 = BLOCK_FRAMES * 16 + TAPS + 1;

// A VOICE'S FILTER

/// A one pole low pass, wide open at 1.
const Filter := struct {
    coefficient: f32 = 1.0;
    held: f32[CHANNELS_MAX] = .{};
};

const Filter.render := fn(
    filter: *mut Filter,
    control: *Control,
    rate_hz: f32,
    samples: Slice(*mut f32),
    channels: u32,
) {
    let goal := panner.one_pole(control.lowpass_hz, rate_hz);
    let frames := convert.round_nearest(f32, samples.count / channels);
    let mut end := goal;
    if control.lowpass_glide_ms > 0.0 {
        // So far and no farther in one block, from wherever it is, so a goal that moves is simply followed.
        let most := frames / (control.lowpass_glide_ms * 0.001 * rate_hz);
        end = filter.coefficient + math.clamp(goal - filter.coefficient, -most ..= most);
    } else {
        filter.coefficient = goal;
    }
    if filter.coefficient >= 1.0 and end >= 1.0 {
        filter.held = .{};
        return;
    }
    let step := (end - filter.coefficient) / frames;
    let mut coefficient := filter.coefficient;
    for frame in 0 .. samples.count / channels {
        for channel in 0 .. channels {
            let sample := &mut samples[frame * channels + channel];
            filter.held[channel] += coefficient * (*sample - filter.held[channel]);
            *sample = filter.held[channel];
        }
        coefficient += step;
    }
    filter.coefficient = end;
    for held in filter.held[..] {
        *held = panner.settled(*held);
    }
};

// TRACKS

const Matrix := f32[panner.SPEAKERS_MAX * panner.SPEAKERS_MAX];

const Track := struct {
    is_playing: b8 = false;
    generation: u32 = 0;
    bus: Bus = .sound;
    source: Source = .{};
    /// Frames of the source, `u64.maximum` while a stream's end is unknown.
    length: u64 = 0;
    loop_frame: ?u64 = .none;
    /// Whether what lies before the loop's start is its end.
    has_looped: b8 = false;
    /// Whether a stream has ever had enough to start with.
    has_begun: b8 = false;
    /// Where it stands, in frames of the source and 2^-32 of one.
    frame: u64 = 0;
    fraction: u64 = 0;
    control: Control = .{};
    /// Reached at the end of the last block.
    gain: f32 = 0.0;
    fade: f32 = 1.0;
    fade_step: f32 = 0.0;
    /// Set while it fades to its end, and what that end is.
    stopping: ?Ending = .none;
    matrix: Matrix = .{};
    /// What `matrix` eases to over the next block, set where the placement is.
    matrix_goal: Matrix = .{};
    /// Whether `matrix` is short of `matrix_goal`. Once it is there, every block mixes with the one `matrix`.
    is_matrix_moving: b8 = false;
    ears: panner.EarsState = .{};
    filter: Filter = .{};
};

const FRACTION_ONE: u64 = 1 << 32;

const OWNER_NONE: u32 = 0;
const OWNER_DEVICE: u32 = 1;
const OWNER_GAME: u32 = 2;

@synchronizes
pub const Mixer := struct {
    rate_hz: u32;
    channels: u32;
    commands: realtime.Queue(Command);
    settings: realtime.Queue(BusSettings);
    /// Every start ends once, so it is never full as long as no more than its length are under way.
    events: realtime.Queue(Event);
    meters: Meters = .{};
    /// The last stop asked of each track: the generation it is for in the upper half, the frames of its fade in the
    /// lower. It stands until the next, so it is there also for a start that still waits in the queue.
    stops: atomic.Atomic(u64)[TRACKS_MAX] = .{};
    /// Who may render. A device that finds the game there plays silence and says so, and nobody waits.
    owner: atomic.Atomic(u32) = .{ value = OWNER_NONE };
    is_device_back: atomic.Atomic(b8) = .{};
    // From here on the owner's alone.
    tracks: Track[TRACKS_MAX] = .{};
    chains: effects.Chain[BUSES];
    bus_gains: f32[BUSES] = .{ 1.0, 1.0, 1.0, 1.0 };
    bus_gain_goals: f32[BUSES] = .{ 1.0, 1.0, 1.0, 1.0 };
    /// Whether a track added to the bus in this block. One that nothing was added to and no effect rings on is silent.
    is_bus_filled: b8[BUSES] = .{};
    buses: f32[BLOCK_FRAMES * CHANNELS_MAX][BUSES] = .{};
    /// The part of a source one block reads, straightened out.
    reach: f32[REACH_FRAMES * CHANNELS_MAX] = .{};
    /// One track in its own channels, then in the device's.
    drawn: f32[BLOCK_FRAMES * CHANNELS_MAX] = .{};
    middle: f32[BLOCK_FRAMES] = .{};
    placed: f32[BLOCK_FRAMES * CHANNELS_MAX] = .{};
    /// Values of the last block the device has not taken yet, at the end of the master's.
    held: u64 = 0;
};

/// Whether the mixer can render it.
pub const is_format := fn(rate_hz: u32, channels: u32) -> b8 {
    return rate_hz >= 8000 and rate_hz <= 192000 and channels >= 1 and channels <= CHANNELS_MAX;
};

pub const Mixer.create := fn(
    memory: *mut arena.Arena,
    rate_hz: u32,
    channels: u32,
) -> Result(*mut Mixer, arena.OutOfMemory)
requires is_format(rate_hz, channels)
{
    let commands := realtime.Queue.create(memory, Command, COMMANDS_MAX)!;
    let settings := realtime.Queue.create(memory, BusSettings, SETTINGS_MAX)!;
    let events := realtime.Queue.create(memory, Event, COMMANDS_MAX + TRACKS_MAX)!;
    let mixer := memory.push_uninitialized(Mixer, 1)!.start;
    let chain := effects.Chain.create(convert.round_nearest(f32, rate_hz));
    *mixer = .{ rate_hz, channels, commands, settings, events, chains = .{ chain, chain, chain, chain } };
    return .value(mixer);
};

/// Ends what `generation` plays on the track, faded over `fade_frames`. It cannot be refused. Asked again, the shorter fade
/// holds. The game's side calls it.
pub const Mixer.stop := fn(mixer: *Mixer, track: u32, generation: u32, fade_frames: u64)
requires track < TRACKS_MAX and generation > 0
{
    let mut frames := convert.saturate(u32, fade_frames);
    // Nobody else writes it, so what is read here is the last one asked.
    let before := mixer.stops[track].load(.relaxed);
    if before >> 32 == generation {
        frames = math.min(frames, convert.truncate(u32, before % FRACTION_ONE));
    }
    mixer.stops[track].store((u64.(generation) << 32) | frames, .release);
};

/// Fills `out`, in the device's channels. This is all the device's thread does, and what the game's does where there is
/// none.
#realtime.RealTime
pub const Mixer.render := fn(mixer: *mut Mixer, out: Slice(*mut f32))
requires out.count % mixer.channels == 0
{
    // Taken for one block at a time. What the owner before wrote is seen from here on, by its release.
    if mixer.owner.compare_exchange(OWNER_NONE, OWNER_DEVICE, .acquire) is .error(_) {
        for value in out {
            *value = 0.0;
        }
        mixer.is_device_back.store(true, .release);
        return;
    }
    mixer.out_fill(out);
    mixer.owner.store(OWNER_NONE, .release);
};

/// The game's thread takes the place of a device that does not call. False where the device is inside a call.
pub const Mixer.take := fn(mixer: *Mixer) -> b8 {
    mixer.is_device_back.store(false, .relaxed);
    // It releases too, so that the `false` stands before a device can find the game here and say `true`.
    return mixer.owner.compare_exchange(OWNER_NONE, OWNER_GAME, .acquire_release) is .value(_);
};

/// Whether the device has called since `take`.
pub const Mixer.is_wanted := fn(mixer: *Mixer) -> b8 {
    return mixer.is_device_back.load(.acquire);
};

/// Only after a `take` that was true. The device's next call renders again.
pub const Mixer.give_back := fn(mixer: *Mixer) {
    mixer.owner.store(OWNER_NONE, .release);
};

/// `render` for the thread that took it, until it gives it back.
pub const Mixer.taken_render := fn(mixer: *mut Mixer, out: Slice(*mut f32))
requires out.count % mixer.channels == 0 and mixer.owner.load(.relaxed) == OWNER_GAME
{
    mixer.out_fill(out);
};

const Mixer.out_fill := fn(mixer: *mut Mixer, out: Slice(*mut f32)) {
    let block_values := BLOCK_FRAMES * mixer.channels;
    let mut filled: u64 = 0;
    while filled < out.count limit none {
        if mixer.held == 0 {
            mixer.block_render();
            mixer.held = block_values;
        }
        let start := block_values - mixer.held;
        let count := math.min(mixer.held, out.count - filled);
        storage.copy(out[filled .. filled + count], mixer.buses[MASTER][start .. start + count]);
        filled += count;
        mixer.held -= count;
    }
};

const Mixer.block_render := fn(mixer: *mut Mixer) {
    for bus in mixer.buses[..] {
        *bus = .{};
    }
    mixer.is_bus_filled = .{};
    // A queue's length at the most, so a game that keeps pushing cannot hold the block up.
    for _ in 0 .. SETTINGS_MAX {
        let .some(change) := mixer.settings.peek() else {
            break;
        };
        let bus := meta.enum_value(change.bus);
        mixer.bus_gain_goals[bus] = change.gain;
        mixer.chains[bus].settings_take(&change.settings);
        mixer.settings.consume();
    }
    for _ in 0 .. COMMANDS_MAX {
        let .some(command) := mixer.commands.peek() else {
            break;
        };
        mixer.command_run(command);
        mixer.commands.consume();
    }
    let mut playing: u32 = 0;
    for index in 0 .. TRACKS_MAX {
        mixer.stop_take(index);
        if mixer.tracks[index].is_playing {
            playing += 1;
            mixer.track_render(index);
        }
    }
    mixer.meters.tracks.store(playing, .relaxed);

    let values := BLOCK_FRAMES * mixer.channels;
    for index in 0 .. BUSES {
        // The master is the last of them, so by its turn it holds the others.
        let samples := mixer.buses[index][0 .. values];
        let is_ringing := mixer.chains[index].is_active();
        let gain_goal := mixer.bus_gain_goals[index];
        if not mixer.is_bus_filled[index] and not is_ringing {
            // Silence scaled, measured and added is silence.
            mixer.bus_gains[index] = gain_goal;
            continue;
        }
        if is_ringing {
            mixer.chains[index].render(samples, mixer.channels);
        }
        let gain_step := (gain_goal - mixer.bus_gains[index]) / convert.exact(f32, BLOCK_FRAMES);
        let mut gain := mixer.bus_gains[index];
        let mut peak: f32 = 0.0;
        if index != MASTER {
            mixer.is_bus_filled[MASTER] = true;
        }
        for frame in 0 .. BLOCK_FRAMES {
            gain += gain_step;
            for channel in 0 .. mixer.channels {
                let position := frame * mixer.channels + channel;
                samples[position] *= gain;
                peak = math.max(peak, math.abs(samples[position]));
                if index != MASTER {
                    mixer.buses[MASTER][position] += samples[position];
                }
            }
        }
        mixer.bus_gains[index] = gain_goal;
        peak_raise(&mixer.meters.bus_peaks[index], peak);
    }
    _ = mixer.meters.frames.add(BLOCK_FRAMES, .relaxed);
};

const Mixer.command_run := fn(mixer: *mut Mixer, command: *Command) {
    switch *command {
        case .start(start): {
            let track := &mut mixer.tracks[start.track];
            if track.is_playing {
                // Its last block goes into this one, down to nothing, so that taking a track does not click.
                track.stopping = .some(.replaced);
                track.fade_step = -track.fade / convert.exact(f32, BLOCK_FRAMES);
                mixer.track_render(start.track);
                if track.is_playing {
                    mixer.track_end(start.track, .replaced);
                }
            }
            *track = track_create(&start);
            track.matrix = matrix_of(&start.control.placement, start.source.channels, mixer.channels);
            track.matrix_goal = track.matrix;
        };
        case .control(change): {
            let track := &mut mixer.tracks[change.track];
            if track.is_playing and track.generation == change.generation {
                track.control = change.control;
                track.aim(mixer.channels);
            }
        };
    }
};

/// Sets what the track's matrix eases to over the next block, from the placement it has now. A point heard through two
/// ears has no matrix: it goes through the ears' own filters.
const Track.aim := fn(track: *mut Track, channels: u32) {
    if track.control.placement is .ears(_) and channels == 2 {
        return;
    }
    track.matrix_goal = matrix_of(&track.control.placement, track.source.channels, channels);
    track.is_matrix_moving = true;
};

/// Every block, after the starts, so a stop is found however long its start has waited.
const Mixer.stop_take := fn(mixer: *mut Mixer, index: u32) {
    let track := &mut mixer.tracks[index];
    let asked := mixer.stops[index].load(.acquire);
    if not track.is_playing or asked >> 32 != track.generation {
        return;
    }
    // At least one block, since a cut is a click.
    let frames := math.max(asked % FRACTION_ONE, BLOCK_FRAMES);
    let step := -track.fade / convert.round_nearest(f32, frames);
    // The same stop is seen again in every block of its fade, when it would give a slower one from here.
    if track.stopping is .none or step < track.fade_step {
        track.stopping = .some(.stopped);
        track.fade_step = step;
    }
};

const track_create := fn(start: *Start) -> Track {
    let is_faded := start.fade_in_frames > 0;
    return .{
        is_playing = true,
        generation = start.generation,
        bus = start.bus,
        source = start.source,
        length = if start.source.stream is .some(_) {
            u64.maximum
        } else {
            start.source.values.count / start.source.channels
        },
        loop_frame = start.loop_frame,
        control = start.control,
        gain = start.control.gain,
        fade = if is_faded { 0.0 } else { 1.0 },
        fade_step = if is_faded { 1.0 / convert.round_nearest(f32, start.fade_in_frames) } else { 0.0 },
    };
};

const Mixer.track_end := fn(mixer: *mut Mixer, index: u32, ending: Ending) {
    let track := &mut mixer.tracks[index];
    track.is_playing = false;
    mixer.meters.positions[index].store(0, .relaxed);
    // The game keeps fewer sounds under way than the queue holds.
    if mixer.events.push(.{ track = index, generation = track.generation, ending }) is .error(_) {
        meta.trap(.assert, "more sounds ended than were started");
    }
};

/// What each loudspeaker gets of each channel, `[to * SPEAKERS_MAX + from]`.
const matrix_of := fn(placement: *Placement, from: u32, to: u32) -> Matrix {
    let mut matrix := panner.spread(from, to);
    switch *placement {
        case .spread, .ears(_): {};
        case .balance(sides): {
            if to >= 2 {
                for index in 0 .. matrix.count {
                    matrix[index] *= if index / panner.SPEAKERS_MAX % 2 == 0 { sides.x } else { sides.y };
                }
            }
        };
        case .speakers(gains): {
            for index in 0 .. matrix.count {
                let is_used := index % panner.SPEAKERS_MAX < from;
                let gain := gains[index / panner.SPEAKERS_MAX] / convert.round_nearest(f32, from);
                matrix[index] = if is_used { gain } else { 0.0 };
            }
        };
    }
    return matrix;
};

/// One block of one track, added to its bus.
const Mixer.track_render := fn(mixer: *mut Mixer, index: u32) {
    let track := &mut mixer.tracks[index];
    let from := track.source.channels;
    let rate_hz := convert.round_nearest(f32, mixer.rate_hz);
    let is_silent := track.control.is_paused and track.gain <= 0.0;
    if is_silent {
        // Paused it stands still. Stopped as well it is over, with nothing left to fade.
        if let .some(ending) := track.stopping {
            mixer.track_end(index, ending);
        }
        return;
    }
    if not mixer.track_draw(track) {
        if let .some(ending) := track.stopping {
            mixer.track_end(index, ending);
        }
        return;
    }

    // The level: the voice's gain, which eases to a new one over the block, under the fade.
    let frames := convert.exact(f32, BLOCK_FRAMES);
    let gain_goal := if track.control.is_paused { 0.0 } else { track.control.gain };
    let gain_before := track.gain;
    let gain_step := (gain_goal - gain_before) / frames;
    let mut peak: f32 = 0.0;
    let mut poison: f32 = 0.0;
    for frame in 0 .. BLOCK_FRAMES {
        track.gain += gain_step;
        track.fade = math.clamp(track.fade + track.fade_step, 0.0 ..= 1.0);
        for channel in 0 .. from {
            let sample := &mut mixer.drawn[frame * from + channel];
            // Zero, or a NaN that stays for a NaN or an infinity, neither of which any comparison would show.
            poison += *sample * 0.0;
            if math.abs(*sample) > peak {
                peak = math.abs(*sample);
            }
            *sample *= track.gain * track.fade;
        }
    }
    let loudest := peak * math.max(track.gain, gain_before);
    track.gain = gain_goal;
    if math.is_nan(poison) or loudest > SAMPLE_MAX {
        mixer.track_end(index, .not_finite);
        return;
    }
    peak_raise(&mixer.meters.peaks[index], peak * track.gain * track.fade);

    let samples := mixer.track_place(track);
    track.filter.render(&track.control, rate_hz, samples, mixer.channels);
    let bus := &mut mixer.buses[meta.enum_value(track.bus)];
    for position in 0 .. samples.count {
        bus[position] += samples[position];
    }
    mixer.is_bus_filled[meta.enum_value(track.bus)] = true;
    mixer.meters.positions[index].store(track.frame, .relaxed);

    if let .some(ending) := track.stopping and track.fade <= 0.0 {
        mixer.track_end(index, ending);
    } else if track.frame >= track.length {
        mixer.track_end(index, .finished);
    }
};

/// From the track's own channels into the device's.
const Mixer.track_place := fn(mixer: *mut Mixer, track: *mut Track) -> Slice(*mut f32) {
    let from := track.source.channels;
    let to := mixer.channels;
    let out := mixer.placed[0 .. BLOCK_FRAMES * to];
    if let .ears(ears) := track.control.placement and to == 2 {
        // A point sends one signal. A stereo sound keeps its loudness there and loses its image.
        for frame in 0 .. BLOCK_FRAMES {
            let mut sum: f32 = 0.0;
            for channel in 0 .. from {
                sum += mixer.drawn[frame * from + channel];
            }
            mixer.middle[frame] = sum / convert.round_nearest(f32, from);
        }
        track.ears.render(&ears, convert.round_nearest(f32, mixer.rate_hz), mixer.middle[..], out);
        return out;
    }
    if not track.is_matrix_moving {
        // Where the placement has stood for a block, each loudspeaker gets the same of each channel throughout.
        for frame in 0 .. BLOCK_FRAMES {
            for speaker in 0 .. to {
                let mut sum: f32 = 0.0;
                for channel in 0 .. from {
                    sum += mixer.drawn[frame * from + channel] * track.matrix[speaker * panner.SPEAKERS_MAX + channel];
                }
                out[frame * to + speaker] = sum;
            }
        }
        return out;
    }
    let goal := track.matrix_goal;
    let mut steps: Matrix = .{};
    for index in 0 .. goal.count {
        steps[index] = (goal[index] - track.matrix[index]) / convert.exact(f32, BLOCK_FRAMES);
    }
    for frame in 0 .. BLOCK_FRAMES {
        let along := convert.round_nearest(f32, frame + 1);
        for speaker in 0 .. to {
            let mut sum: f32 = 0.0;
            for channel in 0 .. from {
                let cell := speaker * panner.SPEAKERS_MAX + channel;
                sum += mixer.drawn[frame * from + channel] * (track.matrix[cell] + steps[cell] * along);
            }
            out[frame * to + speaker] = sum;
        }
    }
    track.matrix = goal;
    track.is_matrix_moving = false;
    return out;
};

/// Reads one block of the track into `drawn` at its own pitch and moves it on. False where a stream has nothing yet: the
/// track then waits in place, since a gap that lets the music go on is a jump as well as a gap.
const Mixer.track_draw := fn(mixer: *mut Mixer, track: *mut Track) -> b8 {
    let from := track.source.channels;
    let rates := convert.exact(f64, track.source.rate_hz) / convert.exact(f64, mixer.rate_hz);
    let step := math.clamp(rates * track.control.ratio, STEP_MIN ..= STEP_MAX);
    let step_fixed := convert.round_nearest(u64, step * convert.exact(f64, FRACTION_ONE));
    let last := track.fraction + step_fixed * (BLOCK_FRAMES - 1);
    let count := (last >> 32) + TAPS;
    if not mixer.stream_is_ready(track, count) {
        return false;
    }

    if step_fixed == FRACTION_ONE and track.fraction == 0 {
        // Sample for sample, so that a sound at the device's own rate comes through exactly. It is read into `drawn`
        // at once, with no `reach` between.
        track.frames_gather(TAPS_BEFORE, BLOCK_FRAMES, mixer.drawn[..]);
    } else {
        track.frames_gather(0, count, mixer.reach[..]);
        let mut weights: f32[TAPS] = .{};
        let mut at := track.fraction;
        for frame in 0 .. BLOCK_FRAMES {
            let first := at >> 32;
            let place := convert.round_nearest(f32, at % FRACTION_ONE) / 0x1p32 * convert.exact(f32, PHASES);
            let phase := math.min(convert.truncate(u64, place), PHASES - 1);
            let between := place - convert.exact(f32, phase);
            let near := KERNEL[phase * TAPS .. (phase + 1) * TAPS];
            let far := KERNEL[(phase + 1) * TAPS .. (phase + 2) * TAPS];
            // The same for every channel, so they are worked out once.
            for tap in 0 .. TAPS {
                weights[tap] = near[tap] + (far[tap] - near[tap]) * between;
            }
            for channel in 0 .. from {
                let mut sum: f32 = 0.0;
                for tap in 0 .. TAPS {
                    sum += mixer.reach[(first + tap) * from + channel] * weights[tap];
                }
                mixer.drawn[frame * from + channel] = sum;
            }
            at += step_fixed;
        }
    }

    let moved := track.fraction + step_fixed * BLOCK_FRAMES;
    track.frame += moved >> 32;
    track.fraction = moved % FRACTION_ONE;
    if let .some(stream) := track.source.stream {
        stream.release_before(math.subtract_saturate(track.frame, TAPS / 2));
    } else if let .some(start) := track.loop_frame and track.frame >= track.length {
        track.frame = start + (track.frame - track.length) % (track.length - start);
        track.has_looped = true;
    }
    return true;
};

/// Whether a stream holds what the `count` frames around the track's place need. A source that is no stream always
/// does. A stream short of it plays nothing, and counts an underrun once it has begun.
const Mixer.stream_is_ready := fn(mixer: *mut Mixer, track: *mut Track, count: u64) -> b8 {
    let .some(stream) := track.source.stream else {
        return true;
    };
    track.length = stream.end.load(.acquire);
    let written := stream.written.load(.acquire);
    let needed := math.min(track.frame + count - TAPS_BEFORE, track.length);
    if written < needed {
        if track.has_begun {
            _ = mixer.meters.underruns.add(1, .relaxed);
        }
        return false;
    }
    track.has_begun = true;
    return true;
};

/// Copies `count` frames into `target`, from the one `first` frames on from the track's place, as they sound: a loop's
/// seam closed and silence past an end. What the source holds as it is goes in one copy per run, and only the seam and
/// the ends are read frame by frame.
const Track.frames_gather := fn(track: *Track, first: u64, count: u64, target: Slice(*mut f32)) {
    let channels := track.source.channels;
    let mut done: u64 = 0;
    while done < count limit iterations count {
        let at := track.frame + first + done;
        let plain := track.frames_plain(at, count - done);
        if plain == 0 {
            track.frame_gather(at, target[done * channels .. (done + 1) * channels]);
            done += 1;
            continue;
        }
        track.frames_copy(at - TAPS_BEFORE, plain, target[done * channels .. (done + plain) * channels]);
        done += plain;
    }
};

/// How many frames from `at` the source holds as they sound, at most `frames_max`; none where `at` is before the first
/// frame, at a loop's seam or at an end.
const Track.frames_plain := fn(track: *Track, at: u64, frames_max: u64) -> u64 {
    if at < TAPS_BEFORE {
        return 0;
    }
    let frame := at - TAPS_BEFORE;
    if frame >= track.length {
        return 0;
    }
    // Behind a loop's start lies its end, once it has been round.
    if let .some(start) := track.loop_frame {
        if track.has_looped and frame < start {
            return 0;
        }
    }
    return math.min(frames_max, track.length - frame);
};

/// The one frame that sounds at `at`, in `target`.
const Track.frame_gather := fn(track: *Track, at: u64, target: Slice(*mut f32)) {
    let found := if at < TAPS_BEFORE { .none } else { track.frame_at(at - TAPS_BEFORE) };
    // Before the first frame lies silence, or the end of a loop that has come round.
    let wrapped := if at < TAPS_BEFORE and track.has_looped { track.frame_before(TAPS_BEFORE - at) } else { found };
    for channel in 0 .. track.source.channels {
        target[channel] = if let .some(frame) := wrapped {
            track.source.value(frame, channel)
        } else {
            0.0
        };
    }
};

/// Copies `frames` frames of the source from `frame` on, a stream's in as many runs as its ring wraps.
const Track.frames_copy := fn(track: *Track, frame: u64, frames: u64, target: Slice(*mut f32)) {
    let channels := track.source.channels;
    let .some(stream) := track.source.stream else {
        storage.copy(target, track.source.values[frame * channels .. (frame + frames) * channels]);
        return;
    };
    let mut done: u64 = 0;
    while done < frames limit iterations frames {
        let run := stream.run(frame + done, frames - done);
        storage.copy(target[done * channels .. done * channels + run.count], run);
        done += run.count / channels;
    }
};

/// The source's frame that sounds at `at`, `.none` past its end.
const Track.frame_at := fn(track: *Track, at: u64) -> ?u64 {
    if let .some(start) := track.loop_frame {
        if at >= track.length {
            return .some(start + (at - track.length) % (track.length - start));
        }
        // Behind a loop's start lies its end, once it has been round.
        if track.has_looped and at < start {
            return .some(track.length - 1 - (start - at - 1) % (track.length - start));
        }
        return .some(at);
    }
    return if at < track.length { .some(at) } else { .none };
};

/// `back` frames before the source's first one, in a loop that starts there.
const Track.frame_before := fn(track: *Track, back: u64) -> ?u64 {
    let .some(start) := track.loop_frame else {
        return .none;
    };
    return .some(track.length - 1 - (start + back - 1) % (track.length - start));
};

const Source.value := fn(source: *Source, frame: u64, channel: u32) -> f32 {
    if let .some(stream) := source.stream {
        return stream.value(frame, channel);
    }
    return source.values[frame * source.channels + channel];
};
