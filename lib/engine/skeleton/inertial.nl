//! A change of clip without mixing the two: the new clip plays alone, and the distance from what was on screen to it
//! dies away on top. One clip is sampled where a cross fade samples two, and a foot stops where the new clip puts it.
//!
//! ```nya
//! let mut pose := skeleton.sample(clip, seconds);
//! if is_new {
//!     let before := skeleton.sample(clip, seconds - tick.seconds);
//!     inertializer.transition(&pose, .some(.{ pose = &before, seconds = tick.seconds }), 0.2);
//! }
//! inertializer.update(&mut pose, tick.seconds);
//! ```
//!
//! After Bollo, "Inertialization: High-Performance Animation Transitions in Gears of War", 2018. `update` runs in every
//! tick, since a transition starts from the pose and the speed it last let through. One takes some 20 KB, so it stands
//! with the character and not on the stack.
scope inertial;

const math := scope "std/math";
const .{ BONES_MAX, Pose } := scope "engine/skeleton";

const EPSILON: f32 = 1e-6;

/// One distance on its way to zero along a line: `c0 t^5 + c1 t^4 + c2 t^3 + c3 t^2 + c4 t + c5`, which ends without
/// speed or acceleration.
pub const Channel := struct {
    direction: f32x3 = .{ 1, 0, 0 };
    coefficients: f32[6] = .{};
    /// When it is over.
    seconds: f32 = 0.0;
};

pub const Inertializer := struct {
    positions: Channel[BONES_MAX] = .{};
    rotations: Channel[BONES_MAX] = .{};
    scales: Channel[BONES_MAX] = .{};
    /// Since the transition began.
    elapsed: f32 = 0.0;
    /// The longest channel's time.
    longest: f32 = 0.0;
    /// The last two poses let through, whose difference is the speed on screen. `latest` is the newer, and the next one
    /// takes the place of the older, so none is copied from one to the other.
    shown: Pose[2] = .{};
    latest: u8 = 0;
    /// Between those two.
    shown_seconds: f32 = 0.0;
    /// Of the last update.
    seconds_last: f32 = 0.0;
    /// How many of the two there are since the start or the last cut.
    shown_count: u32 = 0;
};

const channel_solve := fn(direction: f32x3, distance: f32, speed: f32, seconds: f32) -> Channel {
    if distance <= EPSILON or seconds <= EPSILON {
        return .{ direction };
    }
    // Already closing in, and fast enough to be there earlier.
    let end := if speed < 0.0 { math.min(seconds, -5.0 * distance / speed) } else { seconds };
    if end <= EPSILON {
        return .{ direction };
    }
    let end2 := end * end;
    let end3 := end2 * end;
    let end4 := end3 * end;
    let end5 := end4 * end;
    let acceleration := (-8.0 * speed * end - 20.0 * distance) / end2;
    return .{
        direction,
        coefficients = .{
            -(acceleration * end2 + 6.0 * speed * end + 12.0 * distance) / (2.0 * end5),
            (3.0 * acceleration * end2 + 16.0 * speed * end + 30.0 * distance) / (2.0 * end4),
            -(3.0 * acceleration * end2 + 12.0 * speed * end + 20.0 * distance) / (2.0 * end3),
            acceleration * 0.5,
            speed,
            distance,
        },
        seconds = end,
    };
};

const Channel.at := fn(channel: *Channel, seconds: f32) -> f32 {
    if seconds >= channel.seconds {
        return 0.0;
    }
    let mut value: f32 = 0.0;
    for coefficient in channel.coefficients {
        value = value * seconds + *coefficient;
    }
    return value;
};

/// Where a value was on screen and where it goes, each with the tick before. What is shown is from the last tick and the
/// target from this one, so `shown` and `target_before` are of one moment, and the distance is between those two.
const Course := struct(T: type) {
    shown: T;
    shown_before: T;
    target: T;
    target_before: T;
};

/// How long lies between the two poses of what was shown, and between the two of the target. Two ticks of a game need not
/// be equally long.
const Intervals := struct {
    /// 0 where the speed is not known.
    shown: f32;
    target: f32;
};

/// 0 for a target that stands still.
const rate := fn(interval: f32) -> f32 {
    return if interval > EPSILON { 1.0 / interval } else { 0.0 };
};

const vector_capture := fn(course: Course(f32x3), intervals: Intervals, seconds: f32) -> Channel {
    let offset := course.shown - course.target_before;
    let distance := math.length(offset);
    if distance <= EPSILON {
        return .{};
    }
    let direction := offset / distance;
    let mut speed: f32 = 0.0;
    if intervals.shown > EPSILON {
        let shown_velocity := (course.shown - course.shown_before) * rate(intervals.shown);
        let target_velocity := (course.target - course.target_before) * rate(intervals.target);
        speed = math.dot(shown_velocity - target_velocity, direction);
    }
    return channel_solve(direction, distance, speed, seconds);
};

/// The turn from one rotation to another as its axis times its angle, which can be subtracted while it is small.
const turn_between := fn(from: math.Quaternion, onto: math.Quaternion) -> f32x3 {
    let turn := (onto * from.inverse()).to_axis_angle();
    return turn.axis * turn.angle;
};

