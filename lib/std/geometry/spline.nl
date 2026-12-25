//! Smooth curves through a few knots, asked by the distance along them, so what moves on one keeps its speed.
//!
//! ```nya
//! let mut path: spline.Path(f32x2) = .{ is_closed = true };
//! path.knots.append(corners[..])!;
//! let track := spline.Spline(f32x2).create(path)!;
//! let position := track.point(speed * seconds); // around and around
//! ```
//!
//! A path that `create` takes answers every question: a NaN along the curve counts as its start, and where the curve
//! stands still its direction is the one it leaves in, or at the end of an open curve the one it arrives in.
scope spline;

const .{ convert, list, math, meta, slice } := scope "std";
const .{ Quaternion } := scope "std/math";

/// A closed path of 32 knots, or ten Bezier segments.
pub const KNOTS_MAX := 32;

/// Knots nearer to each other than this are one, since the segment between them has no direction.
pub const COINCIDENT_DISTANCE := 1e-4;

/// No knot is further from the origin on any axis. Past about ten thousand times this the squares of the speeds are
/// past an `f32`.
pub const COORDINATE_MAX := 1e15;

/// A closed path through its knots has as many segments as knots, the most there can be.
const SEGMENTS_MAX := KNOTS_MAX;

/// Of the table of lengths, for each segment. Between two of them the exact length is integrated.
const SAMPLES_PER_SEGMENT := 16;
const SAMPLES_MAX := SEGMENTS_MAX * SAMPLES_PER_SEGMENT + 1;
const SAMPLE_STEP := 1.0 / SAMPLES_PER_SEGMENT;

/// Two or three do, but beside a place where the curve stands still, where each only halves what is missing.
const LENGTH_STEPS_MAX := 8;
/// Of the stretch between two samples.
const LENGTH_TOLERANCE := 1e-5;

const CLOSEST_STEPS_MAX := 16;

/// A speed under this share of what it is summed from has too few digits left to point well.
const STILL_SHARE := 1.0 / 16384.0;
/// And one under this share has none, so it is taken for 0.
const ROUNDING_SHARE := 1.0 / 1048576.0;
/// How far from where the curve stands still its direction is read, as a share of the segment.
const STILL_STEP := 1.0 / 1024.0;

/// Shorter than this, what is left of a direction beside a tangent is its rounding.
const BESIDE_MIN := 1e-4;
/// The square of a chord too short to mirror by.
const CHORD_SQUARE_MIN := 1e-12;

const UP: f32x3 = .{ 0.0, 1.0, 0.0 };

/// Gauss-Legendre with five points on -1 to 1, exact for polynomials up to the ninth degree.
const GAUSS_POINTS: struct { place: f32; weight: f32; }[5] = .{
    .{ place = 0.0, weight = 0.5688888888888889 },
    .{ place = -0.5384693101056831, weight = 0.4786286704993665 },
    .{ place = 0.5384693101056831, weight = 0.4786286704993665 },
    .{ place = -0.9061798459386640, weight = 0.2369268850561891 },
    .{ place = 0.9061798459386640, weight = 0.2369268850561891 },
};

pub const Kind := enum u8 {
    /// Through every knot, centripetal, so it makes no loop and no cusp between two that are close.
    catmull_rom;
    /// Through every third knot, and the two between are where the curve pulls to: anchor, handle, handle, anchor.
    /// Open that takes `3n + 1` knots and closed `3n`.
    cubic_bezier;
};

/// What a file holds and an editor changes.
pub const Path := struct(V: type) {
    kind: Kind = .catmull_rom;
    /// From the last knot on to the first.
    is_closed: b8 = false;
    knots: list.Fixed(V, KNOTS_MAX) = .{};
};

/// Why a path has no curve, with the knot or segment at fault.
pub const PathError := union {
    /// Catmull-Rom takes two knots open and three closed.
    knots_too_few: struct { least: u64; };
    /// Neither `3n + 1` open nor `3n` closed.
    bezier_incomplete;
    /// Further out than `COORDINATE_MAX`, or not finite.
    knot_out_of_range: u64;
    /// This one and the next.
    knots_coincide: u64;
    /// All four knots of a Bezier segment are in one place.
    segment_empty: u64;
};

