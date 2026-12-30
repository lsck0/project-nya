//! What a bus does to the sound that passes through it: pass filters, three bands of tone, a compressor, an echo, the
//! echoes of the walls around the listener, a reverb, a mono fold and a limiter, in that order. Every setting eases to a
//! new value over a few milliseconds, and a unit that is off costs nothing. A number out of its range is brought into it,
//! and a NaN is the default, so a settings file or a slider cannot stop the sound.
//!
//! ```nya
//! context.audio.effects_set(.sound, .{ pass = .{ lowpass_hz = 500.0 } });       // under water
//! context.audio.effects_set(.master, .{ limiter = .{ is_enabled = true } });
//! ```
scope effects;

const arena := scope "std/arena";
const convert := scope "std/convert";
const math := scope "std/math";
const meta := scope "std/meta";
const panner := scope "engine/audio/panner";

/// What the parameters step by.
pub const BLOCK_FRAMES: u64 = 32;
pub const CHANNELS_MAX: u32 = 8;

/// How long a new setting takes, in milliseconds.
pub const SMOOTHING_MS: f32 = 20.0;

/// Frames an echo holds for each side, 680 ms at 48 kHz. A longer delay is cut to it.
pub const ECHO_FRAMES: u64 = 32768;

/// Echoes of the listener's surroundings, and the frames they look back over: a wall 58 m away at 48 kHz.
pub const TAPS: u64 = 6;
pub const REFLECTION_FRAMES: u64 = 16384;

/// Past this a bell squeals instead of colouring a sound.
pub const TONE_DB_MAX: f32 = 24.0;

/// Resonant filters of 12 dB an octave at either end of the band. 0 Hz is off for each.
pub const Pass := struct {
    lowpass_hz: f32 = 0.0;
    highpass_hz: f32 = 0.0;
    /// 0.707 is flat up to the corner, more rings there.
    resonance: f32 = 0.7071;
    glide_ms: f32 = SMOOTHING_MS;
};

/// A low shelf, a bell and a high shelf. 0 dB leaves a band alone.
pub const Equalizer := struct {
    low_db: f32 = 0.0;
    mid_db: f32 = 0.0;
    high_db: f32 = 0.0;
    low_hz: f32 = 200.0;
    mid_hz: f32 = 1000.0;
    high_hz: f32 = 5000.0;
    mid_q: f32 = 0.7;
};

/// Turns down what is louder than the threshold, all channels alike so the image stays where it is.
pub const Compressor := struct {
    is_enabled: b8 = false;
    /// In dB of full scale.
    threshold_db: f32 = -18.0;
    /// Decibels in for each decibel out above the threshold.
    ratio: f32 = 4.0;
    attack_ms: f32 = 10.0;
    release_ms: f32 = 120.0;
    /// Given back after.
    makeup_db: f32 = 0.0;
};

/// Repeats that fade and dull each time round.
pub const Echo := struct {
    is_enabled: b8 = false;
    delay_ms: f32 = 320.0;
    /// The share of each repeat that feeds the next, 0 to 0.95.
    feedback: f32 = 0.35;
    wet: f32 = 0.3;
    lowpass_hz: f32 = 3500.0;
};

/// A room around a bus.
pub const Reverb := struct {
    /// How long the tail rings, 0 to 0.97. 0 is off; at 1 it would never end.
    room_size: f32 = 0.0;
    /// How fast the treble dies in the tail, 0 to 1.
    damping: f32 = 0.0;
    wet: f32 = 0.3;
    dry: f32 = 1.0;
    /// How far apart the two sides' rooms are, 0 to 1.
    width: f32 = 1.0;
};

/// Holds every sample under the ceiling: it turns down at once and lets go slowly.
pub const Limiter := struct {
    is_enabled: b8 = false;
    /// In dB of full scale.
    ceiling_db: f32 = -1.0;
    release_ms: f32 = 80.0;
};

pub const Effects := struct {
    pass: Pass = .{};
    equalizer: Equalizer = .{};
    compressor: Compressor = .{};
    echo: Echo = .{};
    reverb: Reverb = .{};
    limiter: Limiter = .{};
};

/// The highest frequency, the longest time in milliseconds and the furthest level in decibels a setting may name.
const HZ_MAX: f32 = 96000.0;
const TIME_MS_MAX: f32 = 60000.0;
const LEVEL_DB_MAX: f32 = 120.0;
const SHARE_MAX: f32 = 16.0;

