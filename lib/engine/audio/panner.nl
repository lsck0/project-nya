//! Where a sound is heard from: a listener's frame, how loud distance leaves a sound, and what each ear or loudspeaker
//! gets of it. Plain functions over plain values, so a test or an offline render places a sound exactly as the mixer does.
//!
//! The listener's frame has +x to the right, +y up and -z ahead.
scope panner;

const convert := scope "std/convert";
const math := scope "std/math";

/// An average human head, in metres. It sets the delay between the ears.
pub const HEAD_RADIUS_M: f32 = 0.0875;

/// In metres a second.
pub const SPEED_OF_SOUND: f32 = 343.0;

/// Where the far ear is rolled off for a source hard to one side, in hertz.
pub const SHADOW_HZ: f32 = 1800.0;

/// How much quieter that ear is, in decibels. Less than a head gives, so nothing sounds stuck in one ear.
pub const SIDE_LEVEL_DB: f32 = 6.0;

/// Where both ears are rolled off for a source straight behind, in hertz.
pub const REAR_SHADOW_HZ: f32 = 6500.0;

/// Above this a one pole filter barely touches a sound, so an ear shadowed no lower is not filtered at all.
pub const OPEN_HZ: f32 = 20000.0;

/// The delay line of one voice, 1.3 ms at 48 kHz, where a head needs 0.7.
pub const DELAY_FRAMES: u64 = 64;

pub const SPEAKERS_MAX: u64 = 8;

/// Shorter than this a vector has no direction.
const TINY: f32 = 1e-6;

/// What the gains of a sound swing across the front by, in radians off the centre of equal power, worked out while
/// compiling.
const SIDE_SWING: f32 = math.pi / 4 - math.atan(decibels_gain(-SIDE_LEVEL_DB));

/// What two ears get of one sound.
pub const Ears := struct {
    gain: f32x2 = .{ 1.0, 1.0 };
    delay_s: f32x2 = .{ 0.0, 0.0 };
    /// 0 is no filter.
    lowpass_hz: f32x2 = .{ 0.0, 0.0 };
};

pub const Head := struct {
    radius_m: f32 = HEAD_RADIUS_M;
    speed_of_sound: f32 = SPEED_OF_SOUND;
    shadow_hz: f32 = SHADOW_HZ;
};

/// `angle_off` is the angle off the median plane, `behind` how far behind the ears the sound is, 0 to 1.
pub const ears := fn(angle_off: f32, behind: f32, head: Head = .{}) -> Ears {
    // Straight ahead and straight behind are both 0 here: level and delay cannot tell them apart, which is the real cone
    // of confusion. The rear shadow below does.
    let lateral := math.sin(angle_off);
    let aside := math.abs(lateral);

    // Equal power, so the loudness holds as a sound swings across the front. The swing stops short of an ear, where the
    // two gains are the side level difference apart.
    let angle := math.pi / 4 + lateral * SIDE_SWING;

    // Woodworth's delay round a spherical head, the same in front and behind. The far ear is the late one.
    let lateral_angle := math.asin(math.min(aside, 1.0));
    let delay := head.radius_m / head.speed_of_sound * (lateral_angle + math.sin(lateral_angle));

    // The side shadow dulls the far ear, the rear one both, since behind the head neither outer ear faces the source.
    let side_hz := math.lerp(OPEN_HZ, head.shadow_hz, aside);
    let rear_hz := math.lerp(OPEN_HZ, REAR_SHADOW_HZ, math.clamp(behind, 0.0 ..= 1.0));
    let is_right := lateral > 0.0;
    let is_left := lateral < 0.0;
    let left_hz := math.min(rear_hz, if is_right { side_hz } else { OPEN_HZ });
    let right_hz := math.min(rear_hz, if is_left { side_hz } else { OPEN_HZ });
    return .{
        gain = .{ math.cos(angle), math.sin(angle) },
        delay_s = .{ if is_right { delay } else { 0.0 }, if is_left { delay } else { 0.0 } },
        lowpass_hz = .{
            if left_hz < OPEN_HZ { left_hz } else { 0.0 },
            if right_hz < OPEN_HZ { right_hz } else { 0.0 },
        },
    };
};

/// The angle off the median plane, positive to the right. Height and depth count alike, so something far overhead and a
/// hair to the right is nearly centred.
pub const azimuth := fn(relative: f32x3) -> f32 {
    return math.atan2(relative.x, math.length(f32x2.{ relative.y, relative.z }));
};