/// `V` is `f32x2` or `f32x3`. Every distance along the curve is held at the ends of an open one and goes around a
/// closed one, backward too.
pub const Spline := struct(V: type) {
    is_closed: b8;
    segment_count: u64;
    /// Each segment's cubic, the highest power first, over 0 to 1.
    coefficients: V[SEGMENTS_MAX][4] = .{};
    /// From the start to each sample.
    lengths: f32[SAMPLES_MAX] = .{};
};

pub const Spline.create := fn(path: Path($V)) -> Result(Spline(V), PathError) {
    path_check(path)!;
    let knots := path.knots.view();
    let count := path.knots.count;
    let is_bezier := path.kind == .cubic_bezier;
    let knots_per_segment: u64 = if is_bezier { 3 } else { 1 };
    let mut spline: Spline(V) = .{
        is_closed = path.is_closed,
        segment_count = (if path.is_closed { count } else { count - 1 }) / knots_per_segment,
    };
    for segment in 0 .. spline.segment_count {
        let first := segment * knots_per_segment;
        spline.coefficients[segment] = if is_bezier {
            bezier(knots[first], knots[first + 1], knots[first + 2], knots[(first + 3) % count])
        } else {
            let from := knots[first];
            let to := knots[(first + 1) % count];
            let chord := to - from;
            // An open path's ends mirror their neighbour, so the first and the last segment have a knot either side.
            // Said by the way to it: the knot itself could round onto the end.
            let has_before := path.is_closed or first > 0;
            let has_after := path.is_closed or first + 2 < count;
            let incoming := if has_before { from - knots[(first + count - 1) % count] } else { chord };
            let outgoing := if has_after { knots[(first + 2) % count] - to } else { chord };
            catmull_rom(from, incoming, chord, outgoing)
        };
        let start := segment * SAMPLES_PER_SEGMENT;
        // Summed by itself, since behind a segment a million times as long the table no longer shows it.
        let mut segment_length: f32 = 0.0;
        for sample in start .. start + SAMPLES_PER_SEGMENT {
            let place := convert.round_nearest(f32, sample - start) * SAMPLE_STEP;
            let length := arc_length(&spline.coefficients[segment], place, place + SAMPLE_STEP);
            spline.lengths[sample + 1] = spline.lengths[sample] + length;
            segment_length += length;
        }
        if not (segment_length >= COINCIDENT_DISTANCE) {
            return .error(.segment_empty(segment));
        }
    }
    return .value(spline);
};

pub const Spline.length := fn(spline: *Spline($V)) -> f32 {
    return spline.lengths[spline.sample_count()];
};

pub const Spline.point := fn(spline: *Spline($V), along: f32) -> V {
    return spline.position(spline.parameter_at(along));
};

/// The direction of travel, of length 1. Where the curve stands still, as at an anchor whose handle lies on it or at a
/// cusp, it is the one the curve leaves in, and at the end of an open curve the one it arrives in.
pub const Spline.tangent := fn(spline: *Spline($V), along: f32) -> V {
    return spline.direction(spline.parameter_at(along));
};