/// The same with every number in the range the units work with. `Audio.effects_set` does it on the game's thread, for
/// the mixer works with what it is given.
pub const Effects.bounded := fn(chosen: *Effects) -> Effects {
    let plain: Effects = .{};
    let mut bounded := *chosen;
    let pass := &mut bounded.pass;
    number_bound(&mut pass.lowpass_hz, 0.0 ..= HZ_MAX, plain.pass.lowpass_hz);
    number_bound(&mut pass.highpass_hz, 0.0 ..= HZ_MAX, plain.pass.highpass_hz);
    number_bound(&mut pass.resonance, 0.1 ..= 100.0, plain.pass.resonance);
    number_bound(&mut pass.glide_ms, 1.0 ..= TIME_MS_MAX, plain.pass.glide_ms);
    let tone := &mut bounded.equalizer;
    number_bound(&mut tone.low_db, -TONE_DB_MAX ..= TONE_DB_MAX, plain.equalizer.low_db);
    number_bound(&mut tone.mid_db, -TONE_DB_MAX ..= TONE_DB_MAX, plain.equalizer.mid_db);
    number_bound(&mut tone.high_db, -TONE_DB_MAX ..= TONE_DB_MAX, plain.equalizer.high_db);
    number_bound(&mut tone.low_hz, 20.0 ..= HZ_MAX, plain.equalizer.low_hz);
    number_bound(&mut tone.mid_hz, 20.0 ..= HZ_MAX, plain.equalizer.mid_hz);
    number_bound(&mut tone.high_hz, 20.0 ..= HZ_MAX, plain.equalizer.high_hz);
    number_bound(&mut tone.mid_q, 0.05 ..= 100.0, plain.equalizer.mid_q);
    let compressor := &mut bounded.compressor;
    number_bound(&mut compressor.threshold_db, -LEVEL_DB_MAX ..= LEVEL_DB_MAX, plain.compressor.threshold_db);
    number_bound(&mut compressor.ratio, 1.0 ..= 1000.0, plain.compressor.ratio);
    number_bound(&mut compressor.attack_ms, 0.01 ..= TIME_MS_MAX, plain.compressor.attack_ms);
    number_bound(&mut compressor.release_ms, 0.01 ..= TIME_MS_MAX, plain.compressor.release_ms);
    number_bound(&mut compressor.makeup_db, 0.0 ..= TONE_DB_MAX, plain.compressor.makeup_db);
    let echo := &mut bounded.echo;
    number_bound(&mut echo.delay_ms, 1.0 ..= TIME_MS_MAX, plain.echo.delay_ms);
    number_bound(&mut echo.feedback, 0.0 ..= 0.95, plain.echo.feedback);
    number_bound(&mut echo.wet, 0.0 ..= SHARE_MAX, plain.echo.wet);
    number_bound(&mut echo.lowpass_hz, 20.0 ..= HZ_MAX, plain.echo.lowpass_hz);
    let reverb := &mut bounded.reverb;
    number_bound(&mut reverb.room_size, 0.0 ..= 0.97, plain.reverb.room_size);
    number_bound(&mut reverb.damping, 0.0 ..= 1.0, plain.reverb.damping);
    number_bound(&mut reverb.wet, 0.0 ..= SHARE_MAX, plain.reverb.wet);
    number_bound(&mut reverb.dry, 0.0 ..= SHARE_MAX, plain.reverb.dry);
    number_bound(&mut reverb.width, 0.0 ..= 1.0, plain.reverb.width);
    let limiter := &mut bounded.limiter;
    number_bound(&mut limiter.ceiling_db, -LEVEL_DB_MAX ..= 0.0, plain.limiter.ceiling_db);
    number_bound(&mut limiter.release_ms, 0.01 ..= TIME_MS_MAX, plain.limiter.release_ms);
    return bounded;
};

const number_bound := fn(value: *mut f32, range: RangeInclusive(f32), instead: f32) {
    *value = if math.is_nan(*value) { instead } else { math.clamp(*value, range) };
};

/// One echo off something around the listener.
pub const Tap := struct {
    delay_s: f32 = 0.0;
    /// 0 is silent.
    gain: f32 = 0.0;
    /// Where the surface is, from -1 on the left to 1 on the right.
    pan: f32 = 0.0;
    lowpass_hz: f32 = 0.0;
};

pub const Reflections := struct {
    taps: Tap[TAPS] = .{};
};

pub const Reflections.is_audible := fn(reflections: *Reflections) -> b8 {
    for tap in reflections.taps[..] {
        if tap.gain > 0.0 {
            return true;
        }
    }
    return false;
};

/// Everything the mixer is told about one bus at once.
pub const Settings := struct {
    effects: Effects = .{};
    reflections: Reflections = .{};
    is_mono: b8 = false;
    lines: Lines = .{};
};

pub const Settings.is_active := fn(settings: *Settings) -> b8 {
    let chosen := &settings.effects;
    let tone := &chosen.equalizer;
    return chosen.pass.lowpass_hz > 0.0 or chosen.pass.highpass_hz > 0.0 or tone.low_db != 0.0 or tone.mid_db != 0.0
        or tone.high_db != 0.0 or chosen.compressor.is_enabled or chosen.echo.is_enabled or chosen.reverb.room_size > 0.0
        or chosen.limiter.is_enabled or settings.is_mono or settings.reflections.is_audible();
};

// THE LINES

