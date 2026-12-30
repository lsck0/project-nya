//! The shapes a change takes over time, each from 0 at 0 to 1 at 1. Only numbers in and out: `engine/tween` moves values by
//! them, and a draw or a sound may ask for one itself.
scope ease;

const math := scope "std/math";
const meta := scope "std/meta";

/// `_in` starts slowly, `_out` ends slowly, `_in_out` does both.
pub const Ease := enum u8 {
    linear;
    smoothstep;
    smootherstep;
    quadratic_in;
    quadratic_out;
    quadratic_in_out;
    cubic_in;
    cubic_out;
    cubic_in_out;
    quartic_in;
    quartic_out;
    quartic_in_out;
    quintic_in;
    quintic_out;
    quintic_in_out;
    sine_in;
    sine_out;
    sine_in_out;
    exponential_in;
    exponential_out;
    exponential_in_out;
    circular_in;
    circular_out;
    circular_in_out;
    back_in;
    back_out;
    back_in_out;
    elastic_in;
    elastic_out;
    elastic_in_out;
    bounce_in;
    bounce_out;
    bounce_in_out;
};

/// The eases before the families, which come three by three.
const SINGLES: u8 = 3;
const Way := enum u8 { in_only; out_only; both; };

/// The curve at `share`, held to 0 to 1. `back` and `elastic` pass their ends on the way.
pub const Ease.at := fn(ease: Ease, share: f32) -> f32 {
    let t := math.clamp(share, 0.0 ..= 1.0);
    if t == 0.0 or t == 1.0 {
        return t;
    }
    let number := meta.enum_value(ease);
    if number < SINGLES {
        return switch ease {
            case .smoothstep: { t * t * (3.0 - 2.0 * t) };
            case .smootherstep: { t * t * t * (t * (t * 6.0 - 15.0) + 10.0) };
            case _: { t };
        };
    }
    let .some(family) := Family.from_value((number - SINGLES) / 3) else {
        unreachable;
    };
    let .some(way) := Way.from_value((number - SINGLES) % 3) else {
        unreachable;
    };
    // The other two ways are the first one turned round, and put together from both halves.
    return switch way {
        case .in_only: { family.start(t, false) };
        case .out_only: { 1.0 - family.start(1.0 - t, false) };
        case .both: {
            if t < 0.5 {
                family.start(2.0 * t, true) * 0.5
            } else {
                1.0 - family.start(2.0 - 2.0 * t, true) * 0.5
            }
        };
    };
};

/// In the order of `Ease`.
const Family := enum u8 {
    quadratic;
    cubic;
    quartic;
    quintic;
    sine;
    exponential;
    circular;
    back;
    elastic;
    bounce;
};

/// The `_in` curve. Two families swing wider where only half the time is theirs.
const Family.start := fn(family: Family, t: f32, is_half: b8) -> f32 {
    return switch family {
        case .quadratic: { t * t };
        case .cubic: { t * t * t };
        case .quartic: { t * t * t * t };
        case .quintic: { t * t * t * t * t };
        case .sine: { 1.0 - math.cos(t * f32.(math.pi) * 0.5) };
        case .exponential: { if t <= 0.0 { 0.0 } else { math.exp2(10.0 * t - 10.0) } };
        case .circular: { 1.0 - math.sqrt(1.0 - t * t) };
        case .back: {
            let overshoot: f32 = if is_half { 1.70158 * 1.525 } else { 1.70158 };
            t * t * ((overshoot + 1.0) * t - overshoot)
        };
        case .elastic: {
            // Of one swing, as a share of the whole.
            let period: f32 = if is_half { 0.45 } else { 0.3 };
            let phase := (t - 1.0 - period * 0.25) * f32.(math.tau) / period;
            if t <= 0.0 { 0.0 } else if t >= 1.0 { 1.0 } else { -math.exp2(10.0 * t - 10.0) * math.sin(phase) }
        };
        case .bounce: { 1.0 - bounces(1.0 - t) };
    };
};

/// A ball let fall that lands four times.
const bounces := fn(t: f32) -> f32 {
    const STEEPNESS: f32 = 7.5625;
    const WIDTH: f32 = 2.75;
    let (middle, height): (f32, f32) = if t < 1.0 / WIDTH {
        (0.0, 0.0)
    } else if t < 2.0 / WIDTH {
        (1.5 / WIDTH, 0.75)
    } else if t < 2.5 / WIDTH {
        (2.25 / WIDTH, 0.9375)
    } else {
        (2.625 / WIDTH, 0.984375)
    };
    let away := t - middle;
    return STEEPNESS * away * away + height;
};

const NEWTON_STEPS: u64 = 8;
const HALVINGS: u64 = 16;