/// From 0 in front of the ears to 1 straight behind them.
pub const rear := fn(relative: f32x3) -> f32 {
    let behind := math.atan2(relative.z, math.length(f32x2.{ relative.x, relative.y }));
    return math.max(behind, 0.0) / (math.pi / 2);
};

/// The level left at `distance` reference distances: whole within one, one over the distance past it.
pub const distance_gain := fn(distance: f32) -> f32 {
    return if distance > 1.0 { 1.0 / distance } else { 1.0 };
};

pub const Side := enum u8 {
    ahead;
    right;
    behind;
    left;
};

/// Which quarter turn a sound is in, what a caption's marker shows.
pub const side := fn(relative: f32x3) -> Side {
    let quarter := math.round(azimuth(relative) / (math.pi / 2));
    if quarter > 0.0 {
        return .right;
    }
    if quarter < 0.0 {
        return .left;
    }
    return if relative.z > 0.0 { .behind } else { .ahead };
};

// THE LISTENER

/// An ear in a 3D world.
pub const Listener := struct {
    position: f32x3 = .{ 0.0, 0.0, 0.0 };
    forward: f32x3 = .{ 0.0, 0.0, -1.0 };
    up: f32x3 = .{ 0.0, 1.0, 0.0 };
    /// How far a sound gets before it starts to fade, in world units. Past it the level halves with each doubling.
    reference_distance: f32 = 1.0;
} requires reference_distance > 0.0;

/// How a 2D world lies in the listener's space, whose y grows down the screen.
pub const Plane := enum u8 {
    /// The screen is a wall, as in a platformer: down is down.
    side;
    /// The screen is the ground: down the screen is behind.
    top_down;
};

/// An ear in a 2D world.
pub const PlaneListener := struct {
    position: f32x2 = .{ 0.0, 0.0 };
    reference_distance: f32 = 1.0;
    plane: Plane = .side;
} requires reference_distance > 0.0;

/// Right, up and forward, each of length 1 and square to the others.
pub const Frame := struct {
    right: f32x3 = .{ 1.0, 0.0, 0.0 };
    up: f32x3 = .{ 0.0, 1.0, 0.0 };
    forward: f32x3 = .{ 0.0, 0.0, -1.0 };
};

/// One that looks along its own up has no right by itself and keeps the one of `before`, so looking straight up does not
/// swing the ears round. `.none` where forward is nothing at all or either of the two is not finite.
pub const Listener.frame := fn(listener: *Listener, before: *Frame) -> ?Frame {
    let is_finite := math.is_finite(listener.forward) and math.is_finite(listener.up);
    if not is_finite or math.length(listener.forward) < TINY {
        return .none;
    }
    let forward := math.normalize(listener.forward);
    let mut across := math.cross(listener.forward, listener.up);
    if math.length(across) < TINY {
        // What is left of the old right square to forward, or of the old up where the right is forward now.
        let is_right := math.abs(math.dot(before.right, forward)) < 0.9;
        let kept := if is_right { before.right } else { before.up };
        across = kept - forward * math.dot(kept, forward);
    }
    let right := math.normalize(across);
    return .some(.{ right, up = math.cross(right, forward), forward });
};

/// A point of the world in the listener's frame, in reference distances.
pub const Listener.relative := fn(listener: *Listener, frame: *Frame, point: f32x3) -> f32x3 {
    let offset := (point - listener.position) / listener.reference_distance;
    return .{ math.dot(offset, frame.right), math.dot(offset, frame.up), -math.dot(offset, frame.forward) };
};

pub const PlaneListener.relative := fn(listener: *PlaneListener, point: f32x2) -> f32x3 {
    let offset := (point - listener.position) / listener.reference_distance;
    return switch listener.plane {
        case .side: { .{ offset.x, -offset.y, 0.0 } };
        case .top_down: { .{ offset.x, 0.0, offset.y } };
    };
};

/// How a point is heard through two ears.
pub const Heard := struct {
    relative: f32x3;
    gain: f32;
    ears: Ears;
};

pub const heard := fn(relative: f32x3) -> Heard {
    return .{ relative, gain = distance_gain(math.length(relative)), ears = ears(azimuth(relative), rear(relative)) };
};

// LOUDSPEAKERS