/// The place on the curve nearest to `point`, and how far from it that is. The search starts from the nearest sample,
/// so where two passes of the curve differ by less than a sample is long it may be the other one. For a point with a
/// NaN, or further off than the square of an `f32` counts, it is the start, and the distance no finite number.
pub const Spline.closest := fn(spline: *Spline($V), point: V) -> struct { along: f32; distance: f32; } {
    let samples := spline.sample_count();
    let mut nearest: u64 = 0;
    let mut square: f32 = f32.infinity;
    for sample in 0 ..= samples {
        let offset := spline.sample_position(sample) - point;
        if math.dot(offset, offset) < square {
            nearest = sample;
            square = math.dot(offset, offset);
        }
    }
    if not (square < f32.infinity) {
        return .{ along = 0.0, distance = math.length(spline.position(0.0) - point) };
    }
    let mut parameter := convert.round_nearest(f32, nearest) * SAMPLE_STEP;
    // The stretch up to the sample and the one from it on, each by itself: at a knot the curve may turn a corner.
    for side in u64.(0) .. 2 {
        let is_before := side == 0;
        if not spline.is_closed and nearest == (if is_before { 0 } else { samples }) {
            continue;
        }
        let stretch := (nearest + side + samples - 1) % samples;
        let segment := stretch / SAMPLES_PER_SEGMENT;
        let low := convert.round_nearest(f32, stretch % SAMPLES_PER_SEGMENT) * SAMPLE_STEP;
        let start := if is_before { low + SAMPLE_STEP } else { low };
        let found := closest_on(&spline.coefficients[segment], point, low, start);
        if found.square < square {
            square = found.square;
            parameter = convert.round_nearest(f32, segment) + found.place;
        }
    }
    return .{ along = spline.length_to(parameter), distance = math.sqrt(square) };
};

/// The place nearest to `point` in the stretch from `low` to the next sample, from one of its ends on.
const closest_on := fn(cubic: *$V[4], point: V, low: f32, start: f32) -> struct { place: f32; square: f32; } {
    let first := position_of(cubic, start) - point;
    let mut place := start;
    let mut square := math.dot(first, first);
    // Newton on the slope of the squared distance, and where the curve bends away a plain step down it. One that does
    // not come nearer is not taken, and the next goes less far.
    let mut reach: f32 = SAMPLE_STEP;
    for _ in 0 .. CLOSEST_STEPS_MAX {
        let offset := position_of(cubic, place) - point;
        let velocity := velocity_of(cubic, place);
        let speed := math.dot(velocity, velocity);
        let curvature := speed + math.dot(offset, acceleration_of(cubic, place));
        let divisor := if curvature > 0.0 { curvature } else { speed };
        // Standing still there is no slope to follow, so the step is a try.
        let step := if divisor > 0.0 {
            math.clamp(-math.dot(offset, velocity) / divisor, -reach ..= reach)
        } else if place > low {
            -reach
        } else {
            reach
        };
        let next := math.clamp(place + step, low ..= low + SAMPLE_STEP);
        if next == place {
            break;
        }
        let offset_next := position_of(cubic, next) - point;
        let square_next := math.dot(offset_next, offset_next);
        if square_next < square {
            place = next;
            square = square_next;
        } else {
            reach = math.abs(step) * 0.5;
        }
    }
    return .{ place, square };
};

// A parameter runs from 0 to the number of segments, one for each, and at an uneven speed.

const Spline.sample_count := fn(spline: *Spline($V)) -> u64 {
    return spline.segment_count * SAMPLES_PER_SEGMENT;
};

const Spline.parameter_end := fn(spline: *Spline($V)) -> f32 {
    return convert.round_nearest(f32, spline.segment_count);
};

const Spline.parameter_bound := fn(spline: *Spline($V), parameter: f32) -> f32 {
    return bound(parameter, spline.parameter_end(), spline.is_closed);
};

/// Into 0 to `end`, around a closed curve, whose end is its start, and held at the ends of an open one. What is no
/// number, as an infinity is on a closed one, is the start.
const bound := fn(place: f32, end: f32, is_closed: b8) -> f32 {
    // A place inside the curve, as one is that an earlier call bounded, is its own bound: no `fmod` for it.
    if place > 0.0 and place < end {
        return place;
    }
    let rest := if is_closed { math.fmod(place, end) } else { place };
    let bounded := if is_closed and rest < 0.0 { rest + end } else { rest };
    if not (bounded > 0.0) or (is_closed and bounded == end) {
        return 0.0;
    }
    return math.min(bounded, end);
};

