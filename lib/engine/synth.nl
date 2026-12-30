//! Sounds computed from numbers instead of read from files: a one shot of a gliding tone and filtered noise, a seamless
//! bed for a loop, and a seeded piece of music. The same patch and seed give the same samples on every machine, and
//! nothing here reaches the system, so a sound can be a constant of the program.
//!
//! ```nya
//! const JUMP := synth.constant(
//!     .sound(.{ length_s = 0.2, decay_s = 0.06, tone_hz = .{ from = 300, to = 620 }, tone_gain = 1.0 }),
//! );
//!
//! sounds.play(&JUMP);
//! ```
//!
//! A constant is computed once while compiling and stands in the program's read-only data. A sound or a bed of a few
//! seconds fits the step budget of R-080; music of many plucked notes may not, and is rendered when the program starts.
scope synth;

const arena := scope "std/arena";
const convert := scope "std/convert";
const error := scope "std/error";
const io := scope "std/io";
const math := scope "std/math";
const meta := scope "std/meta";
const random := scope "std/random";
const text := scope "std/text";

pub const SAMPLE_RATE_MAX_HZ: u32 = 192000;

pub const SOUND_LENGTH_MAX_S: f32 = 4.0;
pub const SOUND_NOTES_MAX: u32 = 8;
pub const BED_LENGTH_MAX_S: f32 = 12.0;

pub const BEATS_PER_BAR: u32 = 4;
pub const MUSIC_BARS_MAX: u32 = 16;
pub const MUSIC_LENGTH_MAX_S: f32 = 48.0;
pub const MUSIC_DEGREES_MAX: u32 = 15;
pub const STEPS_PER_BAR_MAX: u32 = 16;

/// A bar's steps come in eighths, so that every beat has an off beat for the shaker.
pub const STEPS_PER_BAR_MULTIPLE: u32 = 8;

/// Chords in a progression, each held `bars_per_chord` bars.
pub const CHORDS: u32 = 4;

/// How many of its decays a voice rings before it is cut: e^-7 is about -61 dB.
pub const TAIL_DECAYS: f32 = 7.0;

pub const PLUCK_HARMONICS_MAX: u32 = 16;

const SEMITONES_PER_OCTAVE: f32 = 12.0;
const SECONDS_PER_MINUTE: f32 = 60.0;

/// A glide that has fallen this far is at its end: no pitch or cutoff of a sound can tell it from there.
const GLIDE_SETTLED: f32 = 1.0e-10;

/// A bend whose remaining distance is under this share of a pluck's pitch adds nothing to it in `f32`.
const BEND_SETTLED: f32 = 1.0e-8;

/// Frames a pluck turns its sine and cosine by a rotation before it takes them from the angle again, so that what the
/// rotation drifts by stays far under what anyone hears.
const PLUCK_RESEED_FRAMES: u64 = 256;

/// A pluck's harmonic that is quieter than this share of the pluck's whole is no longer worked out.
const HARMONIC_FLOOR: f32 = 1.0e-5;

/// The drone's partial, a fifth above it.
const DRONE_FIFTH_RATIO: f32 = 1.5;

/// How far a strike at its lightest and hardest moves a sound's ring time and its brightness either side of the patch's
/// own.
const STRIKE_RING: f32 = 0.3;
const STRIKE_BRIGHT: f32 = 0.5;

/// The share of the sample rate a strike's noise may open to, under the half the check allows.
const STRIKE_BAND: f32 = 0.45;

/// The least tone a drag is given, in hertz, since a bed wants one above zero even at no gain.
const DRAG_TONE_MIN_HZ: f32 = 20.0;

/// Samples and what they are played at, interleaved where there are several channels. The values belong to the arena they
/// were rendered into, or to the program for a constant.
pub const Pcm := struct {
    values: Slice(*f32) = .{};
    rate_hz: u32 = 48000;
    channels: u32 = 1;
    /// Its end runs into its start without a seam.
    is_loop: b8 = false;
} requires rate_hz > 0 and channels > 0;

pub const Pcm.frames := fn(pcm: *Pcm) -> u64 {
    return pcm.values.count / pcm.channels;
};

pub const Pcm.seconds := fn(pcm: *Pcm) -> f64 {
    return convert.round_nearest(f64, pcm.frames()) / pcm.rate_hz;
};

/// What a sound's samples come to, for a list, a test or a waveform's caption.
pub const Measure := struct {
    seconds: f64;
    peak: f32;
    rms: f32;
    /// The mean, which a finished sound has near zero.
    offset: f32;
    /// Half the crossings of zero in a second: a rough pitch, higher for a brighter sound.
    brightness_hz: f32;
    /// When nine tenths of the energy has passed.
    ring_s: f32;
};

/// Over the first channel.
pub const Pcm.measure := fn(pcm: *Pcm) -> Measure {
    let frames := pcm.frames();
    let mut measured: Measure = .{
        seconds = pcm.seconds(),
        peak = 0.0,
        rms = 0.0,
        offset = 0.0,
        brightness_hz = 0.0,
        ring_s = 0.0,
    };
    if frames == 0 {
        return measured;
    }
    let mut energy: f64 = 0.0;
    let mut sum: f64 = 0.0;
    let mut crossings: u64 = 0;
    let mut before := pcm.values[0];
    for frame in 0 .. frames {
        let value := pcm.values[frame * pcm.channels];
        measured.peak = math.max(measured.peak, math.abs(value));
        energy += f64.(value) * value;
        sum += value;
        crossings += if (before < 0.0) != (value < 0.0) { 1 } else { 0 };
        before = value;
    }
    let count := convert.round_nearest(f64, frames);
    measured.rms = convert.round_nearest(f32, math.sqrt(energy / count));
    measured.offset = convert.round_nearest(f32, sum / count);
    measured.brightness_hz = convert.round_nearest(f32, convert.round_nearest(f64, crossings) * 0.5 / measured.seconds);
    let mut passed: f64 = 0.0;
    for frame in 0 .. frames {
        let value := pcm.values[frame * pcm.channels];
        passed += f64.(value) * value;
        if passed >= energy * 0.9 {
            measured.ring_s = convert.round_nearest(f32, convert.round_nearest(f64, frame) / pcm.rate_hz);
            break;
        }
    }
    return measured;
};

/// A number of a patch outside of what it may be. `path` is where the caller found the patch, `sounds.jump`.
pub const Refused := struct {
    path: String;
    field: String;
    value: f64;
    rule: String;
};

pub const Refused.format := fn(
    refused: *Refused,
    out: *mut io.Writer,
    options: text.Options,
) -> Result(void, error.Error) {
    _ = options;
    out.write(f"'{refused.path}.{refused.field}' is {refused.value} and must be {refused.rule}")!;
};

pub const Error := union {
    refused: Refused;
    out_of_memory;
};

/// What every patch is rendered at, and the filters a sound or a loop goes through as it is finished.
pub const Master := struct {
    sample_rate_hz: u32 = 48000;
    /// The end of a sound fades to silence over this, so it never ends on a click.
    fade_out_s: f32 = 0.012;
    dc_block_hz: f32 = 18.0;
    sound_lowpass_hz: f32 = 9000.0;
    music_lowpass_hz: f32 = 6000.0;
};

/// A value that starts at `from` and settles at `to`.
pub const Sweep := struct {
    from: f32;
    to: f32;
};