const rotation_capture := fn(course: Course(math.Quaternion), intervals: Intervals, seconds: f32) -> Channel {
    // Laid on the target it gives back what was shown.
    let offset := (course.shown * course.target_before.inverse()).to_axis_angle();
    if offset.angle <= EPSILON {
        return .{};
    }
    let mut speed: f32 = 0.0;
    if intervals.shown > EPSILON {
        let shown_velocity := turn_between(course.shown_before, course.shown) * rate(intervals.shown);
        let target_velocity := turn_between(course.target_before, course.target) * rate(intervals.target);
        speed = math.dot(shown_velocity - target_velocity, offset.axis);
    }
    return channel_solve(offset.axis, offset.angle, speed, seconds);
};

/// A pose, so many seconds before another.
pub const Earlier := struct {
    pose: *Pose;
    seconds: f32;
};

/// From what was last shown to `target`, which the caller goes on to play. `target_before` is the target at the start of
/// this tick, `.none` for one that stands still. Does nothing before the first `update`. In 0 seconds it is a cut, which
/// ends a transition that still runs.
pub const Inertializer.transition := fn(
    inertializer: *mut Inertializer,
    target: *Pose,
    target_before: ?Earlier,
    seconds: f32,
) {
    inertializer.elapsed = 0.0;
    inertializer.longest = 0.0;
    if seconds <= EPSILON {
        // The jump of a cut is no speed, so what was shown before it counts for nothing.
        inertializer.shown_count = 0;
        return;
    }
    if inertializer.shown_count == 0 {
        return;
    }
    let intervals: Intervals = .{
        shown = if inertializer.shown_count >= 2 { inertializer.shown_seconds } else { 0.0 },
        target = if let .some(earlier) := target_before { earlier.seconds } else { 0.0 },
    };
    let shown := &inertializer.shown[inertializer.latest];
    let shown_before := &inertializer.shown[1 - inertializer.latest];
    let count := math.min(target.bone_count, shown.bone_count);
    let before := if let .some(earlier) := target_before { earlier.pose } else { target };
    for bone in 0 .. BONES_MAX {
        if bone >= count {
            // What an older skeleton with more bones left behind.
            inertializer.positions[bone] = .{};
            inertializer.rotations[bone] = .{};
            inertializer.scales[bone] = .{};
            continue;
        }
        let from := &shown.local[bone];
        let from_before := &shown_before.local[bone];
        let onto := &target.local[bone];
        let onto_before := if bone < before.bone_count { &before.local[bone] } else { onto };
        let position := vector_capture(
            .{
                shown = from.position,
                shown_before = from_before.position,
                target = onto.position,
                target_before = onto_before.position,
            },
            intervals,
            seconds,
        );
        let rotation := rotation_capture(
            .{
                shown = from.rotation,
                shown_before = from_before.rotation,
                target = onto.rotation,
                target_before = onto_before.rotation,
            },
            intervals,
            seconds,
        );
        let scale := vector_capture(
            .{
                shown = from.scale,
                shown_before = from_before.scale,
                target = onto.scale,
                target_before = onto_before.scale,
            },
            intervals,
            seconds,
        );
        inertializer.positions[bone] = position;
        inertializer.rotations[bone] = rotation;
        inertializer.scales[bone] = scale;
        let longest := math.max(position.seconds, math.max(rotation.seconds, scale.seconds));
        inertializer.longest = math.max(inertializer.longest, longest);
    }
};

/// Whether a transition still runs.
pub const Inertializer.is_active := fn(inertializer: *Inertializer) -> b8 {
    return inertializer.elapsed < inertializer.longest;
};

/// What is left of the distance `alpha` of the way through the last update, laid on a pose drawn between two ticks. At
/// 1 it is what the update added.
pub const Inertializer.apply := fn(inertializer: *Inertializer, pose: *mut Pose, alpha: f32) {
    let seconds := math.max(inertializer.elapsed - inertializer.seconds_last * (1.0 - alpha), 0.0);
    if seconds >= inertializer.longest {
        return;
    }
    for bone in 0 .. pose.bone_count {
        let local := &mut pose.local[bone];
        let position := inertializer.positions[bone].at(seconds);
        if position != 0.0 {
            local.position += inertializer.positions[bone].direction * position;
        }
        let angle := inertializer.rotations[bone].at(seconds);
        if angle != 0.0 {
            let turn := math.Quaternion.about(inertializer.rotations[bone].direction, angle);
            local.rotation = (turn * local.rotation).normalize();
        }
        let scale := inertializer.scales[bone].at(seconds);
        if scale != 0.0 {
            local.scale += inertializer.scales[bone].direction * scale;
        }
    }
};

/// Lays what is left of the distance on `pose` and remembers the result as shown, so a transition during another starts
/// from what is seen.
pub const Inertializer.update := fn(inertializer: *mut Inertializer, pose: *mut Pose, seconds: f32) {
    // First, since `apply` reads both.
    inertializer.seconds_last = seconds;
    if inertializer.is_active() {
        inertializer.elapsed += seconds;
        inertializer.apply(pose, 1.0);
    } else {
        // The frames of the update that ended it still drew a rest of it, and those from now on do not.
        inertializer.longest = 0.0;
    }
    // An update of no time, as in a hit stop, leaves the speed on screen as it was.
    if seconds > 0.0 or inertializer.shown_count == 0 {
        inertializer.latest = 1 - inertializer.latest;
        inertializer.shown_seconds = seconds;
        inertializer.shown_count = math.min(inertializer.shown_count + 1, 2);
    }
    inertializer.shown[inertializer.latest] = *pose;
};