const Spline.segment_at := fn(spline: *Spline($V), parameter: f32) -> struct { cubic: *V[4]; place: f32; } {
    let bounded := spline.parameter_bound(parameter);
    let segment := math.min(convert.truncate(u64, bounded), spline.segment_count - 1);
    return .{ cubic = &spline.coefficients[segment], place = bounded - convert.round_nearest(f32, segment) };
};

const Spline.position := fn(spline: *Spline($V), parameter: f32) -> V {
    let .{ cubic, place } := spline.segment_at(parameter);
    return position_of(cubic, place);
};

/// The place of sample `sample`, 0 to `sample_count` for the curve's end, by its segment and the place in it, with no
/// bound to find them by. The end of a closed curve is its start.
const Spline.sample_position := fn(spline: *Spline($V), sample: u64) -> V {
    let at := if spline.is_closed and sample == spline.sample_count() { 0 } else { sample };
    let segment := math.min(at / SAMPLES_PER_SEGMENT, spline.segment_count - 1);
    let place := convert.round_nearest(f32, at - segment * SAMPLES_PER_SEGMENT) * SAMPLE_STEP;
    return position_of(&spline.coefficients[segment], place);
};

const Spline.velocity := fn(spline: *Spline($V), parameter: f32) -> V {
    let .{ cubic, place } := spline.segment_at(parameter);
    return velocity_of(cubic, place);
};

/// The velocity's direction, and next to where that is 0, the one it has a little further off: onward from there, or
/// before it where the curve is still slowing down. A cubic that `create` takes has one or the other, and the x axis
/// stands for neither.
const Spline.direction := fn(spline: *Spline($V), parameter: f32) -> V {
    let .{ cubic, place } := spline.segment_at(parameter);
    let velocity := velocity_of(cubic, place);
    let summed := math.length(cubic[0]) + math.length(cubic[1]) + math.length(cubic[2]);
    let mut other := meta.zero(V);
    other[0] = 1.0;
    let speed := math.length(velocity);
    if speed > summed * STILL_SHARE {
        return math.normalize_or(velocity, other);
    }
    let acceleration := acceleration_of(cubic, place);
    // Beside the end of the segment it is the end that stands still, and the segment only arrives there.
    let is_arriving := if speed > summed * ROUNDING_SHARE {
        math.dot(velocity, acceleration) < 0.0
    } else {
        place + STILL_STEP > 1.0
    };
    // The velocity there without the one here, which is mostly rounding, and without the length of the step.
    let onward: f32 = if is_arriving { -1.0 } else { 1.0 };
    return math.normalize_or(acceleration * onward + cubic[0] * (3.0 * STILL_STEP), other);
};

const position_of := fn(cubic: *$V[4], place: f32) -> V {
    return ((cubic[0] * place + cubic[1]) * place + cubic[2]) * place + cubic[3];
};

const velocity_of := fn(cubic: *$V[4], place: f32) -> V {
    return (cubic[0] * (3.0 * place) + cubic[1] * 2.0) * place + cubic[2];
};

const acceleration_of := fn(cubic: *$V[4], place: f32) -> V {
    return cubic[0] * (6.0 * place) + cubic[1] * 2.0;
};

/// The length of one cubic from `start` to `end`, both in 0 to 1.
const arc_length := fn(cubic: *$V[4], start: f32, end: f32) -> f32 {
    let half := (end - start) * 0.5;
    let middle := (end + start) * 0.5;
    let mut total: f32 = 0.0;
    for point in GAUSS_POINTS {
        total += point.weight * math.length(velocity_of(cubic, middle + half * point.place));
    }
    return total * half;
};

/// The sample at or before a bounded parameter that has another after it.
const Spline.sample_at := fn(spline: *Spline($V), parameter: f32) -> u64 {
    return math.min(convert.truncate(u64, parameter * SAMPLES_PER_SEGMENT), spline.sample_count() - 1);
};