/// A bus's long memories, 458 KiB with all three. The thread that sets the effects makes the ones a setting needs, so
/// the mixer never does.
pub const Lines := struct {
    reverb: ?*mut ReverbLines = .none;
    echo: ?*mut EchoLine = .none;
    reflection: ?*mut ReflectionLine = .none;
};

pub const Lines.ensure := fn(
    lines: *mut Lines,
    settings: *Settings,
    memory: *mut arena.Arena,
) -> Result(void, arena.OutOfMemory) {
    if settings.effects.reverb.room_size > 0.0 and lines.reverb is .none {
        lines.reverb = .some(memory.push(ReverbLines)!);
    }
    if settings.effects.echo.is_enabled and lines.echo is .none {
        lines.echo = .some(memory.push(EchoLine)!);
    }
    if settings.reflections.is_audible() and lines.reflection is .none {
        lines.reflection = .some(memory.push(ReflectionLine)!);
    }
};

/// The two sides a tail is made for, whatever the device: tails of their own for each loudspeaker smear and place
/// nothing. Even channels are left in every layout of SDL's and odd ones right.
const SIDES: u32 = 2;

const COMBS: u64 = 4;
const ALLPASSES: u64 = 2;

/// Freeverb's delays, in frames at 44.1 kHz. They share no factor, since shared ones stack echoes into a metallic ring.
const COMB_FRAMES: f32[COMBS] = .{ 1116, 1188, 1277, 1356 };
const ALLPASS_FRAMES: f32[ALLPASSES] = .{ 556, 441 };
const LINES_RATE_HZ: f32 = 44100.0;

/// How much longer the right side's delays are, prime as well, so the two never fall in step.
const SPREAD_FRAMES: f32 = 23.0;

/// The longest delay a line holds, enough up to 98 kHz. Above, the room is a little smaller.
const LINE_FRAMES: u64 = 3072;

/// Four combs sum, so each is fed little.
const REVERB_FEED: f32 = 0.015;
const ALLPASS_FEEDBACK: f32 = 0.5;

const ReverbLine := struct {
    buffer: f32[LINE_FRAMES] = .{};
    length: u64 = 1;
    cursor: u64 = 0;
    /// The one pole in a comb's feedback, which takes treble off each time round.
    damped: f32 = 0.0;
};

pub const ReverbLines := struct {
    combs: ReverbLine[COMBS][SIDES] = .{};
    allpasses: ReverbLine[ALLPASSES][SIDES] = .{};
};

pub const EchoLine := struct {
    buffer: f32[ECHO_FRAMES][SIDES] = .{};
    cursor: u64 = 0;
};

pub const ReflectionLine := struct {
    buffer: f32[REFLECTION_FRAMES] = .{};
    cursor: u64 = 0;
};

const ReverbLine.reset := fn(line: *mut ReverbLine, frames: f32, rate_hz: f32) {
    let scaled := convert.truncate(u64, frames * rate_hz / LINES_RATE_HZ);
    line.length = math.clamp(scaled, 1 ..= LINE_FRAMES);
    line.cursor = 0;
    line.damped = 0.0;
    line.buffer = .{};
};

const ReverbLines.reset := fn(lines: *mut ReverbLines, rate_hz: f32) {
    for side in 0 .. SIDES {
        let spread := if side == 0 { 0.0 } else { SPREAD_FRAMES };
        for index in 0 .. COMBS {
            lines.combs[side][index].reset(COMB_FRAMES[index] + spread, rate_hz);
        }
        for index in 0 .. ALLPASSES {
            lines.allpasses[side][index].reset(ALLPASS_FRAMES[index] + spread, rate_hz);
        }
    }
};

const ReverbLine.comb := fn(line: *mut ReverbLine, input: f32, room_size: f32, damping: f32) -> f32 {
    let delayed := line.buffer[line.cursor];
    line.damped = panner.settled(delayed * (1.0 - damping) + line.damped * damping);
    line.buffer[line.cursor] = input * REVERB_FEED + line.damped * room_size;
    line.cursor += 1;
    if line.cursor >= line.length {
        line.cursor = 0;
    }
    return delayed;
};

const ReverbLine.allpass := fn(line: *mut ReverbLine, input: f32) -> f32 {
    let delayed := line.buffer[line.cursor];
    line.buffer[line.cursor] = panner.settled(input + delayed * ALLPASS_FEEDBACK);
    line.cursor += 1;
    if line.cursor >= line.length {
        line.cursor = 0;
    }
    return delayed - input;
};

/// `delay` frames behind `cursor`, between two frames. The buffer's length is a power of two, so a mask wraps it.
const delayed_read := fn(buffer: Slice(*f32), cursor: u64, delay: f32) -> f32
requires (buffer.count & (buffer.count - 1)) == 0
{
    let whole := convert.truncate(u64, delay);
    let fraction := delay - convert.round_nearest(f32, whole);
    let mask := buffer.count - 1;
    let back := (cursor + buffer.count - whole) & mask;
    let newer := buffer[back];
    let older := buffer[(back + mask) & mask];
    return newer + (older - newer) * fraction;
};