pub const Sweep.highest := fn(sweep: Sweep) -> f32 {
    return math.max(sweep.from, sweep.to);
};

pub const Sweep.lowest := fn(sweep: Sweep) -> f32 {
    return math.min(sweep.from, sweep.to);
};

/// The value after `share` of the way is left, 1 at the start.
const Sweep.at := fn(sweep: Sweep, share: f32) -> f32 {
    return sweep.to + (sweep.from - sweep.to) * share;
};

/// A one shot: `notes` notes `note_spacing_s` apart, each `note_step_semitones` above the last, of a tone gliding along
/// `tone_hz` over `glide_s` with a partial and a vibrato, and noise low passed along `noise_lowpass_hz` over the same
/// glide and high passed at `noise_highpass_hz`, under one attack and decay, set to `peak`.
pub const Sound := struct {
    length_s: f32 = 0.25;
    attack_s: f32 = 0.002;
    decay_s: f32 = 0.06;
    peak: f32 = 0.7;
    tone_hz: Sweep = .{ from = 440.0, to = 440.0 };
    glide_s: f32 = 0.03;
    tone_gain: f32 = 0.0;
    partial_ratio: f32 = 2.0;
    partial_gain: f32 = 0.0;
    vibrato_hz: f32 = 0.0;
    vibrato_semitones: f32 = 0.0;
    noise_gain: f32 = 0.0;
    noise_lowpass_hz: Sweep = .{ from = 4000.0, to = 4000.0 };
    noise_highpass_hz: f32 = 0.0;
    notes: u32 = 1;
    note_step_semitones: f32 = 0.0;
    note_spacing_s: f32 = 0.0;
};

/// A loop of band passed noise under a slow swell and a low tone, its head crossfaded over its overrun for `crossfade_s`
/// so it has no seam. The swell and the tone are rounded to whole cycles of the loop.
pub const Bed := struct {
    length_s: f32 = 4.0;
    peak: f32 = 0.8;
    crossfade_s: f32 = 0.8;
    noise_lowpass_hz: f32 = 2000.0;
    noise_highpass_hz: f32 = 100.0;
    swell_hz: f32 = 0.25;
    /// How deep the swell dips, from 0 to 1.
    swell_share: f32 = 0.2;
    tone_hz: f32 = 60.0;
    tone_gain: f32 = 0.0;
};

pub const Scale := enum u8 {
    major;
    minor;
    pentatonic;
    hijaz;
    dorian;
};

/// Its semitones in the first octave.
pub const Scale.semitones := fn(scale: Scale) -> Slice(*f32) {
    return switch scale {
        case .major: { MAJOR[..] };
        case .minor: { MINOR[..] };
        case .pentatonic: { PENTATONIC[..] };
        case .hijaz: { HIJAZ[..] };
        case .dorian: { DORIAN[..] };
    };
};

const MAJOR: f32[_] = .{ 0, 2, 4, 5, 7, 9, 11 };
const MINOR: f32[_] = .{ 0, 2, 3, 5, 7, 8, 10 };
const PENTATONIC: f32[_] = .{ 0, 2, 4, 7, 9 };
const HIJAZ: f32[_] = .{ 0, 1, 4, 5, 7, 8, 10 };
const DORIAN: f32[_] = .{ 0, 2, 3, 5, 7, 9, 10 };

/// Semitones above the root of `degree`, which counts on into the octaves above.
pub const Scale.degree := fn(scale: Scale, degree: u32) -> f32 {
    let semitones := scale.semitones();
    let octave := convert.round_nearest(f32, degree / semitones.count);
    return octave * SEMITONES_PER_OCTAVE + semitones[degree % semitones.count];
};

/// Whether `semitones` is exactly one of the scale's in its first octave.
pub const Scale.contains := fn(scale: Scale, semitones: f32) -> b8 {
    for known in scale.semitones() {
        if *known == semitones {
            return true;
        }
    }
    return false;
};

/// A sine at `hz` that starts at `from_hz` and glides there over `glide_s`, none at 0, with a partial at `partial_ratio`
/// times its pitch that rings at `partial_gain` for `partial_decay_s`, none at 0.
pub const Tone := struct {
    hz: f32;
    from_hz: f32;
    glide_s: f32 = 0.0;
    gain: f32;
    attack_s: f32 = 0.0;
    decay_s: f32;
    partial_ratio: f32 = 0.0;
    partial_gain: f32 = 0.0;
    partial_decay_s: f32 = 0.0;
};

/// Noise that falls off from the first sample.
pub const NoiseHit := struct {
    gain: f32;
    decay_s: f32;
    highpass_hz: f32;
};

/// A plucked string: `harmonics` partials falling off by `tilt`, an amplitude of order^-tilt, each dying `damping` times
/// faster per order than the fundamental's `decay_s`, bent from its start pitch over `bend_s`, and a click of noise on
/// the pick at `pick_gain` of the pluck's gain.
pub const Pluck := struct {
    attack_s: f32 = 0.002;
    decay_s: f32 = 0.5;
    harmonics: u32 = 8;
    tilt: f32 = 1.2;
    damping: f32 = 0.4;
    bend_s: f32 = 0.04;
    pick_gain: f32 = 0.2;
    pick_decay_s: f32 = 0.006;
    pick_highpass_hz: f32 = 2500.0;
};

/// A tone on the chord's root at `ratio` of the music's root, with its fifth at `fifth_gain`, struck as each chord
/// starts.
pub const Drone := struct {
    gain: f32 = 0.15;
    ratio: f32 = 0.5;
    attack_s: f32 = 0.4;
    decay_s: f32 = 3.0;
    fifth_gain: f32 = 0.4;
};

/// A drum's stroke: the deep centre, the rim, the soft rim and a rest.
pub const Stroke := enum u8 {
    doum = 'D';
    tek = 'T';
    ka = 'k';
    rest = '.';
};

/// The stroke a pattern's byte names.
pub const Stroke.parse := fn(byte: u8) -> ?Stroke {
    return switch byte {
        case 'D': { .some(.doum) };
        case 'T': { .some(.tek) };
        case 'k': { .some(.ka) };
        case '.': { .some(.rest) };
        case _: { .none };
    };
};

/// A frame drum: `pattern` holds one stroke for each step of a bar, `"D..kT..k"`. A doum is a gliding tone, a tek a noise
/// hit, a ka a tek at `ka_share`. The shaker is a noise hit halfway through each beat, off at a gain of 0.
pub const Drums := struct {
    pattern: String = "D..kT..k";
    doum_gain: f32 = 0.3;
    doum_hz: Sweep = .{ from = 120.0, to = 62.0 };
    doum_glide_s: f32 = 0.025;
    doum_decay_s: f32 = 0.18;
    tek_gain: f32 = 0.2;
    tek_decay_s: f32 = 0.035;
    tek_highpass_hz: f32 = 2800.0;
    ka_share: f32 = 0.5;
    shaker_gain: f32 = 0.05;
    shaker_decay_s: f32 = 0.02;
    shaker_highpass_hz: f32 = 6000.0;
};

