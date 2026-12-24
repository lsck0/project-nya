//! Time cut into pieces: a fixed step run a whole number of times, a rate turned into whole events, and phases one after
//! another.
//!
//! ```nya
//! let mut sparks := pace.Rate.{ per_second = 30.0 };
//! for _ in 0 .. sparks.advance(tick.seconds) { spark_add(); }
//! ```
scope pace;

const convert := scope "std/convert";
const math := scope "std/math";

/// A finer step of its own inside a tick, as for a rope that a whole tick would tear.
pub const FixedStep := struct {
    step: f32;
    /// Time beyond so many steps at once is dropped.
    steps_max: u32;
    carry: f32 = 0.0;
} requires step > 0.0;

/// How many steps to run now.
pub const FixedStep.advance := fn(clock: *mut FixedStep, seconds: f32) -> u32
requires seconds >= 0.0
{
    clock.carry += seconds;
    let mut steps: u32 = 0;
    while steps < clock.steps_max and clock.carry >= clock.step {
        clock.carry -= clock.step;
        steps += 1;
    }
    clock.carry = math.min(clock.carry, clock.step);
    return steps;
};

/// So many events a second, whatever the frame: the part of one that is due is carried to the next call.
pub const Rate := struct {
    per_second: f32;
    carry: f32 = 0.0;
} requires per_second >= 0.0 and math.is_finite(per_second);

/// More than a `u32` holds.
const CARRY_MAX: f32 = 4294967296.0;

/// How many events are due after `seconds` more. What is more than a `u32` holds is dropped.
pub const Rate.advance := fn(rate: *mut Rate, seconds: f32) -> u32
requires seconds >= 0.0
{
    // A rate near the largest `f32` would make the carry infinite, and it would never come down again.
    rate.carry = math.min(rate.carry + rate.per_second * seconds, CARRY_MAX);
    let due := convert.saturate(u32, rate.carry);
    rate.carry -= convert.round_nearest(f32, due);
    return due;
};

/// The rate that keeps `population` alive when each lives `lifetime` seconds.
pub const Rate.steady := fn(population: u32, lifetime: f32) -> Rate
requires lifetime > 0.0
{
    return .{ per_second = convert.round_nearest(f32, population) / lifetime };
};

/// Which of the phases, each so many seconds long, `elapsed` falls in and how far through it, `.none` before the first
/// and after the last. A phase of no length is never the answer.
pub const phase_at := fn(lengths: Slice(*f32), elapsed: f32) -> ?struct { phase: u64; share: f32; } {
    if elapsed < 0.0 {
        return .none;
    }
    let mut left := elapsed;
    for phase in 0 .. lengths.count {
        if left < lengths[phase] {
            return .some(.{ phase, share = left / lengths[phase] });
        }
        left -= lengths[phase];
    }
    return .none;
};