// SECOND ORDER SECTIONS

const Shape := enum u8 {
    lowpass;
    highpass;
    low_shelf;
    bell;
    high_shelf;
};

/// Transposed direct form II, one pair of states for each channel.
const Biquad := struct {
    b0: f32 = 1.0;
    b1: f32 = 0.0;
    b2: f32 = 0.0;
    a1: f32 = 0.0;
    a2: f32 = 0.0;
    first: f32[CHANNELS_MAX] = .{};
    second: f32[CHANNELS_MAX] = .{};
};

/// The formulas of the audio EQ cookbook. The passes ignore `gain_db`, the shelves, whose slope is one, `q`.
const Biquad.tune := fn(biquad: *mut Biquad, shape: Shape, hz: f32, q: f32, gain_db: f32, rate_hz: f32)
requires hz > 0.0 and q > 0.0
{
    let omega := math.tau * hz / rate_hz;
    let cosine := math.cos(omega);
    let alpha := math.sin(omega) / (2.0 * q);
    let amplitude := math.pow(10.0, gain_db / 40.0);
    let slope := math.sqrt(2.0 * amplitude) * math.sin(omega);
    let above := amplitude + 1.0;
    let below := amplitude - 1.0;
    let (b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) := switch shape {
        case .lowpass: {
            let share := 1.0 - cosine;
            (share / 2, share, share / 2, 1.0 + alpha, -2.0 * cosine, 1.0 - alpha)
        };
        case .highpass: {
            let share := 1.0 + cosine;
            (share / 2, -share, share / 2, 1.0 + alpha, -2.0 * cosine, 1.0 - alpha)
        };
        case .bell: {
            (
                1.0 + alpha * amplitude,
                -2.0 * cosine,
                1.0 - alpha * amplitude,
                1.0 + alpha / amplitude,
                -2.0 * cosine,
                1.0 - alpha / amplitude,
            )
        };
        case .low_shelf: {
            (
                amplitude * (above - below * cosine + slope),
                2.0 * amplitude * (below - above * cosine),
                amplitude * (above - below * cosine - slope),
                above + below * cosine + slope,
                -2.0 * (below + above * cosine),
                above + below * cosine - slope,
            )
        };
        case .high_shelf: {
            (
                amplitude * (above + below * cosine + slope),
                -2.0 * amplitude * (below + above * cosine),
                amplitude * (above + below * cosine - slope),
                above - below * cosine + slope,
                2.0 * (below - above * cosine),
                above - below * cosine - slope,
            )
        };
    };
    biquad.b0 = b0 / a0;
    biquad.b1 = b1 / a0;
    biquad.b2 = b2 / a0;
    biquad.a1 = a1 / a0;
    biquad.a2 = a2 / a0;
};

const Biquad.render := fn(biquad: *mut Biquad, samples: Slice(*mut f32), channels: u32) {
    for channel in 0 .. channels {
        let mut first := biquad.first[channel];
        let mut second := biquad.second[channel];
        for frame in 0 .. samples.count / channels {
            let sample := &mut samples[frame * channels + channel];
            let input := *sample;
            let output := biquad.b0 * input + first;
            first = biquad.b1 * input - biquad.a1 * output + second;
            second = biquad.b2 * input - biquad.a2 * output;
            *sample = output;
        }
        biquad.first[channel] = panner.settled(first);
        biquad.second[channel] = panner.settled(second);
    }
};

const Biquad.silence := fn(biquad: *mut Biquad) {
    biquad.first = .{};
    biquad.second = .{};
};

/// One pass filter. It fades in and out instead of switching, since a section near half the rate starts badly, and
/// sweeps from the cutoff where it does nothing and back to it.
const PassState := struct {
    shape: Shape;
    open_hz: f32;
    hz: f32;
    /// How much of the filtered sound is heard, 0 to 1.
    mix: f32 = 0.0;
    /// What the section was last tuned for, so a pass that has settled is not tuned again.
    tuned_hz: f32 = 0.0;
    tuned_resonance: f32 = 0.0;
    biquad: Biquad = .{};
};

const PassState.create := fn(shape: Shape, open_hz: f32) -> PassState {
    return .{ shape, open_hz, hz = open_hz };
};