/// `bars` bars of four beats at `bpm`. A call and an answer of plucked notes walk up to `leap_degrees` at a time over
/// `melody_degrees` degrees of `scale` above `root_hz`, at `beat_chance` on a beat and `note_chance` off it; each
/// `phrase_bars`th bar plays the answer, which closes on the root. The drone's roots are `progression_semitones`, each on
/// the scale.
pub const Music := struct {
    seed: u64 = 0;
    bpm: f32 = 96.0;
    bars: u32 = 8;
    steps_per_bar: u32 = 8;
    bars_per_chord: u32 = 2;
    phrase_bars: u32 = 4;
    root_hz: f32 = 220.0;
    scale: Scale = .minor;
    progression_semitones: f32[CHORDS] = .{ 0.0, 0.0, 0.0, 0.0 };
    note_chance: f32 = 0.35;
    beat_chance: f32 = 0.75;
    melody_degrees: u32 = 9;
    leap_degrees: u32 = 3;
    swing_share: f32 = 0.0;
    humanize_share: f32 = 0.2;
    peak: f32 = 0.7;
    melody_gain: f32 = 0.35;
    pluck: Pluck = .{};
    bend_chance: f32 = 0.1;
    bend_semitones: f32 = 1.0;
    drone: Drone = .{};
    drums: Drums = .{};
};

pub const Patch := union {
    sound: Sound;
    bed: Bed;
    music: Music;
};

// RENDERING A PATCH

pub const ConstantOptions := struct {
    master: Master = .{};
    /// What the noise is drawn from. Music draws from its own seed.
    seed: u64 = 0;
};

/// A patch as samples in the program, computed while compiling. A number the patch may not have ends the build here.
pub const constant := fn($patch: Patch, $options: ConstantOptions = .{}) -> Pcm {
    let mut generator := random.create(.{ seed = options.seed, name = "synth" });
    return switch patch.render(&options.master, "patch", &mut generator, meta.arena()) {
        case .value(pcm): { pcm };
        case .error(.refused(refused)): { meta.trap(.predicate, f"{refused}") };
        case .error(.out_of_memory): { meta.trap(.out_of_memory, "no memory is left for the samples of a constant") };
    };
};

/// Checks the patch and renders it into `memory`. The noise is drawn from `generator`, which goes on to the next patch,
/// so a table of patches rendered in one order gives the same samples each time.
@trace("synth.render")
pub const Patch.render := fn(
    patch: *Patch,
    master: *Master,
    path: String,
    generator: *mut random.Generator,
    memory: *mut arena.Arena,
) -> Result(Pcm, Error) {
    patch.check(master, path)!;
    let frames := patch.frames(master);
    let samples := patch.samples_push(memory, frames)!;
    switch *patch {
        case .sound(sound): { sound_render(master, &sound, generator, samples); };
        case .bed(bed): {
            let scratch := arena.scratch(memory);
            let mark := scratch.scope_begin();
            defer scratch.scope_end(mark);
            let overrun := frames_in(master.sample_rate_hz, bed.crossfade_s);
            bed_render(master, &bed, generator, scratch.push_uninitialized(f32, frames + overrun)!, samples);
        };
        case .music(music): {
            let mut own := random.create(.{ seed = music.seed, name = "music" });
            music_render(master, &music, &mut own, samples);
        };
    }
    return .value(.{ values = samples, rate_hz = master.sample_rate_hz, is_loop = not (patch is .sound(_)) });
};

/// Room for the samples of `patch`. A bed is written whole, so its room is left as it is; a sound and music are added
/// into, so theirs starts at zero.
const Patch.samples_push := fn(
    patch: *Patch,
    memory: *mut arena.Arena,
    frames: u64,
) -> Result(Slice(*mut f32), arena.OutOfMemory) {
    if patch is .bed(_) {
        return memory.push_uninitialized(f32, frames);
    }
    return memory.push_slice(f32, frames);
};

/// Exactly how many samples `render` gives.
pub const Patch.frames := fn(patch: *Patch, master: *Master) -> u64 {
    let seconds := switch *patch {
        case .sound(sound): { sound.length_s };
        case .bed(bed): { bed.length_s };
        case .music(music): { music.length_s() };
    };
    return frames_in(master.sample_rate_hz, seconds);
};

pub const Music.length_s := fn(music: *Music) -> f32 {
    return convert.round_nearest(f32, music.bars * BEATS_PER_BAR) * SECONDS_PER_MINUTE / music.bpm;
};

// CHECKING A PATCH

const Checker := struct {
    path: String;
    nyquist_hz: f32;
};

const Checker.create := fn(master: *Master, path: String) -> Checker {
    return .{ path, nyquist_hz = 0.5 * convert.round_nearest(f32, master.sample_rate_hz) };
};

/// A NaN fails every rule, since each says what must hold.
const Checker.expect := fn(
    checker: *Checker,
    field: String,
    value: f32,
    holds: b8,
    rule: String,
) -> Result(void, Error) {
    if not holds {
        return .error(.refused(.{ path = checker.path, field, value, rule }));
    }
};

const Checker.positive := fn(checker: *Checker, field: String, value: f32) -> Result(void, Error) {
    checker.expect(field, value, value > 0.0 and math.is_finite(value), "above 0 and finite")!;
};

const Checker.not_negative := fn(checker: *Checker, field: String, value: f32) -> Result(void, Error) {
    checker.expect(field, value, value >= 0.0 and math.is_finite(value), "0 or more and finite")!;
};

/// 60 dB over a tone of 1, more than any part needs over another. A few such parts stay far inside an `f32`.
const GAIN_MAX: f32 = 1000.0;
/// Between two tones, far over what the sample rate leaves of either.
const RATIO_MAX: f32 = 1000.0;
/// Ten octaves, from the lowest tone one can hear to the highest.
const SEMITONES_MAX: f32 = 120.0;

const Checker.gain := fn(checker: *Checker, field: String, value: f32) -> Result(void, Error) {
    checker.expect(field, value, value >= -GAIN_MAX and value <= GAIN_MAX, "from -1000 to 1000")!;
};

const Checker.semitones := fn(checker: *Checker, field: String, value: f32) -> Result(void, Error) {
    checker.expect(field, value, value >= -SEMITONES_MAX and value <= SEMITONES_MAX, "from -120 to 120")!;
};

const Checker.share := fn(checker: *Checker, field: String, value: f32) -> Result(void, Error) {
    checker.expect(field, value, value >= 0.0 and value <= 1.0, "from 0 to 1")!;
};

const Checker.peak := fn(checker: *Checker, value: f32) -> Result(void, Error) {
    checker.expect("peak", value, value > 0.0 and value <= 1.0, "above 0 and at most 1")!;
};

const Checker.frequency := fn(checker: *Checker, field: String, hz: f32) -> Result(void, Error) {
    checker.expect(field, hz, hz >= 0.0 and hz < checker.nyquist_hz, "0 Hz or more and below half the sample rate")!;
};

const Checker.count := fn(
    checker: *Checker,
    field: String,
    value: u32,
    holds: b8,
    rule: String,
) -> Result(void, Error) {
    if not holds {
        return .error(.refused(.{ path = checker.path, field, value, rule }));
    }
};

pub const Master.check := fn(master: *Master) -> Result(void, Error) {
    let checker := Checker.create(master, "master");
    let rate := master.sample_rate_hz;
    checker.count("sample_rate_hz", rate, rate > 0 and rate <= SAMPLE_RATE_MAX_HZ, "above 0 and at most 192000")!;
    checker.not_negative("fade_out_s", master.fade_out_s)!;
    checker.positive("dc_block_hz", master.dc_block_hz)!;
    checker.frequency("dc_block_hz", master.dc_block_hz)!;
    checker.positive("sound_lowpass_hz", master.sound_lowpass_hz)!;
    checker.frequency("sound_lowpass_hz", master.sound_lowpass_hz)!;
    checker.positive("music_lowpass_hz", master.music_lowpass_hz)!;
    checker.frequency("music_lowpass_hz", master.music_lowpass_hz)!;
};