/// Along the curve from its start to a bounded parameter: the table up to the sample, the rest integrated.
const Spline.length_to := fn(spline: *Spline($V), parameter: f32) -> f32 {
    let sample := spline.sample_at(parameter);
    let segment := sample / SAMPLES_PER_SEGMENT;
    let start := convert.round_nearest(f32, sample % SAMPLES_PER_SEGMENT) * SAMPLE_STEP;
    let end := parameter - convert.round_nearest(f32, segment);
    return spline.lengths[sample] + arc_length(&spline.coefficients[segment], start, end);
};

/// The other way around: the table gives two samples, and Newton's method on the exact length the place between them.
const Spline.parameter_at := fn(spline: *Spline($V), along: f32) -> f32 {
    let target := bound(along, spline.length(), spline.is_closed);
    let samples := spline.sample_count();
    let after := slice.partition_point(spline.lengths[..samples], fn[target](length) *length <= target);
    let sample := math.max(after, 1) - 1;
    let start := convert.round_nearest(f32, sample) * SAMPLE_STEP;
    let end := start + SAMPLE_STEP;
    let span := spline.lengths[sample + 1] - spline.lengths[sample];
    let mut parameter := start;
    if span > 0.0 {
        parameter += SAMPLE_STEP * (target - spline.lengths[sample]) / span;
    }
    for _ in 0 .. LENGTH_STEPS_MAX {
        let missing := target - spline.length_to(parameter);
        let speed := math.length(spline.velocity(parameter));
        if math.abs(missing) <= span * LENGTH_TOLERANCE or not (speed > 0.0) {
            break;
        }
        parameter = math.clamp(parameter + missing / speed, start ..= end);
    }
    return parameter;
};

const path_check := fn(path: Path($V)) -> Result(void, PathError) {
    let knots := path.knots.view();
    let count := path.knots.count;
    for index in 0 .. count {
        // Asked for what holds, so a NaN is out of range.
        if not math.all(math.lanes_less_equal(math.abs(knots[index]), meta.zero(V) + COORDINATE_MAX)) {
            return .error(.knot_out_of_range(index));
        }
    }
    if path.kind == .cubic_bezier {
        let ends: u64 = if path.is_closed { 0 } else { 1 };
        return if count >= 3 + ends and (count - ends) % 3 == 0 { .value } else { .error(.bezier_incomplete) };
    }
    let least: u64 = if path.is_closed { 3 } else { 2 };
    if count < least {
        return .error(.knots_too_few(.{ least }));
    }
    let pairs := if path.is_closed { count } else { count - 1 };
    for index in 0 .. pairs {
        if math.distance(knots[index], knots[(index + 1) % count]) < COINCIDENT_DISTANCE {
            return .error(.knots_coincide(index));
        }
    }
};

/// The cubic from `from` along `chord` to the next knot, by the centripetal tangents: knots are as far apart as the
/// root of their distance. `incoming` leads here from the knot before, `outgoing` from the next knot to the one after.
const catmull_rom := fn(from: $V, incoming: V, chord: V, outgoing: V) -> V[4] {
    let first := math.sqrt(math.length(incoming));
    let middle := math.sqrt(math.length(chord));
    let last := math.sqrt(math.length(outgoing));
    let leaving := chord + (incoming / first - (incoming + chord) / (first + middle)) * middle;
    let arriving := chord + (outgoing / last - (chord + outgoing) / (middle + last)) * middle;
    return .{ leaving + arriving - chord * 2.0, chord * 3.0 - leaving * 2.0 - arriving, leaving, from };
};

/// From the ways between the four, since far from the origin sums of the places themselves are rounded to theirs.
const bezier := fn(from: $V, leaving: V, arriving: V, to: V) -> V[4] {
    let first := leaving - from;
    let middle := arriving - leaving;
    let last := to - arriving;
    return .{ last - middle * 2.0 + first, (middle - first) * 3.0, first * 3.0, from };
};

// RAIL