const PassState.render := fn(
    pass: *mut PassState,
    cutoff_hz: f32,
    resonance: f32,
    ease: f32,
    rate_hz: f32,
    samples: Slice(*mut f32),
    channels: u32,
)
requires samples.count <= BLOCK_FRAMES * CHANNELS_MAX
{
    let is_wanted := cutoff_hz > 0.0;
    if not is_wanted and pass.mix <= 0.0 {
        return;
    }
    let goal_hz := if is_wanted { cutoff_hz } else { pass.open_hz };
    if math.abs(pass.hz - goal_hz) < goal_hz * 1e-3 {
        pass.hz = goal_hz;
    } else {
        // Over the logarithm, so a sweep sounds even.
        pass.hz = math.exp(math.lerp(math.ln(pass.hz), math.ln(goal_hz), ease));
    }
    let mix_before := pass.mix;
    let mix_goal: f32 = if is_wanted { 1.0 } else { 0.0 };
    pass.mix += (mix_goal - pass.mix) * ease;
    if not is_wanted and pass.mix < 1e-3 {
        *pass = .create(pass.shape, pass.open_hz);
        return;
    }
    let is_fading := mix_before < 1.0 or pass.mix < 1.0;
    // Only the fade reads it, and then only what was copied into it.
    let mut dry := meta.unwritten(f32[BLOCK_FRAMES * CHANNELS_MAX]);
    if is_fading {
        for index in 0 .. samples.count {
            dry[index] = samples[index];
        }
    }
    if pass.tuned_hz != pass.hz or pass.tuned_resonance != resonance {
        pass.biquad.tune(pass.shape, pass.hz, resonance, 0.0, rate_hz);
        pass.tuned_hz = pass.hz;
        pass.tuned_resonance = resonance;
    }
    pass.biquad.render(samples, channels);
    if not is_fading {
        return;
    }
    let frames := samples.count / channels;
    let step := (pass.mix - mix_before) / convert.round_nearest(f32, frames);
    for frame in 0 .. frames {
        let mix := mix_before + step * convert.round_nearest(f32, frame + 1);
        for channel in 0 .. channels {
            let index := frame * channels + channel;
            samples[index] = math.lerp(dry[index], samples[index], mix);
        }
    }
    if pass.mix > 0.9999 {
        pass.mix = 1.0;
    }
};

// THE CHAIN

const BANDS: u64 = 3;
const BAND_SHAPES: Shape[BANDS] = .{ .low_shelf, .bell, .high_shelf };

const HIGHPASS_OPEN_HZ: f32 = 10.0;

/// The state of one bus. It belongs to the mixer; what the game sets arrives in `settings_take`.
pub const Chain := struct {
    rate_hz: f32;
    settings: Settings = .{};
    lowpass: PassState;
    highpass: PassState;
    resonance: f32 = 0.7071;
    bands: Biquad[BANDS] = .{};
    band_db: f32[BANDS] = .{};
    /// What each band was last tuned for, `.none` after a change of its frequency.
    band_tuned_db: (?f32)[BANDS] = .{};
    /// The compressor's peak over all channels, and the gain it leaves.
    envelope: f32 = 0.0;
    compressor_gain: f32 = 1.0;
    echo: EchoState = .{};
    taps: TapState[TAPS] = .{};
    taps_running: b8 = false;
    reverb: ReverbState = .{};
    limiter_gain: f32 = 1.0;
};

const EchoState := struct {
    delay: f32 = 0.0;
    wet: f32 = 0.0;
    feedback: f32 = 0.0;
    damped: f32[SIDES] = .{};
    is_running: b8 = false;
};

const TapState := struct {
    delay: f32 = 0.0;
    gain: f32 = 0.0;
    pan: f32 = 0.0;
    coefficient: f32 = 1.0;
    damped: f32 = 0.0;
};

const ReverbState := struct {
    room_size: f32 = 0.0;
    damping: f32 = 0.0;
    wet: f32 = 0.0;
    dry: f32 = 1.0;
    width: f32 = 1.0;
    is_running: b8 = false;
};

/// Below half the rate by enough that a filter there is still well behaved, and does nothing one can hear.
const lowpass_open_hz := fn(rate_hz: f32) -> f32 {
    return rate_hz * 0.45;
};

pub const Chain.create := fn(rate_hz: f32) -> Chain {
    return .{
        rate_hz,
        lowpass = .create(.lowpass, lowpass_open_hz(rate_hz)),
        highpass = .create(.highpass, HIGHPASS_OPEN_HZ),
    };
};

pub const Chain.settings_take := fn(chain: *mut Chain, settings: *Settings) {
    // A band's frequency may move under a gain that has settled, which by itself would not tune it again.
    chain.band_tuned_db = .{};
    chain.settings = *settings;
};

/// Whether anything would come of `render`: a unit is on, or one still fades or rings.
pub const Chain.is_active := fn(chain: *Chain) -> b8 {
    return chain.settings.is_active() or chain.lowpass.mix > 0.0 or chain.highpass.mix > 0.0
        or chain.compressor_gain != 1.0 or chain.echo.is_running or chain.taps_running or chain.reverb.is_running
        or chain.limiter_gain < 1.0 or chain.bands_ring();
};

const Chain.bands_ring := fn(chain: *Chain) -> b8 {
    for db in chain.band_db[..] {
        if *db != 0.0 {
            return true;
        }
    }
    return false;
};

/// The share of the way to a target one block goes at this time constant.
const block_ease := fn(milliseconds: f32, rate_hz: f32) -> f32 {
    return 1.0 - math.exp(-convert.exact(f32, BLOCK_FRAMES) / (math.max(milliseconds, 1.0) * 0.001 * rate_hz));
};