pub const Patch.check := fn(patch: *Patch, master: *Master, path: String) -> Result(void, Error) {
    master.check()!;
    switch *patch {
        case .sound(sound): { sound.check(master, path)!; };
        case .bed(bed): { bed.check(master, path)!; };
        case .music(music): { music.check(master, path)!; };
    }
};

pub const Sound.check := fn(sound: *Sound, master: *Master, path: String) -> Result(void, Error) {
    let checker := Checker.create(master, path);
    let length := sound.length_s;
    checker.expect("length_s", length, length > 0.0 and length <= SOUND_LENGTH_MAX_S, "above 0 and at most 4 seconds")!;
    checker.positive("decay_s", sound.decay_s)!;
    checker.positive("glide_s", sound.glide_s)!;
    checker.peak(sound.peak)!;
    let rise := sound.attack_s;
    checker.expect("attack_s", rise, rise >= 0.0 and rise < length, "0 or more and inside the length")!;
    checker.count("notes", sound.notes, sound.notes >= 1 and sound.notes <= SOUND_NOTES_MAX, "from 1 to 8")!;
    let later := convert.round_nearest(f32, sound.notes - 1);
    let spacing := sound.note_spacing_s;
    let starts_inside := spacing >= 0.0 and later * spacing < length;
    checker.expect("note_spacing_s", spacing, starts_inside, "0 or more, with every note starting inside the length")!;

    checker.gain("tone_gain", sound.tone_gain)!;
    let ratio := sound.partial_ratio;
    checker.expect("partial_ratio", ratio, ratio >= -RATIO_MAX and ratio <= RATIO_MAX, "from -1000 to 1000")!;
    checker.gain("partial_gain", sound.partial_gain)!;
    let shaking_hz := sound.vibrato_hz;
    checker.expect("vibrato_hz", shaking_hz, math.abs(shaking_hz) < checker.nyquist_hz, "below half the sample rate")!;
    checker.semitones("vibrato_semitones", sound.vibrato_semitones)!;
    checker.gain("noise_gain", sound.noise_gain)!;
    checker.semitones("note_step_semitones", sound.note_step_semitones)!;

    let highest_ratio := semitones_ratio(math.max(0.0, later * sound.note_step_semitones) + sound.vibrato_semitones);
    let highest_hz := sound.tone_hz.highest() * highest_ratio * math.max(sound.partial_ratio, 1.0);
    checker.not_negative("tone_hz", sound.tone_hz.lowest())!;
    checker.frequency("tone_hz", highest_hz)!;
    checker.positive("noise_lowpass_hz", sound.noise_lowpass_hz.lowest())!;
    checker.frequency("noise_lowpass_hz", sound.noise_lowpass_hz.highest())!;
    checker.frequency("noise_highpass_hz", sound.noise_highpass_hz)!;
};

pub const Bed.check := fn(bed: *Bed, master: *Master, path: String) -> Result(void, Error) {
    let checker := Checker.create(master, path);
    let length := bed.length_s;
    checker.expect("length_s", length, length > 0.0 and length <= BED_LENGTH_MAX_S, "above 0 and at most 12 seconds")!;
    let crossfade := bed.crossfade_s;
    // In whole frames, since both are rounded up and could end on the same one.
    let rate_hz := master.sample_rate_hz;
    let is_inside := crossfade > 0.0 and crossfade < length
        and frames_in(rate_hz, crossfade) < frames_in(rate_hz, length);
    checker.expect("crossfade_s", crossfade, is_inside, "above 0 and at least a frame shorter than the length")!;
    checker.gain("tone_gain", bed.tone_gain)!;
    checker.peak(bed.peak)!;
    checker.positive("swell_hz", bed.swell_hz)!;
    checker.share("swell_share", bed.swell_share)!;
    checker.positive("noise_lowpass_hz", bed.noise_lowpass_hz)!;
    checker.frequency("noise_lowpass_hz", bed.noise_lowpass_hz)!;
    checker.frequency("noise_highpass_hz", bed.noise_highpass_hz)!;
    checker.positive("tone_hz", bed.tone_hz)!;
    checker.frequency("tone_hz", bed.tone_hz)!;
};

pub const Music.check := fn(music: *Music, master: *Master, path: String) -> Result(void, Error) {
    let checker := Checker.create(master, path);
    let steps := music.steps_per_bar;
    checker.positive("bpm", music.bpm)!;
    checker.count("bars", music.bars, music.bars >= 1 and music.bars <= MUSIC_BARS_MAX, "from 1 to 16")!;
    let is_metered := steps > 0 and steps % STEPS_PER_BAR_MULTIPLE == 0 and steps <= STEPS_PER_BAR_MAX;
    checker.count("steps_per_bar", steps, is_metered, "8 or 16")!;
    checker.count("bars_per_chord", music.bars_per_chord, music.bars_per_chord >= 1, "1 or more")!;
    checker.count("phrase_bars", music.phrase_bars, music.phrase_bars >= 1, "1 or more")!;
    let length := music.length_s();
    checker.expect(
        "bpm",
        music.bpm,
        length <= MUSIC_LENGTH_MAX_S,
        "fast enough for the bars to last at most 48 seconds",
    )!;

    let pluck := &music.pluck;
    let drone := &music.drone;
    let drums := &music.drums;
    checker.positive("root_hz", music.root_hz)!;
    checker.positive("pluck.decay_s", pluck.decay_s)!;
    checker.positive("pluck.pick_decay_s", pluck.pick_decay_s)!;
    checker.positive("pluck.bend_s", pluck.bend_s)!;
    checker.positive("drone.decay_s", drone.decay_s)!;
    checker.expect(
        "drone.ratio",
        drone.ratio,
        drone.ratio > 0.0 and drone.ratio <= RATIO_MAX,
        "above 0 and at most 1000",
    )!;
    checker.positive("drums.doum_glide_s", drums.doum_glide_s)!;
    checker.positive("drums.doum_decay_s", drums.doum_decay_s)!;
    checker.positive("drums.doum_hz.to", drums.doum_hz.to)!;
    checker.positive("drums.tek_decay_s", drums.tek_decay_s)!;
    checker.positive("drums.shaker_decay_s", drums.shaker_decay_s)!;
    checker.not_negative("pluck.attack_s", pluck.attack_s)!;
    checker.not_negative("pluck.tilt", pluck.tilt)!;
    checker.not_negative("pluck.damping", pluck.damping)!;
    checker.not_negative("drone.attack_s", drone.attack_s)!;
    checker.not_negative("bend_semitones", music.bend_semitones)!;
    checker.semitones("bend_semitones", music.bend_semitones)!;
    checker.peak(music.peak)!;
    checker.share("note_chance", music.note_chance)!;
    checker.share("beat_chance", music.beat_chance)!;
    checker.share("bend_chance", music.bend_chance)!;
    checker.share("swing_share", music.swing_share)!;
    checker.share("humanize_share", music.humanize_share)!;
    checker.share("melody_gain", music.melody_gain)!;
    checker.share("pluck.pick_gain", pluck.pick_gain)!;
    checker.share("drone.gain", drone.gain)!;
    checker.share("drone.fifth_gain", drone.fifth_gain)!;
    checker.share("drums.doum_gain", drums.doum_gain)!;
    checker.share("drums.tek_gain", drums.tek_gain)!;
    checker.share("drums.ka_share", drums.ka_share)!;
    checker.share("drums.shaker_gain", drums.shaker_gain)!;

    let degrees := music.melody_degrees;
    checker.count("melody_degrees", degrees, degrees <= MUSIC_DEGREES_MAX, "at most 15")!;
    checker.count("leap_degrees", music.leap_degrees, music.leap_degrees <= degrees, "at most 'melody_degrees'")!;
    let harmonics := pluck.harmonics;
    checker.count("pluck.harmonics", harmonics, harmonics >= 1 and harmonics <= PLUCK_HARMONICS_MAX, "from 1 to 16")!;
    for root in music.progression_semitones[..] {
        checker.expect("progression_semitones", *root, music.scale.contains(*root), "drone roots on the scale")!;
    }
    let strokes := convert.saturate(u32, drums.pattern.count);
    checker.count("drums.pattern", strokes, strokes == steps, "one stroke long for each step of a bar")!;
    for byte in drums.pattern.bytes() {
        checker.count("drums.pattern", *byte, Stroke.parse(*byte) is .some(_), "made of 'D', 'T', 'k' and '.'")!;
    }

    let top_hz := music.root_hz * semitones_ratio(music.scale.degree(degrees)) * convert.round_nearest(f32, harmonics);
    checker.frequency("root_hz", top_hz)!;
    checker.frequency("pluck.pick_highpass_hz", pluck.pick_highpass_hz)!;
    checker.frequency("drums.tek_highpass_hz", drums.tek_highpass_hz)!;
    checker.frequency("drums.shaker_highpass_hz", drums.shaker_highpass_hz)!;
    checker.frequency("drums.doum_hz", drums.doum_hz.from)!;
    checker.frequency("drums.doum_hz.to", drums.doum_hz.to)!;
};