/// Where each loudspeaker of SDL's layouts stands, in degrees to the right of ahead. The subwoofer has no place.
const LOW: f32 = 1000.0;
const LAYOUTS: f32[SPEAKERS_MAX][SPEAKERS_MAX] = .{
    .{ 0, LOW, LOW, LOW, LOW, LOW, LOW, LOW },
    .{ -30, 30, LOW, LOW, LOW, LOW, LOW, LOW },
    .{ -30, 30, LOW, LOW, LOW, LOW, LOW, LOW },
    .{ -30, 30, -110, 110, LOW, LOW, LOW, LOW },
    .{ -30, 30, LOW, -110, 110, LOW, LOW, LOW },
    .{ -30, 30, 0, LOW, -110, 110, LOW, LOW },
    .{ -30, 30, 0, LOW, 180, -90, 90, LOW },
    .{ -30, 30, 0, LOW, -150, 150, -90, 90 },
};

/// What each loudspeaker of a layout of `count` gets of a sound from `relative`: the two that stand either side of it
/// share it at equal power.
pub const speakers := fn(relative: f32x3, count: u32) -> f32[SPEAKERS_MAX]
requires count >= 1 and count <= 8
{
    let flat := f32x2.{ relative.x, relative.z };
    let degrees := if math.length(flat) < TINY { 0.0 } else { math.degrees(math.atan2(flat.x, -flat.y)) };
    return speakers_at(degrees, count);
};

const speakers_at := fn(degrees: f32, count: u32) -> f32[SPEAKERS_MAX] {
    let mut gains: f32[SPEAKERS_MAX] = .{};
    if count == 1 {
        gains[0] = 1.0;
        return gains;
    }
    // The nearest loudspeaker each way round the circle.
    let mut left: u32 = 0;
    let mut right: u32 = 0;
    let mut left_gap: f32 = 720.0;
    let mut right_gap: f32 = 720.0;
    for speaker in 0 .. count {
        let stands := LAYOUTS[count - 1][speaker];
        if stands >= LOW {
            continue;
        }
        let onward := around(stands - degrees);
        let back := around(degrees - stands);
        if onward < right_gap {
            right_gap = onward;
            right = speaker;
        }
        if back < left_gap {
            left_gap = back;
            left = speaker;
        }
    }
    if left == right {
        gains[left] = 1.0;
        return gains;
    }
    let share := left_gap / (left_gap + right_gap) * (math.pi / 2);
    gains[left] = math.cos(share);
    gains[right] = math.sin(share);
    return gains;
};

/// Into 0 to 360.
const around := fn(degrees: f32) -> f32 {
    let turned := math.fmod(degrees, 360.0);
    return if turned < 0.0 { turned + 360.0 } else { turned };
};

/// How the channels of a sound that is nowhere in particular reach a device: `gains[to * SPEAKERS_MAX + from]`. The same
/// layout passes through untouched, and one channel plays in both front loudspeakers as it is.
pub const spread := fn(from: u32, to: u32) -> f32[SPEAKERS_MAX * SPEAKERS_MAX]
requires from >= 1 and from <= 8 and to >= 1 and to <= 8
{
    let mut gains: f32[SPEAKERS_MAX * SPEAKERS_MAX] = .{};
    if from == to {
        for channel in 0 .. to {
            gains[channel * SPEAKERS_MAX + channel] = 1.0;
        }
        return gains;
    }
    if from == 1 {
        gains[0] = 1.0;
        gains[SPEAKERS_MAX] = 1.0;
        return gains;
    }
    if to == 1 {
        for channel in 0 .. from {
            gains[channel] = 1.0 / convert.round_nearest(f32, from);
        }
        return gains;
    }
    for channel in 0 .. from {
        let stands := LAYOUTS[from - 1][channel];
        let shares := speakers_at(if stands >= LOW { 0.0 } else { stands }, to);
        for speaker in 0 .. to {
            gains[speaker * SPEAKERS_MAX + channel] = shares[speaker];
        }
    }
    // Several channels meeting in one loudspeaker stay within its range.
    for speaker in 0 .. to {
        let row := gains[speaker * SPEAKERS_MAX .. (speaker + 1) * SPEAKERS_MAX];
        let mut total: f32 = 0.0;
        for gain in row {
            total += *gain;
        }
        if total > 1.0 {
            for gain in row {
                *gain /= total;
            }
        }
    }
    return gains;
};

/// What each side of a stereo pair keeps of a sound balanced from -1, hard left, to 1, hard right. At 0 both keep all of
/// it, so a sound that is panned to the middle is as loud as one that was never panned.
pub const balance := fn(pan: f32) -> f32x2 {
    let turned := math.clamp(pan, -1.0 ..= 1.0) * (math.pi / 2);
    return .{ if pan > 0.0 { math.cos(turned) } else { 1.0 }, if pan < 0.0 { math.cos(turned) } else { 1.0 } };
};