const time_coefficient := fn(milliseconds: f32, rate_hz: f32) -> f32 {
    return 1.0 - math.exp(-1.0 / (math.max(milliseconds, 0.01) * 0.001 * rate_hz));
};

/// `samples` holds whole blocks, so what a bus does never depends on how much the device asked for at once.
pub const Chain.render := fn(chain: *mut Chain, samples: Slice(*mut f32), channels: u32)
requires channels >= 1 and channels <= CHANNELS_MAX and samples.count % (BLOCK_FRAMES * channels) == 0
{
    let wanted := chain.settings.effects;
    let rate_hz := chain.rate_hz;
    let ease := block_ease(SMOOTHING_MS, rate_hz);
    let pass_ease := block_ease(wanted.pass.glide_ms, rate_hz);
    let open_hz := lowpass_open_hz(rate_hz);
    let low_hz := wanted.pass.lowpass_hz;
    let high_hz := wanted.pass.highpass_hz;
    let lowpass_hz := if low_hz > 0.0 { math.clamp(low_hz, 20.0 ..= open_hz) } else { 0.0 };
    let highpass_hz := if high_hz > 0.0 { math.clamp(high_hz, HIGHPASS_OPEN_HZ ..= open_hz) } else { 0.0 };
    let resonance := math.max(wanted.pass.resonance, 0.1);

    let block_values := BLOCK_FRAMES * channels;
    for index in 0 .. samples.count / block_values {
        let run := samples[index * block_values .. (index + 1) * block_values];
        chain.resonance += (resonance - chain.resonance) * ease;
        if math.abs(chain.resonance - resonance) < 1e-3 {
            chain.resonance = resonance;
        }
        chain.lowpass.render(lowpass_hz, chain.resonance, pass_ease, rate_hz, run, channels);
        chain.highpass.render(highpass_hz, chain.resonance, pass_ease, rate_hz, run, channels);
        chain.equalize(&wanted.equalizer, ease, run, channels);
        if wanted.compressor.is_enabled or chain.compressor_gain != 1.0 {
            chain.compress(&wanted.compressor, run, channels);
        }
        if let .some(line) := chain.settings.lines.echo and (wanted.echo.is_enabled or chain.echo.is_running) {
            chain.echo_render(&wanted.echo, line, ease, run, channels);
        }
        if let .some(line) := chain.settings.lines.reflection {
            chain.reflect(line, ease, run, channels);
        }
        if let .some(
            lines,
        ) := chain.settings.lines.reverb and (wanted.reverb.room_size > 0.0 or chain.reverb.is_running) {
            chain.reverberate(&wanted.reverb, lines, ease, run, channels);
        }
        if chain.settings.is_mono and channels == 2 {
            mono_fold(run);
        }
        // Last, so it catches what everything before it adds.
        if wanted.limiter.is_enabled or chain.limiter_gain < 1.0 {
            chain.limit(&wanted.limiter, run, channels);
        }
    }
};

/// The average and not the sum, so what is in the middle keeps its level and does not clip.
const mono_fold := fn(run: Slice(*mut f32)) {
    for frame in 0 .. run.count / 2 {
        let middle := (run[frame * 2] + run[frame * 2 + 1]) / 2;
        run[frame * 2] = middle;
        run[frame * 2 + 1] = middle;
    }
};

const Chain.equalize := fn(chain: *mut Chain, wanted: *Equalizer, ease: f32, run: Slice(*mut f32), channels: u32) {
    let gains := f32[BANDS].{ wanted.low_db, wanted.mid_db, wanted.high_db };
    let hertz := f32[BANDS].{ wanted.low_hz, wanted.mid_hz, wanted.high_hz };
    for band in 0 .. BANDS {
        let goal := math.clamp(gains[band], -TONE_DB_MAX ..= TONE_DB_MAX);
        let now := &mut chain.band_db[band];
        let section := &mut chain.bands[band];
        if goal == 0.0 and math.abs(*now) < 0.01 {
            if *now != 0.0 {
                *now = 0.0;
                section.silence();
            }
            continue;
        }
        *now += (goal - *now) * ease;
        if math.abs(*now - goal) < 0.01 {
            *now = goal;
        }
        if chain.band_tuned_db[band] != .some(*now) {
            let hz := math.clamp(hertz[band], 20.0 ..= lowpass_open_hz(chain.rate_hz));
            section.tune(BAND_SHAPES[band], hz, wanted.mid_q, *now, chain.rate_hz);
            chain.band_tuned_db[band] = .some(*now);
        }
        section.render(run, channels);
    }
};

const peak_of := fn(row: Slice(*f32)) -> f32 {
    let mut peak: f32 = 0.0;
    for value in row {
        peak = math.max(peak, math.abs(*value));
    }
    return peak;
};