// ONE PATCH FROM ANOTHER

/// `sound` as it rings struck at `hardness`, 0 a touch to 1 as hard as it is hit: a harder blow reaches higher into the
/// noise, feeds the partial more and rings longer, as a struck thing's upper modes do. Half is `sound` itself. The result
/// passes the check when `sound` does.
pub const Sound.struck := fn(sound: Sound, master: *Master, hardness: f32) -> Sound {
    let share := math.clamp(hardness, 0.0 ..= 1.0);
    // Each a share either side of one, so half way is the patch as written.
    let ring := math.lerp(1.0 - STRIKE_RING, 1.0 + STRIKE_RING, share);
    let bright := math.lerp(1.0 - STRIKE_BRIGHT, 1.0 + STRIKE_BRIGHT, share);
    // Kept under the rate's band edge, where the check would refuse it.
    let ceiling_hz := math.max(
        STRIKE_BAND * convert.round_nearest(f32, master.sample_rate_hz),
        sound.noise_lowpass_hz.from,
    );

    let mut struck := sound;
    struck.decay_s *= ring;
    // Only ever longer, since a shorter one could end before its attack or its last note.
    struck.length_s = math.min(sound.length_s * math.max(ring, 1.0), SOUND_LENGTH_MAX_S);
    struck.partial_gain *= bright;
    struck.noise_lowpass_hz.from = math.min(sound.noise_lowpass_hz.from * bright, ceiling_hz);
    return struck;
};

pub const Drag := enum u8 {
    /// Dragged across: the sound's own band, steady.
    scrape;
    /// Rolled over: the band's low end under a rumble, with a little of the tone.
    roll;
};

/// A seamless loop of `sound`'s noise for as long as something is dragged or rolled over what makes it.
pub const Sound.dragged := fn(sound: *Sound, drag: Drag) -> Bed {
    let tone_hz := math.max(sound.tone_hz.lowest(), DRAG_TONE_MIN_HZ);
    // Long enough not to be heard turning over.
    let mut bed: Bed = .{ length_s = 2.0, crossfade_s = 0.4, peak = sound.peak, tone_hz };
    switch drag {
        // The grit of it: the whole band the patch's noise sweeps, barely swelling.
        case .scrape: {
            bed.noise_lowpass_hz = sound.noise_lowpass_hz.highest();
            bed.noise_highpass_hz = sound.noise_highpass_hz;
            bed.swell_hz = 0.5;
            bed.swell_share = 0.15;
        };
        // The weight of it: the low end of the band, turning over, with some of the body's own note.
        case .roll: {
            bed.noise_lowpass_hz = sound.noise_lowpass_hz.lowest() * 0.5;
            bed.noise_highpass_hz = sound.noise_highpass_hz * 0.5;
            bed.swell_hz = 3.0;
            bed.swell_share = 0.5;
            bed.tone_gain = sound.tone_gain * 0.3;
        };
    }
    return bed;
};

// THE PATCHES

const sound_render := fn(master: *Master, sound: *Sound, generator: *mut random.Generator, samples: Slice(*mut f32)) {
    let rate_hz := master.sample_rate_hz;
    let rate := convert.round_nearest(f32, rate_hz);
    let high_pole := pole(rate_hz, sound.noise_highpass_hz);
    // What falls by the same share every frame falls by one multiply, where `exp` of the time would cost a call.
    let decay_keep := math.exp(-1.0 / (sound.decay_s * rate));
    let glide_keep := math.exp(-1.0 / (sound.glide_s * rate));
    let is_tone := sound.tone_gain != 0.0;
    let is_vibrato := sound.vibrato_semitones != 0.0;
    let is_partial := sound.partial_gain != 0.0;
    let is_swept := sound.noise_lowpass_hz.from != sound.noise_lowpass_hz.to;
    let flat_pole := pole(rate_hz, sound.noise_lowpass_hz.to);
    // A note is cut where it has fallen by `TAIL_DECAYS` of its decay, as a voice of the music is.
    let tail_frames := frames_in(rate_hz, sound.attack_s + TAIL_DECAYS * sound.decay_s);
    for note in 0 .. sound.notes {
        let place := convert.round_nearest(f32, note);
        let onset := frames_in(rate_hz, place * sound.note_spacing_s);
        let ratio := semitones_ratio(place * sound.note_step_semitones);
        let mut phase: f32 = 0.0;
        let mut partial: f32 = 0.0;
        let mut low: f32 = 0.0;
        let mut lower: f32 = 0.0;
        let mut high: f32 = 0.0;
        let mut glide: f32 = 1.0;
        let mut fall: f32 = 1.0;
        let mut is_falling := false;
        // Rounding a last note's onset up may carry it onto the end, where it has nothing left to sound.
        let first := math.min(onset, samples.count);
        let last := first + math.min(tail_frames, samples.count - first);
        for index in first .. last {
            let seconds := convert.round_nearest(f32, index - onset) / rate;
            let rise := attack(seconds, sound.attack_s);
            if seconds > sound.attack_s {
                fall = if is_falling {
                    fall * decay_keep
                } else {
                    math.exp(-(seconds - sound.attack_s) / sound.decay_s)
                };
                is_falling = true;
            }
            let envelope := rise * fall;
            let mut tone: f32 = 0.0;
            if is_tone {
                let mut hz := sound.tone_hz.at(glide) * ratio;
                if is_vibrato {
                    hz *= semitones_ratio(sound.vibrato_semitones * wave(sound.vibrato_hz * seconds));
                }
                phase = cycle_wrap(phase + hz / rate);
                tone = wave(phase);
                if is_partial {
                    partial = cycle_wrap(partial + hz * sound.partial_ratio / rate);
                    tone += sound.partial_gain * wave(partial);
                }
            }
            let low_pole := if is_swept { pole(rate_hz, sound.noise_lowpass_hz.at(glide)) } else { flat_pole };
            low += low_pole * (signed(generator) - low);
            lower += low_pole * (low - lower);
            high += high_pole * (lower - high);
            samples[index] += envelope * (sound.tone_gain * tone + sound.noise_gain * (lower - high));
            glide = if glide > GLIDE_SETTLED { glide * glide_keep } else { 0.0 };
        }
    }
    _ = lowpass(samples, pole(rate_hz, master.sound_lowpass_hz), 0.0);
    dc_block(samples, rate_hz, master.dc_block_hz);
    fade_out(samples, frames_in(rate_hz, master.fade_out_s));
    peak_set(samples, sound.peak);
};