/// The curve of CSS's `cubic-bezier(x1, y1, x2, y2)`, `first` and `second` its two control points.
pub const bezier := fn(first: f32x2, second: f32x2, share: f32) -> f32 {
    if share <= 0.0 {
        return 0.0;
    }
    if share >= 1.0 {
        return 1.0;
    }
    return bezier_axis(first.y, second.y, bezier_solve(first.x, second.x, share));
};

const bezier_axis := fn(first: f32, second: f32, s: f32) -> f32 {
    let rest := 1.0 - s;
    return 3.0 * rest * rest * s * first + 3.0 * rest * s * s * second + s * s * s;
};

/// Where on the curve its x is `wanted`.
const bezier_solve := fn(first: f32, second: f32, wanted: f32) -> f32 {
    let mut s := wanted;
    for _ in 0 .. NEWTON_STEPS {
        let miss := bezier_axis(first, second, s) - wanted;
        if math.abs(miss) < 1e-6 {
            return s;
        }
        let rest := 1.0 - s;
        let slope := 3.0 * rest * rest * first + 6.0 * rest * s * (second - first) + 3.0 * s * s * (1.0 - second);
        // A flat place gives no way to go.
        if math.abs(slope) < 1e-7 {
            break;
        }
        s = math.clamp(s - miss / slope, 0.0 ..= 1.0);
    }
    let mut low: f32 = 0.0;
    let mut high: f32 = 1.0;
    for _ in 0 .. HALVINGS {
        let middle := (low + high) * 0.5;
        if bezier_axis(first, second, middle) < wanted {
            low = middle;
        } else {
            high = middle;
        }
    }
    return (low + high) * 0.5;
};

/// Swings into 1, `frequency` times a unit of time, dying down by `damping`. A value that follows a moving target is
/// `math.numerics.Spring`.
pub const spring := fn(seconds: f32, frequency: f32, damping: f32) -> f32 {
    return 1.0 - math.exp(-damping * seconds) * math.cos(frequency * seconds * f32.(math.tau));
};

/// -1 to 1, one swing a cycle.
pub const wave := fn(cycles: f32) -> f32 {
    return math.sin(cycles * f32.(math.tau));
};

/// 0 to 1 and back, one a cycle, starting at 0.
pub const wave_raised := fn(cycles: f32) -> f32 {
    return 0.5 * (1.0 - math.cos(cycles * f32.(math.tau)));
};

/// A swing of `amplitude` that dies down to 0 at 1, after `turns`.
pub const wobble := fn(amplitude: f32, share: f32, turns: f32) -> f32 {
    return amplitude * (1.0 - share) * math.cos(turns * f32.(math.tau) * share);
};

/// A throw: 0 at both ends, `peak` in the middle.
pub const arc := fn(peak: f32, share: f32) -> f32
requires share >= 0.0 and share <= 1.0
{
    return peak * (4.0 * share * (1.0 - share));
};

/// Moves the weights so that `target` ends at 1 and the others at 0, `fade_seconds` long.
pub const weights_fade := fn(weights: Slice(*mut f32), target: u64, fade_seconds: f32, seconds: f32)
requires target < weights.count and fade_seconds > 0.0
{
    let share := math.min(seconds / fade_seconds, 1.0);
    for index in 0 .. weights.count {
        let goal: f32 = if index == target { 1.0 } else { 0.0 };
        weights[index] += (goal - weights[index]) * share;
    }
};

/// Up and down once over `length` seconds, 0 outside of them, as every envelope is.
pub const envelope_pulse := fn(elapsed: f32, length: f32) -> f32 {
    return if elapsed < 0.0 or elapsed >= length { 0.0 } else { math.sin(f32.(math.pi) * elapsed / length) };
};

/// From 1 down to 0, the faster at first the higher the `power`.
pub const envelope_decay := fn(elapsed: f32, length: f32, power: u32) -> f32 {
    if elapsed < 0.0 or elapsed >= length {
        return 0.0;
    }
    // Multiplied out, so that every machine gives the same bits.
    let rest := 1.0 - elapsed / length;
    let mut level: f32 = 1.0;
    for _ in 0 .. power {
        level *= rest;
    }
    return level;
};

/// Rises by `ease` for `pop` seconds and fades out over the whole `length`.
pub const envelope_pop_fade := fn(elapsed: f32, pop: f32, length: f32, ease: Ease) -> f32
requires pop > 0.0 and pop <= length
{
    if elapsed < 0.0 or elapsed >= length {
        return 0.0;
    }
    return ease.at(elapsed / pop) * (1.0 - Ease.smoothstep.at(elapsed / length));
};