const Chain.compress := fn(chain: *mut Chain, wanted: *Compressor, run: Slice(*mut f32), channels: u32) {
    let attack := time_coefficient(wanted.attack_ms, chain.rate_hz);
    let release := time_coefficient(wanted.release_ms, chain.rate_hz);
    let frames := run.count / channels;
    // The level is followed for each frame, the gain once a block and ramped across it.
    for frame in 0 .. frames {
        let peak := peak_of(run[frame * channels .. (frame + 1) * channels]);
        let coefficient := if peak > chain.envelope { attack } else { release };
        chain.envelope += (peak - chain.envelope) * coefficient;
    }
    chain.envelope = panner.settled(chain.envelope);
    let mut goal: f32 = 1.0;
    if wanted.is_enabled {
        let over_db := 20.0 * math.log10(chain.envelope + 1e-9) - wanted.threshold_db;
        let cut_db := math.max(over_db, 0.0) * (1.0 - 1.0 / wanted.ratio);
        goal = panner.decibels_gain(wanted.makeup_db - cut_db);
    }
    let start := chain.compressor_gain;
    let step := (goal - start) / convert.round_nearest(f32, frames);
    for frame in 0 .. frames {
        let gain := start + step * convert.round_nearest(f32, frame + 1);
        for channel in 0 .. channels {
            run[frame * channels + channel] *= gain;
        }
    }
    chain.compressor_gain = goal;
    if not wanted.is_enabled {
        chain.envelope = 0.0;
    }
};

const Chain.echo_render := fn(
    chain: *mut Chain,
    wanted: *Echo,
    line: *mut EchoLine,
    ease: f32,
    run: Slice(*mut f32),
    channels: u32,
) {
    let state := &mut chain.echo;
    let delay_goal := math.clamp(wanted.delay_ms * 0.001 * chain.rate_hz, 1.0 ..= convert.exact(f32, ECHO_FRAMES - 2));
    if not state.is_running {
        // From silence it starts on its setting over an empty line, so that no old repeat plays back.
        line.buffer = .{};
        *state = .{ delay = delay_goal, feedback = wanted.feedback, is_running = true };
    }
    let frames := run.count / channels;
    let share := ease / convert.round_nearest(f32, frames);
    let wet_goal := if wanted.is_enabled { wanted.wet } else { 0.0 };
    let wet_step := (wet_goal - state.wet) * share;
    // At a tape's pace, so a new time bends the pitch for a moment instead of clicking.
    let delay_step := (delay_goal - state.delay) * share;
    state.feedback += (wanted.feedback - state.feedback) * ease;
    let damping := panner.one_pole(wanted.lowpass_hz, chain.rate_hz);
    for frame in 0 .. frames {
        let row := run[frame * channels .. (frame + 1) * channels];
        state.wet += wet_step;
        state.delay += delay_step;
        let input := sides_of(row);
        for side in 0 .. SIDES {
            let delayed := delayed_read(line.buffer[side][..], line.cursor, state.delay);
            state.damped[side] += (delayed - state.damped[side]) * damping;
            let fed := if wanted.is_enabled { input[side] } else { 0.0 };
            line.buffer[side][line.cursor] = panner.settled(fed + state.damped[side] * state.feedback);
        }
        line.cursor = (line.cursor + 1) % ECHO_FRAMES;
        for channel in 0 .. channels {
            row[channel] += state.damped[channel % SIDES] * state.wet;
        }
    }
    if not wanted.is_enabled and state.wet < 1e-3 {
        *state = .{};
    }
};

/// What a row gives the left and the right line. One channel feeds both.
const sides_of := fn(row: Slice(*f32)) -> f32[SIDES] {
    let mut sides: f32[SIDES] = .{};
    for channel in 0 .. row.count {
        sides[channel % SIDES] += row[channel];
    }
    if row.count == 1 {
        sides[1] = sides[0];
    }
    return sides;
};