/// `raw` is as long as the loop and its crossfade together.
const bed_render := fn(
    master: *Master,
    bed: *Bed,
    generator: *mut random.Generator,
    raw: Slice(*mut f32),
    samples: Slice(*mut f32),
) {
    let rate_hz := master.sample_rate_hz;
    let rate := convert.round_nearest(f32, rate_hz);
    let swell_hz := whole_cycles(bed.swell_hz, bed.length_s);
    let tone_hz := whole_cycles(bed.tone_hz, bed.length_s);
    let low_pole := pole(rate_hz, bed.noise_lowpass_hz);
    let high_pole := pole(rate_hz, bed.noise_highpass_hz);
    let mut low: f32 = 0.0;
    let mut lower: f32 = 0.0;
    let mut high: f32 = 0.0;
    // The place in the loop, which the overrun runs round to its start.
    let mut loop_frame: u64 = 0;
    for index in 0 .. raw.count {
        let seconds := convert.round_nearest(f32, loop_frame) / rate;
        low += low_pole * (signed(generator) - low);
        lower += low_pole * (low - lower);
        high += high_pole * (lower - high);
        let swell := if bed.swell_share != 0.0 {
            1.0 - bed.swell_share * 0.5 * (1.0 + wave(swell_hz * seconds))
        } else {
            1.0
        };
        let tone := if bed.tone_gain != 0.0 { bed.tone_gain * wave(tone_hz * seconds) } else { 0.0 };
        raw[index] = swell * (lower - high + tone);
        loop_frame += 1;
        if loop_frame == samples.count {
            loop_frame = 0;
        }
    }
    loop_crossfade(raw, samples);
    lowpass_loop(samples, pole(rate_hz, master.sound_lowpass_hz));
    mean_remove(samples);
    peak_set(samples, bed.peak);
};

/// The nearest frequency that fits a whole number of cycles into `length_s`, one at the least.
const whole_cycles := fn(hz: f32, length_s: f32) -> f32 {
    return math.max(math.round(hz * length_s), 1.0) / length_s;
};

/// One bar of melody: which steps sound, and on which degree.
const Motif := struct {
    degrees: (?u32)[STEPS_PER_BAR_MAX] = .{};
};

/// Every step draws its leap, and its chance except in the rest of an answer.
const motif_create := fn(music: *Music, generator: *mut random.Generator, is_answer: b8) -> Motif {
    let mut motif: Motif = .{};
    let beat_steps := music.steps_per_bar / BEATS_PER_BAR;
    let highest := convert.exact(s32, music.melody_degrees);
    let reach := convert.round_nearest(f32, music.leap_degrees);
    let mut degree := convert.exact(s32, music.melody_degrees / 2);
    for step in 0 .. music.steps_per_bar {
        let chance := if step % beat_steps == 0 { music.beat_chance } else { music.note_chance };
        let leap := convert.round_nearest(s32, math.round(signed(generator) * reach));
        degree = math.clamp(degree + leap, 0 ..= highest);
        // The answer's second half rests.
        let is_cadence := is_answer and step >= music.steps_per_bar / 2;
        if not is_cadence and generator.chance(chance) {
            motif.degrees[step] = .some(convert.exact(u32, degree));
        }
    }
    if is_answer {
        motif.degrees[0] = .some(0);
    }
    return motif;
};

/// Renders with draws of the caller's, so a port can be compared with the program it came from under
/// `random.create_nyangine`. The patch has passed its check and `samples` is as long as `Patch.frames` says.
pub const music_render := fn(
    master: *Master,
    music: *Music,
    generator: *mut random.Generator,
    samples: Slice(*mut f32),
) {
    let call := motif_create(music, generator, false);
    let answer := motif_create(music, generator, true);
    for bar in 0 .. music.bars {
        let is_phrase_end := (bar + 1) % music.phrase_bars == 0;
        bar_render(master.sample_rate_hz, music, generator, if is_phrase_end { &answer } else { &call }, bar, samples);
    }
    lowpass_loop(samples, pole(master.sample_rate_hz, master.music_lowpass_hz));
    mean_remove(samples);
    peak_set(samples, music.peak);
};

const bar_render := fn(
    rate_hz: u32,
    music: *Music,
    generator: *mut random.Generator,
    motif: *Motif,
    bar: u32,
    samples: Slice(*mut f32),
) {
    let drums := &music.drums;
    let drone := &music.drone;
    let steps := music.steps_per_bar;
    let step_s := music.length_s() / convert.round_nearest(f32, music.bars * steps);
    let bar_s := convert.round_nearest(f32, bar * steps) * step_s;
    let beat_steps := steps / BEATS_PER_BAR;

    if bar % music.bars_per_chord == 0 and drone.gain > 0.0 {
        let chord := music.progression_semitones[bar / music.bars_per_chord % CHORDS];
        let hz := music.root_hz * drone.ratio * semitones_ratio(chord);
        let tone: Tone = .{
            hz,
            from_hz = hz,
            gain = drone.gain,
            attack_s = drone.attack_s,
            decay_s = drone.decay_s,
            partial_ratio = DRONE_FIFTH_RATIO,
            partial_gain = drone.fifth_gain,
            partial_decay_s = drone.decay_s,
        };
        tone_add(rate_hz, samples, frames_in(rate_hz, bar_s) % samples.count, &tone);
    }
    for step in 0 .. steps {
        let swing_s := if step % 2 == 1 { music.swing_share * step_s } else { 0.0 };
        let onset := frames_in(rate_hz, bar_s + convert.round_nearest(f32, step) * step_s + swing_s) % samples.count;
        if let .some(degree) := motif.degrees[step] {
            let hz := music.root_hz * semitones_ratio(music.scale.degree(degree));
            let is_bent := generator.chance(music.bend_chance);
            let from_hz := if is_bent { hz * semitones_ratio(-music.bend_semitones) } else { hz };
            pluck_add(rate_hz, generator, samples, onset, .{ hz, from_hz, gain = music.melody_gain }, &music.pluck);
        }
        let stroke := Stroke.parse(drums.pattern.bytes()[step]).or(.rest);
        drum_add(rate_hz, music, generator, samples, onset, stroke);
        if step % beat_steps == beat_steps / 2 and drums.shaker_gain > 0.0 {
            let hit: NoiseHit = .{
                gain = drums.shaker_gain * accent(music, generator),
                decay_s = drums.shaker_decay_s,
                highpass_hz = drums.shaker_highpass_hz,
            };
            noise_hit_add(rate_hz, generator, samples, onset, hit);
        }
    }
};