/// Two gains whose squares sum to 1.
pub const equal_power := fn(pan: f32) -> f32x2 {
    let angle := (pan + 1.0) * (math.pi / 4);
    return .{ math.cos(angle), math.sin(angle) };
};

/// Twenty and not ten, since a gain multiplies an amplitude.
pub const decibels_gain := fn(decibels: f32) -> f32 {
    return math.pow(10.0, decibels / 20.0);
};

/// The one pole coefficient for a cutoff, 1 at 0 Hz, which is no filter.
pub const one_pole := fn(cutoff_hz: f32, rate_hz: f32) -> f32 {
    if cutoff_hz <= 0.0 {
        return 1.0;
    }
    return math.clamp(1.0 - math.exp(-math.tau * cutoff_hz / rate_hz), 0.0 ..= 1.0);
};

/// Takes a feedback's state to exact zero once nobody could hear it. nya keeps subnormal numbers, which many processors
/// add at a hundredth of their speed, and a filter fed silence would stay among them.
pub const settled := fn(value: f32) -> f32 {
    return value + 1e-18 - 1e-18;
};

// TWO EARS

/// The state of one voice heard through `ears`: gains, filters and delays that glide to each block's target, so that a
/// turning head sweeps and never steps.
pub const EarsState := struct {
    line: f32[DELAY_FRAMES] = .{};
    write: u64 = 0;
    gain: f32x2 = .{ 1.0, 1.0 };
    coefficient: f32x2 = .{ 1.0, 1.0 };
    delay: f32x2 = .{ 0.0, 0.0 };
    shadow: f32x2 = .{ 0.0, 0.0 };
    /// Whether a block has been rendered. The first starts on its target.
    is_primed: b8 = false;
};

/// Places `mono` into `out`, a stereo pair for each value.
pub const EarsState.render := fn(
    state: *mut EarsState,
    target: *Ears,
    rate_hz: f32,
    mono: Slice(*f32),
    out: Slice(*mut f32),
)
requires out.count == mono.count * 2 and mono.count > 0
{
    // The read reaches one frame past the whole delay.
    let longest := convert.exact(f32, DELAY_FRAMES - 2);
    let coefficient := f32x2.{ one_pole(target.lowpass_hz.x, rate_hz), one_pole(target.lowpass_hz.y, rate_hz) };
    let delay := f32x2.{
        math.clamp(target.delay_s.x * rate_hz, 0.0 ..= longest),
        math.clamp(target.delay_s.y * rate_hz, 0.0 ..= longest),
    };
    if not state.is_primed {
        state.gain = target.gain;
        state.coefficient = coefficient;
        state.delay = delay;
        state.is_primed = true;
    }
    let frames := convert.round_nearest(f32, mono.count);
    let gain_step := (target.gain - state.gain) / frames;
    let coefficient_step := (coefficient - state.coefficient) / frames;
    let delay_step := (delay - state.delay) / frames;
    let mut write := state.write;
    let mut shadow := state.shadow;
    for frame in 0 .. mono.count {
        state.line[write] = mono[frame];
        let late := f32x2.{
            line_read(&state.line, write, state.delay.x),
            line_read(&state.line, write, state.delay.y),
        };
        shadow += state.coefficient * (late - shadow);
        out[frame * 2] = state.gain.x * shadow.x;
        out[frame * 2 + 1] = state.gain.y * shadow.y;
        state.gain += gain_step;
        state.coefficient += coefficient_step;
        state.delay += delay_step;
        write = (write + 1) % DELAY_FRAMES;
    }
    state.write = write;
    state.shadow = .{ settled(shadow.x), settled(shadow.y) };
    // Exactly on the target, since the steps' sum drifts.
    state.gain = target.gain;
    state.coefficient = coefficient;
    state.delay = delay;
};

/// Between two frames, so a delay that glides does not click from one whole frame to the next.
const line_read := fn(line: *f32[DELAY_FRAMES], write: u64, delay: f32) -> f32 {
    let whole := convert.truncate(u64, delay);
    let fraction := delay - convert.round_nearest(f32, whole);
    let newer := line[(write + DELAY_FRAMES - whole) % DELAY_FRAMES];
    let older := line[(write + DELAY_FRAMES - whole - 1) % DELAY_FRAMES];
    return newer + fraction * (older - newer);
};