/// A curve in space and which way is up along it, turning as little as can be: for a track, a pipe or a camera whose
/// cross section must not twist.
pub const Rail := struct {
    spline: Spline(f32x3);
    /// At every sample.
    normals: f32x3[SAMPLES_MAX] = .{};
};

/// Three directions of length 1 at right angles, `binormal` being `cross(tangent, normal)`.
pub const Frame := struct {
    position: f32x3;
    tangent: f32x3;
    normal: f32x3;
    binormal: f32x3;
};

/// By double reflection, Wang and others, "Computation of Rotation Minimizing Frames", 2008. The first normal is as
/// near to `up` as it can be, y for an `up` of zero. Where the curve starts along `up` it is the axis that the curve is
/// furthest from, x before z where two are as far.
pub const Rail.create := fn(spline: Spline(f32x3), up: f32x3 = UP) -> Rail {
    let mut rail: Rail = .{ spline };
    let samples := spline.sample_count();
    let mut tangents: f32x3[SAMPLES_MAX] = meta.unwritten(f32x3[SAMPLES_MAX]);
    let mut position := spline.position(0.0);
    let mut tangent := spline.direction(0.0);
    tangents[0] = tangent;
    rail.normals[0] = across(math.normalize_or(up, UP), tangent);
    for sample in 1 ..= samples {
        let parameter := convert.round_nearest(f32, sample) * SAMPLE_STEP;
        let position_next := spline.position(parameter);
        let tangent_next := spline.direction(parameter);
        let chord := position_next - position;
        let normal := reflected(rail.normals[sample - 1], chord);
        let turned := reflected(normal, tangent_next - reflected(tangent, chord));
        rail.normals[sample] = across(turned, tangent_next);
        tangents[sample] = tangent_next;
        position = position_next;
        tangent = tangent_next;
    }
    if spline.is_closed {
        // Back at its start the normal stands turned by what the whole curve twists. Each sample undoes its share.
        let start := rail.normals[0];
        let end := rail.normals[samples];
        let twist := math.atan2(math.dot(math.cross(end, start), tangents[0]), math.dot(end, start));
        for sample in 1 ..= samples {
            let share := convert.round_nearest(f32, sample) / convert.round_nearest(f32, samples);
            let turn := Quaternion.about(tangents[sample], twist * share);
            rail.normals[sample] = turn.rotate(rail.normals[sample]);
        }
    }
    return rail;
};

pub const Rail.frame := fn(rail: *Rail, along: f32) -> Frame {
    let parameter := rail.spline.parameter_at(along);
    let sample := rail.spline.sample_at(parameter);
    let share := parameter * SAMPLES_PER_SEGMENT - convert.round_nearest(f32, sample);
    let tangent := rail.spline.direction(parameter);
    let normal := across(math.lerp(rail.normals[sample], rail.normals[sample + 1], share), tangent);
    return .{ position = rail.spline.position(parameter), tangent, normal, binormal = math.cross(tangent, normal) };
};

/// The part of `direction` at a right angle to `tangent`, of length 1. Where that is next to nothing, the part of the
/// axis that the tangent is furthest from.
const across := fn(direction: f32x3, tangent: f32x3) -> f32x3 {
    let beside := direction - tangent * math.dot(direction, tangent);
    if math.length(beside) > BESIDE_MIN {
        return math.normalize(beside);
    }
    let mut furthest: u64 = 0;
    for axis in u64.(1) .. 3 {
        if math.abs(tangent[axis]) < math.abs(tangent[furthest]) {
            furthest = axis;
        }
    }
    let mut other: f32x3 = .{ 0.0, 0.0, 0.0 };
    other[furthest] = 1.0;
    return math.normalize(other - tangent * tangent[furthest]);
};

/// Mirrored in the plane at a right angle to `through`, and as it was when that is next to nothing.
const reflected := fn(vector: f32x3, through: f32x3) -> f32x3 {
    let square := math.dot(through, through);
    if square < CHORD_SQUARE_MIN {
        return vector;
    }
    return vector - through * (2.0 / square * math.dot(through, vector));
};