const accent := fn(music: *Music, generator: *mut random.Generator) -> f32 {
    return 1.0 - music.humanize_share * generator.unit(f32);
};

/// The accent is drawn for a rest too, so a pattern's draws do not depend on its strokes.
const drum_add := fn(
    rate_hz: u32,
    music: *Music,
    generator: *mut random.Generator,
    samples: Slice(*mut f32),
    onset: u64,
    stroke: Stroke,
) {
    let drums := &music.drums;
    let loudness := accent(music, generator);
    let tek: NoiseHit = .{
        gain = drums.tek_gain * loudness,
        decay_s = drums.tek_decay_s,
        highpass_hz = drums.tek_highpass_hz,
    };
    switch stroke {
        case .doum: {
            let tone: Tone = .{
                hz = drums.doum_hz.to,
                from_hz = drums.doum_hz.from,
                glide_s = drums.doum_glide_s,
                gain = drums.doum_gain * loudness,
                decay_s = drums.doum_decay_s,
            };
            tone_add(rate_hz, samples, onset, &tone);
        };
        case .tek: { noise_hit_add(rate_hz, generator, samples, onset, tek); };
        case .ka: {
            let mut ka := tek;
            ka.gain *= drums.ka_share;
            noise_hit_add(rate_hz, generator, samples, onset, ka);
        };
        case .rest: {};
    }
};

// THE VOICES

// Each is added into a loop's buffer from its onset and wrapped round its end, so a note struck near the end of a loop
// rings on at its start. It lasts its attack and `TAIL_DECAYS` of its longest decay, at most the buffer.

pub const tone_add := fn(rate_hz: u32, samples: Slice(*mut f32), onset: u64, tone: *Tone)
requires onset < samples.count and tone.decay_s > 0.0
{
    let rate := convert.round_nearest(f32, rate_hz);
    let longest := math.max(tone.decay_s, tone.partial_decay_s);
    let length := math.min(frames_in(rate_hz, tone.attack_s + TAIL_DECAYS * longest), samples.count);
    // What falls by the same share every frame falls by one multiply, where `exp` of the time would cost a call.
    let has_glide := tone.glide_s > 0.0;
    let has_ring := tone.partial_decay_s > 0.0 and tone.partial_gain != 0.0;
    let glide_keep := if has_glide { math.exp(-1.0 / (tone.glide_s * rate)) } else { 0.0 };
    let body_keep := math.exp(-1.0 / (tone.decay_s * rate));
    let ring_keep := if has_ring { math.exp(-1.0 / (tone.partial_decay_s * rate)) } else { 0.0 };
    let mut glide: f32 = if has_glide { 1.0 } else { 0.0 };
    let mut body_fall: f32 = 1.0;
    let mut ring_fall: f32 = 1.0;
    let mut is_falling := false;
    let mut phase: f32 = 0.0;
    let mut partial: f32 = 0.0;
    // Where the loop is written, round to its start at the end.
    let mut place := onset;
    for index in 0 .. length {
        let seconds := convert.round_nearest(f32, index) / rate;
        if seconds > tone.attack_s {
            if is_falling {
                body_fall *= body_keep;
                ring_fall *= ring_keep;
            } else {
                let after := seconds - tone.attack_s;
                body_fall = math.exp(-after / tone.decay_s);
                ring_fall = if has_ring { math.exp(-after / tone.partial_decay_s) } else { 0.0 };
                is_falling = true;
            }
        }
        let hz := tone.hz + (tone.from_hz - tone.hz) * glide;
        phase = cycle_wrap(phase + hz / rate);
        let body := wave(phase) * body_fall;
        let mut ring: f32 = 0.0;
        if has_ring {
            partial = cycle_wrap(partial + hz * tone.partial_ratio / rate);
            ring = tone.partial_gain * wave(partial) * ring_fall;
        }
        samples[place] += tone.gain * attack(seconds, tone.attack_s) * (body + ring);
        place = wrap_next(place, samples.count);
        if has_glide {
            glide = if glide > GLIDE_SETTLED { glide * glide_keep } else { 0.0 };
        }
    }
};

/// Draws exactly one number for each frame of its tail, whatever the gain, so a silent hit keeps the draws in step.
pub const noise_hit_add := fn(
    rate_hz: u32,
    generator: *mut random.Generator,
    samples: Slice(*mut f32),
    onset: u64,
    hit: NoiseHit,
)
requires onset < samples.count and hit.decay_s > 0.0
{
    let rate := convert.round_nearest(f32, rate_hz);
    let length := math.min(frames_in(rate_hz, TAIL_DECAYS * hit.decay_s), samples.count);
    if hit.gain == 0.0 {
        for _ in 0 .. length {
            _ = signed(generator);
        }
        return;
    }
    let keep := math.exp(-1.0 / (hit.decay_s * rate));
    let low_pole := pole(rate_hz, hit.highpass_hz);
    let mut low: f32 = 0.0;
    let mut envelope: f32 = 1.0;
    let mut place := onset;
    for _ in 0 .. length {
        let noise := signed(generator);
        low += low_pole * (noise - low);
        samples[place] += hit.gain * (noise - low) * envelope;
        envelope *= keep;
        place = wrap_next(place, samples.count);
    }
};