const Chain.reflect := fn(
    chain: *mut Chain,
    line: *mut ReflectionLine,
    ease: f32,
    run: Slice(*mut f32),
    channels: u32,
) {
    let wanted := &chain.settings.reflections;
    let mut is_heard := wanted.is_audible();
    for tap in chain.taps[..] {
        is_heard = is_heard or tap.gain > 0.0;
    }
    if not is_heard {
        chain.taps_running = false;
        return;
    }
    if not chain.taps_running {
        line.buffer = .{};
        chain.taps_running = true;
    }
    let frames := run.count / channels;
    let share := ease / convert.round_nearest(f32, frames);
    let mut gain_steps: f32[TAPS] = .{};
    let mut delay_steps: f32[TAPS] = .{};
    let mut pans: f32x2[TAPS] = .{};
    for index in 0 .. TAPS {
        let goal := &wanted.taps[index];
        let tap := &mut chain.taps[index];
        let delay := math.clamp(goal.delay_s * chain.rate_hz, 1.0 ..= convert.exact(f32, REFLECTION_FRAMES - 2));
        let coefficient := panner.one_pole(goal.lowpass_hz, chain.rate_hz);
        // A silent tap takes its setting at once: a glide is one surface that moves, and a tap that comes up from nothing
        // is another surface.
        if tap.gain <= 0.0 {
            *tap = .{ delay, pan = goal.pan, coefficient };
        }
        gain_steps[index] = (math.max(goal.gain, 0.0) - tap.gain) * share;
        delay_steps[index] = (delay - tap.delay) * share;
        tap.pan += (math.clamp(goal.pan, -1.0 ..= 1.0) - tap.pan) * ease;
        tap.coefficient += (coefficient - tap.coefficient) * ease;
        pans[index] = panner.equal_power(tap.pan);
    }
    for frame in 0 .. frames {
        let row := run[frame * channels .. (frame + 1) * channels];
        let mut sum: f32 = 0.0;
        for value in row {
            sum += *value;
        }
        line.buffer[line.cursor] = sum / convert.round_nearest(f32, channels);
        let mut echoed: f32x2 = .{ 0.0, 0.0 };
        for index in 0 .. TAPS {
            let tap := &mut chain.taps[index];
            tap.gain += gain_steps[index];
            tap.delay += delay_steps[index];
            if tap.gain <= 0.0 {
                continue;
            }
            tap.damped += (delayed_read(line.buffer[..], line.cursor, tap.delay) - tap.damped) * tap.coefficient;
            echoed += pans[index] * (tap.damped * tap.gain);
        }
        line.cursor = (line.cursor + 1) % REFLECTION_FRAMES;
        if channels == 1 {
            row[0] += (echoed.x + echoed.y) * 0.7071;
        } else {
            for channel in 0 .. channels {
                row[channel] += if channel % SIDES == 0 { echoed.x } else { echoed.y };
            }
        }
    }
    for index in 0 .. TAPS {
        let tap := &mut chain.taps[index];
        tap.damped = panner.settled(tap.damped);
        if tap.gain < 1e-5 and wanted.taps[index].gain <= 0.0 {
            tap.gain = 0.0;
        }
    }
};

const Chain.reverberate := fn(
    chain: *mut Chain,
    wanted: *Reverb,
    lines: *mut ReverbLines,
    ease: f32,
    run: Slice(*mut f32),
    channels: u32,
) {
    let state := &mut chain.reverb;
    let is_wanted := wanted.room_size > 0.0;
    if not state.is_running {
        // Emptied before it starts and not as it ends, which would cut its tail with a click.
        lines.reset(chain.rate_hz);
        *state = .{ room_size = wanted.room_size, damping = wanted.damping, width = wanted.width, is_running = true };
    }
    let frames := run.count / channels;
    let share := ease / convert.round_nearest(f32, frames);
    let wet_goal := if is_wanted { wanted.wet } else { 0.0 };
    let dry_goal := if is_wanted { wanted.dry } else { 1.0 };
    let wet_step := (wet_goal - state.wet) * share;
    let dry_step := (dry_goal - state.dry) * share;
    if is_wanted {
        state.room_size += (wanted.room_size - state.room_size) * ease;
        state.damping += (wanted.damping - state.damping) * ease;
        state.width += (wanted.width - state.width) * ease;
    }
    for frame in 0 .. frames {
        let row := run[frame * channels .. (frame + 1) * channels];
        state.wet += wet_step;
        state.dry += dry_step;
        let input := sides_of(row);
        let mut rung: f32[SIDES] = .{};
        for side in 0 .. SIDES {
            // Combs side by side make the tail, allpasses one after the other make it dense.
            for comb in lines.combs[side][..] {
                rung[side] += comb.comb(input[side], state.room_size, state.damping);
            }
            for allpass in lines.allpasses[side][..] {
                rung[side] = allpass.allpass(rung[side]);
            }
        }
        // Toward their average, which keeps the level as the width changes.
        let average := (rung[0] + rung[1]) / 2;
        for channel in 0 .. channels {
            let tail_value := math.lerp(average, rung[channel % SIDES], state.width);
            row[channel] = row[channel] * state.dry + tail_value * state.wet;
        }
    }
    if not is_wanted and state.wet < 1e-4 {
        *state = .{};
    }
};

const Chain.limit := fn(chain: *mut Chain, wanted: *Limiter, run: Slice(*mut f32), channels: u32) {
    // A hair under, so that rounding in the division cannot leave a sample on the wrong side.
    let ceiling := panner.decibels_gain(wanted.ceiling_db) * 0.9999;
    let release := time_coefficient(wanted.release_ms, chain.rate_hz);
    for frame in 0 .. run.count / channels {
        let row := run[frame * channels .. (frame + 1) * channels];
        let peak := peak_of(row);
        chain.limiter_gain += (1.0 - chain.limiter_gain) * release;
        if wanted.is_enabled and peak * chain.limiter_gain > ceiling {
            chain.limiter_gain = ceiling / peak;
        }
        for value in row {
            *value *= chain.limiter_gain;
        }
    }
    if chain.limiter_gain > 0.9999 {
        chain.limiter_gain = 1.0;
    }
};