/// The pluck, then its pick's noise hit drawn after it.
pub const pluck_add := fn(
    rate_hz: u32,
    generator: *mut random.Generator,
    samples: Slice(*mut f32),
    onset: u64,
    note: struct { hz: f32; from_hz: f32; gain: f32; },
    pluck: *Pluck,
)
requires onset < samples.count and pluck.harmonics >= 1 and pluck.harmonics <= PLUCK_HARMONICS_MAX
{
    let rate := convert.round_nearest(f32, rate_hz);
    let length := math.min(frames_in(rate_hz, pluck.attack_s + TAIL_DECAYS * pluck.decay_s), samples.count);
    let mut amplitudes: f32[PLUCK_HARMONICS_MAX] = .{};
    let mut keeps: f32[PLUCK_HARMONICS_MAX] = .{};
    let mut total: f32 = 0.0;
    for harmonic in 0 .. pluck.harmonics {
        let order := convert.round_nearest(f32, harmonic + 1);
        // The envelope is folded into the amplitude, which decays in place.
        amplitudes[harmonic] = math.pow(order, -pluck.tilt);
        keeps[harmonic] = math.exp(-(1.0 + pluck.damping * (order - 1.0)) / (pluck.decay_s * rate));
        total += amplitudes[harmonic];
    }
    let mut phase: f32 = 0.0;
    // The bend is a share of its start pitch that falls by one multiply a frame. Once what is left of it adds nothing to
    // the pitch in `f32`, the pitch and so the step of the phase are fixed, and the sine and cosine turn by a rotation.
    let bend_gap := note.from_hz - note.hz;
    let bend_keep := math.exp(-1.0 / (pluck.bend_s * rate));
    let flat_step := note.hz / rate;
    let turn := flat_step * math.tau;
    let turn_cosine := math.cos(turn);
    let turn_sine := math.sin(turn);
    let mut bend: f32 = 1.0;
    let mut is_flat := math.abs(bend_gap) * bend <= note.hz * BEND_SETTLED;
    let mut cosine: f32 = 0.0;
    let mut sine: f32 = 0.0;
    let mut turns_left: u64 = 0;
    // The harmonics worked out. The higher ones die first, and one under the floor of the whole is left out for good.
    let mut active := pluck.harmonics;
    let floor := total * HARMONIC_FLOOR;
    let mut place := onset;
    for index in 0 .. length {
        let seconds := convert.round_nearest(f32, index) / rate;
        let was_flat := is_flat;
        if was_flat {
            phase = cycle_wrap(phase + flat_step);
        } else {
            phase = cycle_wrap(phase + (note.hz + bend_gap * bend) / rate);
            bend *= bend_keep;
            is_flat = math.abs(bend_gap) * bend <= note.hz * BEND_SETTLED;
        }
        if not was_flat or turns_left == 0 {
            let angle := phase * math.tau;
            cosine = math.cos(angle);
            sine = math.sin(angle);
            turns_left = PLUCK_RESEED_FRAMES;
        } else {
            let turned_cosine := cosine * turn_cosine - sine * turn_sine;
            sine = sine * turn_cosine + cosine * turn_sine;
            cosine = turned_cosine;
            turns_left -= 1;
        }
        // The harmonics by sin((n + 1) x) = 2 cos(x) sin(n x) - sin((n - 1) x), one sine a frame.
        let twice := 2.0 * cosine;
        let mut below: f32 = 0.0;
        let mut current := sine;
        let mut sum: f32 = 0.0;
        for harmonic in 0 .. active {
            sum += amplitudes[harmonic] * current;
            amplitudes[harmonic] *= keeps[harmonic];
            let above := twice * current - below;
            below = current;
            current = above;
        }
        while active > 1 and amplitudes[active - 1] < floor limit iterations PLUCK_HARMONICS_MAX {
            active -= 1;
        }
        samples[place] += note.gain * attack(seconds, pluck.attack_s) * sum / total;
        place = wrap_next(place, samples.count);
    }
    let pick: NoiseHit = .{
        gain = note.gain * pluck.pick_gain,
        decay_s = pluck.pick_decay_s,
        highpass_hz = pluck.pick_highpass_hz,
    };
    noise_hit_add(rate_hz, generator, samples, onset, pick);
};

/// How far a voice has risen, from 0 to 1.
const attack := fn(seconds: f32, attack_s: f32) -> f32 {
    return if attack_s > 0.0 { math.min(seconds / attack_s, 1.0) } else { 1.0 };
};

/// A sine by its cycles, not its radians.
const wave := fn(cycles: f32) -> f32 {
    return math.sin(cycles * math.tau);
};

/// What `cycles` has past its whole ones, which is what `math.fmod(cycles, 1.0)` gives, without a call.
const cycle_wrap := fn(cycles: f32) -> f32 {
    return cycles - math.truncate(cycles);
};

/// The place after `place` in a loop of `count`, which is the start after the end.
const wrap_next := fn(place: u64, count: u64) -> u64 {
    return if place + 1 == count { 0 } else { place + 1 };
};

const signed := fn(generator: *mut random.Generator) -> f32 {
    return 2.0 * generator.unit(f32) - 1.0;
};

// A WHOLE BUFFER, IN PLACE

/// Frames that hold `seconds` at the rate, rounded up. For ever is the largest count there is.
pub const frames_in := fn(rate_hz: u32, seconds: f32) -> u64
requires seconds >= 0.0 and rate_hz > 0
{
    return convert.saturate(u64, math.ceil(seconds * convert.round_nearest(f32, rate_hz)));
};

/// The one pole coefficient for a cutoff, by forward Euler and not by `exp`, at most 1. A high pass is `x - lowpass(x)`.
pub const pole := fn(rate_hz: u32, cutoff_hz: f32) -> f32 {
    return math.min(math.tau * cutoff_hz / convert.round_nearest(f32, rate_hz), 1.0);
};

/// The playback ratio `semitones` away: 12 is 2.
pub const semitones_ratio := fn(semitones: f32) -> f32 {
    return math.exp2(semitones / SEMITONES_PER_OCTAVE);
};

/// A one pole low pass from `state`, which it returns as it ends, so that a later run carries on without a step.
pub const lowpass := fn(samples: Slice(*mut f32), coefficient: f32, state: f32) -> f32 {
    let mut value := state;
    for sample in samples {
        value += coefficient * (*sample - value);
        *sample = value;
    }
    return value;
};

/// A low pass for a loop: a first pass only warms the state, so that the seam at the end meets the start.
pub const lowpass_loop := fn(samples: Slice(*mut f32), coefficient: f32) {
    let mut state: f32 = 0.0;
    for sample in samples {
        state += coefficient * (*sample - state);
    }
    _ = lowpass(samples, coefficient, state);
};

pub const dc_block := fn(samples: Slice(*mut f32), rate_hz: u32, cutoff_hz: f32) {
    let keep := math.exp(-math.tau * cutoff_hz / convert.round_nearest(f32, rate_hz));
    let mut input: f32 = 0.0;
    let mut output: f32 = 0.0;
    for sample in samples {
        output = *sample - input + keep * output;
        input = *sample;
        *sample = output;
    }
};

pub const mean_remove := fn(samples: Slice(*mut f32))
requires samples.count > 0
{
    let mut sum: f64 = 0.0;
    for sample in samples {
        sum += *sample;
    }
    let mean := convert.round_nearest(f32, sum / convert.round_nearest(f64, samples.count));
    for sample in samples {
        *sample -= mean;
    }
};

/// Scales the loudest sample to `peak`. Silence stays as it was.
pub const peak_set := fn(samples: Slice(*mut f32), peak: f32)
requires peak <= 1.0
{
    let mut loudest: f32 = 0.0;
    for sample in samples {
        loudest = math.max(loudest, math.abs(*sample));
    }
    if loudest <= 0.0 {
        return;
    }
    let scale := peak / loudest;
    // So quiet that no number brings it up: that is silence as well.
    if not math.is_finite(scale) {
        return;
    }
    for sample in samples {
        *sample *= scale;
    }
};

/// Fades the last `count` samples, at most all of them, down to an exact zero on the last one.
pub const fade_out := fn(samples: Slice(*mut f32), count: u64) {
    let faded := math.min(count, samples.count);
    let start := samples.count - faded;
    for index in 0 .. faded {
        let left := convert.round_nearest(f32, faded - 1 - index);
        samples[start + index] *= left / convert.round_nearest(f32, faded);
    }
};

/// A seamless loop from `raw`, whose length past the loop's own is the crossfade: the head is laid over the overrun with
/// equal power, so that the last frame runs into the first.
pub const loop_crossfade := fn(raw: Slice(*f32), samples: Slice(*mut f32))
requires raw.count >= samples.count and raw.count - samples.count < samples.count
{
    let crossfade := raw.count - samples.count;
    for index in 0 .. samples.count {
        samples[index] = raw[index];
    }
    for index in 0 .. crossfade {
        let share := convert.round_nearest(f32, index) / convert.round_nearest(f32, crossfade) * (math.pi / 2);
        samples[index] = raw[index] * math.sin(share) + raw[samples.count + index] * math.cos(share);
    }
};
