//! Numbers, vectors and matrices. Every result here has the same bits at compile time, in every build mode and on every
//! target, R-042, and its rounding or its bound stands at the function. Two exceptions: `mul_add_fast`, and code that a
//! shader entry reaches, where the functions of `std/math/shader` follow the GPU's precision, R-095.
//!
//! A bound is over `f64`. Over `f32` a function computes in `f64` and rounds once more, which leaves it within 0.51
//! ULP. `ln_gamma` alone has an absolute bound, so near its zeros at 1 and 2 it is further off in an `f32` too.
scope math;

const .{ convert, meta } := scope "std";
const elementary := scope "std/math/elementary";
const shader := scope "std/math/shader";

pub const noise := scope "std/math/noise";
pub const numerics := scope "std/math/numerics";
pub const .{ Euler, Quaternion, Transform } := scope "std/math/transform";

pub const pi := 3.14159265358979323846264338327950288419716939937510;
/// One whole turn, `2 * pi`.
pub const tau := 6.28318530717958647692528676655900576839433879875021;
pub const e := 2.71828182845904523536028747135266249775724709369995;

// COMPARING AND CLAMPING

/// Traps with kind `overflow` on a signed minimum, as prefix `-` does.
pub const abs := fn(x: $T) -> T
requires T: Signed
{
    return if x < T.zero { -x } else { x };
};

pub const abs := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.magnitude, shader.absolute);
};

pub const abs := fn(vector: $V) -> V
requires V: Vector and V.Lane: Signed
{
    return lanes_map(vector, fn(lane) abs(lane));
};

pub const abs := fn(vector: $V) -> V
requires V: Vector and V.Lane: Float
{
    return lanes_map(vector, fn(lane) abs(lane));
};

/// The smaller one, and `right` of two equal ones. A NaN in either gives a NaN; `min_number` ignores it.
pub const min := fn(left: $T, right: T) -> T
requires T: Numeric
{
    if left < right {
        return left;
    }
    return if left >= right { right } else { left + right };
};

pub const min := fn(left: $V, right: V) -> V
requires V: Vector and V.Lane: Numeric
{
    return lanes_joined(left, right, fn(a, b) min(a, b));
};

/// The larger one, and `right` of two equal ones. A NaN in either gives a NaN; `max_number` ignores it.
pub const max := fn(left: $T, right: T) -> T
requires T: Numeric
{
    if left > right {
        return left;
    }
    return if left <= right { right } else { left + right };
};

pub const max := fn(left: $V, right: V) -> V
requires V: Vector and V.Lane: Numeric
{
    return lanes_joined(left, right, fn(a, b) max(a, b));
};

/// IEEE 754's `minimumNumber`: the number where one side is a NaN, and a NaN only where both are. Of two zeros the one
/// with a minus.
pub const min_number := fn(left: $T, right: T) -> T
requires T: Float
{
    if is_nan(left) {
        return right;
    }
    // Two equal ones differ only as zeros, and `min` gives the right one.
    let is_kept := is_nan(right) or (left <= right and left >= right and copy_sign(T.one, left) < T.zero);
    return if is_kept { left } else { min(left, right) };
};

/// IEEE 754's `maximumNumber`, as `min_number` is the least: of two zeros the one without a minus.
pub const max_number := fn(left: $T, right: T) -> T
requires T: Float
{
    if is_nan(left) {
        return right;
    }
    let is_kept := is_nan(right) or (left <= right and left >= right and copy_sign(T.one, right) < T.zero);
    return if is_kept { left } else { max(left, right) };
};

/// `x` held within the range. A NaN stays a NaN; a range that is inverted or has a NaN for an end traps.
pub const clamp := fn(x: $T, range: RangeInclusive(T)) -> T
requires T: Numeric and range.start <= range.end
{
    if x < range.start {
        return range.start;
    }
    return if x > range.end { range.end } else { x };
};

pub const clamp := fn(vector: $V, range: RangeInclusive(V)) -> V
requires V: Vector and V.Lane: Numeric
{
    return lanes_clamped(vector, range);
};

/// The size of `x` with the sign of `sign`, a zero's and a NaN's sign included.
pub const copy_sign := fn(x: $T, sign: T) -> T
requires T: Float
{
    return through_f64_two(x, sign, elementary.copy_sign, shader.copy_sign);
};

pub const is_nan := fn(x: $T) -> b8
requires T: Float
{
    return not (x <= x);
};

/// Neither a NaN nor an infinity.
pub const is_finite := fn(x: $T) -> b8
requires T: Float
{
    return x - x <= T.zero;
};

pub const is_infinite := fn(x: $T) -> b8
requires T: Float
{
    return not is_nan(x) and not is_finite(x);
};

pub const is_finite := fn(vector: $V) -> b8
requires V: Vector and V.Lane: Float
{
    return all(lanes_tested(vector, fn(lane) is_finite(lane)));
};

/// Within a relative tolerance of the larger one or an absolute one, whichever is wider, as Python's `math.isclose`. An
/// infinity is close only to itself, and a NaN to nothing.
pub const close := fn(
    left: f32,
    right: f32,
    tolerance: struct { relative: f32 = 1e-6; absolute: f32 = 1e-9; } = .{},
) -> b8
requires tolerance.relative >= 0.0 and tolerance.absolute >= 0.0
{
    return is_within(left, right, max(tolerance.relative * max(abs(left), abs(right)), tolerance.absolute));
};

pub const close := fn(
    left: f64,
    right: f64,
    tolerance: struct { relative: f64 = 1e-12; absolute: f64 = 1e-15; } = .{},
) -> b8
requires tolerance.relative >= 0.0 and tolerance.absolute >= 0.0
{
    return is_within(left, right, max(tolerance.relative * max(abs(left), abs(right)), tolerance.absolute));
};

@precedence(.equal)
pub const f32.(_ ~= _) := fn(left: f32, right: f32) -> b8 {
    return close(left, right);
};

@precedence(.equal)
pub const f64.(_ ~= _) := fn(left: f64, right: f64) -> b8 {
    return close(left, right);
};

const is_within := fn(left: $T, right: T, apart: T) -> b8
requires T: Float
{
    let is_same := left <= right and left >= right;
    return is_same or (is_finite(left) and is_finite(right) and abs(left - right) <= apart);
};

// INTEGERS

pub const add_checked := fn(left: $T, right: T) -> Result(T, union { overflow; })
requires T: Integer
{
    return checked(add_overflow(left, right));
};

pub const subtract_checked := fn(left: $T, right: T) -> Result(T, union { overflow; })
requires T: Integer
{
    return checked(subtract_overflow(left, right));
};

pub const multiply_checked := fn(left: $T, right: T) -> Result(T, union { overflow; })
requires T: Integer
{
    return checked(multiply_overflow(left, right));
};

const checked := fn(outcome: ($T, b1)) -> Result(T, union { overflow; }) {
    let (value, has_overflowed) := outcome;
    return if has_overflowed { .error(.overflow) } else { .value(value) };
};

/// The sum, or the end of the type's range it would have passed.
pub const add_saturate := fn(left: $T, right: T) -> T
requires T: Integer
{
    return add_checked(left, right).or(if right < T.zero { T.minimum } else { T.maximum });
};

pub const subtract_saturate := fn(left: $T, right: T) -> T
requires T: Integer
{
    return subtract_checked(left, right).or(if right > T.zero { T.minimum } else { T.maximum });
};

pub const multiply_saturate := fn(left: $T, right: T) -> T
requires T: Integer
{
    let is_negative := (left < T.zero) != (right < T.zero);
    return multiply_checked(left, right).or(if is_negative { T.minimum } else { T.maximum });
};

/// The sum in `T`, wrapping as `+%` does, so the loop may run in vectors.
pub const sum_wrap := fn(values: Slice(*$T)) -> T
requires T: Integer
{
    let mut total := T.zero;
    for value in values {
        total = add_wrap(total, *value);
    }
    return total;
};

/// Toward zero, as C divides. Every division traps with kind `division` on a zero divisor and with kind `overflow` on a
/// signed minimum over -1; every remainder of that pair is 0.
pub const div_truncate := fn(left: $T, right: T) -> T
requires T: Integer
{
    return divide(left, right);
};

/// What `div_truncate` leaves, with the sign of `left`.
pub const rem_truncate := fn(left: $T, right: T) -> T
requires T: Integer
{
    if is_minus_one(right) {
        return T.zero;
    }
    return remainder(left, right);
};

/// Toward minus infinity.
pub const div_floor := fn(left: $T, right: T) -> T
requires T: Integer
{
    let quotient := div_truncate(left, right);
    let rest := rem_truncate(left, right);
    return if rest != T.zero and (rest < T.zero) != (right < T.zero) { quotient - T.one } else { quotient };
};

/// What `div_floor` leaves, with the sign of `right`.
pub const rem_floor := fn(left: $T, right: T) -> T
requires T: Integer
{
    let rest := rem_truncate(left, right);
    return if rest != T.zero and (rest < T.zero) != (right < T.zero) { rest + right } else { rest };
};

/// The quotient that leaves a remainder from 0 up, whatever the signs.
pub const div_euclid := fn(left: $T, right: T) -> T
requires T: Integer
{
    let quotient := div_truncate(left, right);
    if rem_truncate(left, right) >= T.zero {
        return quotient;
    }
    return if right > T.zero { quotient - T.one } else { quotient + T.one };
};

/// In `0 .. abs(right)`.
pub const rem_euclid := fn(left: $T, right: T) -> T
requires T: Integer
{
    let rest := rem_truncate(left, right);
    if rest >= T.zero {
        return rest;
    }
    return if right > T.zero { rest + right } else { rest - right };
};

/// Toward plus infinity.
pub const div_ceil := fn(left: $T, right: T) -> T
requires T: Integer
{
    let quotient := div_truncate(left, right);
    let rest := rem_truncate(left, right);
    return if rest != T.zero and (rest < T.zero) == (right < T.zero) { quotient + T.one } else { quotient };
};

/// Traps with kind `division` where `right` does not divide `left`.
pub const div_exact := fn(left: $T, right: T) -> T
requires T: Integer
{
    let quotient := div_truncate(left, right);
    if rem_truncate(left, right) != T.zero {
        meta.trap(.division, "an exact division left a remainder");
    }
    return quotient;
};

/// `value << count`, trapping with kind `overflow` when a set bit would leave.
pub const shl_exact := fn(value: $T, count: $U) -> T
requires T: Unsigned and U: Unsigned
{
    let shifted := value << count;
    if (shifted >> count) != value {
        meta.trap(.overflow, "an exact shift lost a set bit");
    }
    return shifted;
};

/// The same bits as an unsigned integer of the same width.
pub const bits := fn(value: s8) -> u8 {
    return convert.bits(value);
};
pub const bits := fn(value: s16) -> u16 {
    return convert.bits(value);
};
pub const bits := fn(value: s32) -> u32 {
    return convert.bits(value);
};
pub const bits := fn(value: s64) -> u64 {
    return convert.bits(value);
};
pub const bits := fn(value: s128) -> u128 {
    return convert.bits(value);
};

/// The sign's copies come in from the left: a division by a power of two toward minus infinity. A count at or past the
/// width traps with kind `shift`.
pub const shift_right_arithmetic := fn(value: $S, count: $U) -> S
requires S: Signed and U: Unsigned
{
    let .some(places) := convert.checked(S, count) else {
        meta.trap(.shift, "an arithmetic shift past its type's width");
    };
    return shift_right(value, places);
};

// A name of a type, `T.divide`, is out of reach in a body its shape checks, so these are checked per instance, R-084.
const add_overflow := fn(left: $T, right: T) -> (T, b1) {
    return T.add_overflow(left, right);
};
const subtract_overflow := fn(left: $T, right: T) -> (T, b1) {
    return T.subtract_overflow(left, right);
};
const multiply_overflow := fn(left: $T, right: T) -> (T, b1) {
    return T.multiply_overflow(left, right);
};
const add_wrap := fn(left: $T, right: T) -> T {
    return left +% right;
};
const divide := fn(left: $T, right: T) -> T {
    return T.divide(left, right);
};
const remainder := fn(left: $T, right: T) -> T {
    return T.remainder(left, right);
};
const shift_right := fn(value: $T, count: T) -> T {
    return T.shift_right(value, count);
};

const is_minus_one := fn(value: $T) -> b8
requires T: Integer
{
    return value < T.zero and value + T.one == T.zero;
};

// ELEMENTARY FUNCTIONS

/// `a * b + c` rounded once, on every target: in software where it lacks the instruction. In a shader the GPU's own,
/// which need not round once.
pub const fma := fn(a: f32, b: f32, c: f32) -> f32 {
    return if meta.in_shader() {
        elementary.multiply_add_instruction(a, b, c)
    } else {
        elementary.multiply_add(a, b, c)
    };
};

pub const fma := fn(a: f64, b: f64, c: f64) -> f64 {
    return elementary.multiply_add(a, b, c);
};

/// `fma` where the target has the instruction and `a * b + c`, rounded twice, where it has not: the one function here
/// whose last bit differs between targets, so no simulated state may depend on it, R-042.
pub const mul_add_fast := fn(a: f32, b: f32, c: f32) -> f32 {
    return if elementary.HAS_FUSED { elementary.multiply_add_instruction(a, b, c) } else { a * b + c };
};

pub const mul_add_fast := fn(a: f64, b: f64, c: f64) -> f64 {
    return if elementary.HAS_FUSED { elementary.multiply_add_instruction(a, b, c) } else { a * b + c };
};

/// Correctly rounded; a NaN below zero, and minus zero stays minus zero.
pub const sqrt := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.square_root, shader.square_root);
};

pub const sqrt := fn(vector: $V) -> V
requires V: Vector and V.Lane: Float
{
    return lanes_map(vector, fn(lane) sqrt(lane));
};

/// Defined for a negative `x` too. Within 0.51 ULP.
pub const cbrt := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.cube_root, shader.cube_root);
};

/// Of radians, within 1 ULP over the whole range; a zero keeps its sign, and an infinity gives a NaN.
pub const sin := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.sine, shader.sine);
};

pub const sin := fn(vector: $V) -> V
requires V: Vector and V.Lane: Float
{
    return lanes_map(vector, fn(lane) sin(lane));
};

/// Within 1 ULP over the whole range.
pub const cos := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.cosine, shader.cosine);
};

pub const cos := fn(vector: $V) -> V
requires V: Vector and V.Lane: Float
{
    return lanes_map(vector, fn(lane) cos(lane));
};

/// Within 1 ULP over the whole range; a zero keeps its sign.
pub const tan := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.tangent, shader.tangent);
};

pub const tan := fn(vector: $V) -> V
requires V: Vector and V.Lane: Float
{
    return lanes_map(vector, fn(lane) tan(lane));
};

/// In [-pi / 2, pi / 2], within 0.51 ULP; a NaN outside [-1, 1].
pub const asin := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.arcsine, shader.arcsine);
};

/// In [0, pi], within 0.51 ULP; a NaN outside [-1, 1].
pub const acos := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.arccosine, shader.arccosine);
};

/// In [-pi / 2, pi / 2], within 0.51 ULP.
pub const atan := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.arctangent, shader.arctangent);
};

/// The angle of the point `(x, y)` in [-pi, pi], within 0.51 ULP; defined at the origin and where `x` is zero.
pub const atan2 := fn(y: $T, x: T) -> T
requires T: Float
{
    return through_f64_two(y, x, elementary.arctangent_2, shader.arctangent_2);
};

/// Within 0.55 ULP.
pub const sinh := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.sine_hyperbolic, shader.sine_hyperbolic);
};

/// Within 0.53 ULP.
pub const cosh := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.cosine_hyperbolic, shader.cosine_hyperbolic);
};

/// Within 0.57 ULP.
pub const tanh := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.tangent_hyperbolic, shader.tangent_hyperbolic);
};

/// Within 1 ULP, with IEEE 754's edges: `pow(x, 0.0)` is 1 even for a NaN,
/// and a negative base has a real power only at a whole exponent, a NaN elsewhere.
pub const pow := fn(base: $T, exponent: T) -> T
requires T: Float
{
    return through_f64_two(base, exponent, elementary.to_power, shader.power);
};

/// Within 0.52 ULP, and 0.75 where the result is subnormal.
pub const exp := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.exponential, shader.exponential);
};

/// Within 0.52 ULP, and 0.75 where the result is subnormal; exact at a whole `x`.
pub const exp2 := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.exponential_2, shader.exponential_2);
};

/// `exp(x) - 1` without the cancellation near zero, within 0.6 ULP.
pub const expm1 := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.exponential_minus_1, shader.exponential_minus_1);
};

/// Within 0.51 ULP. Every logarithm gives minus infinity at zero and a NaN below it.
pub const ln := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.logarithm, shader.logarithm);
};

/// `ln(1 + x)` without the loss near zero, within 0.51 ULP.
pub const log1p := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.logarithm_plus_1, shader.logarithm_plus_1);
};

/// Within 0.51 ULP; exact at a power of two.
pub const log2 := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.logarithm_2, shader.logarithm_2);
};

/// Within 0.51 ULP; exact at a power of ten.
pub const log10 := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.logarithm_10, shader.logarithm_10);
};

/// The natural logarithm of the gamma function, for an `x` above zero, a trap of kind `predicate` elsewhere. For an `x`
/// up to 500 its error is below 2e-14, or 2e-14 of the result where that is above 1. Over `f32` that adds to half an
/// ULP.
pub const ln_gamma := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.logarithm_gamma, shader.logarithm_gamma);
};

/// What is left of `x` after its whole multiples of `divisor` toward zero, with the sign of `x`. Exact.
pub const fmod := fn(x: $T, divisor: T) -> T
requires T: Float
{
    return through_f64_two(x, divisor, elementary.remainder, shader.remainder);
};

/// The length of `(x, y)`, within 0.75 ULP, without overflow on the way.
pub const hypot := fn(x: $T, y: T) -> T
requires T: Float
{
    return through_f64_two(x, y, elementary.hypotenuse, shader.hypotenuse);
};

/// Down to a whole number. Exact, as `ceil`, `round`, `round_even` and `truncate`; a zero, an infinity and a NaN come
/// back as they are, and a zero result keeps the sign of `x`.
pub const floor := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.floor, shader.floor);
};

pub const ceil := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.ceil, shader.ceil);
};

/// To the nearest whole number, a half away from zero.
pub const round := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.round, shader.round);
};

/// To the nearest whole number, a half to the even neighbour, as every conversion rounds.
pub const round_even := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.round_even, shader.round_even);
};

/// Toward zero.
pub const truncate := fn(x: $T) -> T
requires T: Float
{
    return through_f64(x, elementary.truncate, shader.truncate);
};

/// Over `f32` the exact path of the CPU, and in the copy of a function that stands in a shader the GPU's own, R-095.
const through_f64 := fn(x: f32, $function: fn(x: f64) -> f64, $on_gpu: fn(x: f32) -> f32) -> f32 {
    return if meta.in_shader() { on_gpu(x) } else { convert.round_nearest(f32, function(x)) };
};

const through_f64 := fn(x: f64, $function: fn(x: f64) -> f64, $_: fn(x: f32) -> f32) -> f64 {
    return function(x);
};

const through_f64_two := fn(
    x: f32,
    y: f32,
    $function: fn(x: f64, y: f64) -> f64,
    $on_gpu: fn(x: f32, y: f32) -> f32,
) -> f32 {
    return if meta.in_shader() { on_gpu(x, y) } else { convert.round_nearest(f32, function(x, y)) };
};

const through_f64_two := fn(
    x: f64,
    y: f64,
    $function: fn(x: f64, y: f64) -> f64,
    $_: fn(x: f32, y: f32) -> f32,
) -> f64 {
    return function(x, y);
};

// ONE DIMENSION

/// Exactly `start` at a `t` of 0 and exactly `end` at 1, and past them outside. The two may not lie further apart than
/// `T` reaches.
pub const lerp := fn(start: $T, end: T, t: T) -> T
requires T: Float
{
    let span := end - start;
    return if t < 0.5 { start + span * t } else { end - span * (1.0 - t) };
};

pub const lerp := fn(start: $V, end: V, t: V.Lane) -> V
requires V: Vector and V.Lane: Float
{
    return lanes_joined(start, end, fn[t](a, b) lerp(a, b, t));
};

/// 0 up to `range.start`, 1 from `range.end` on, and between them a curve that is flat at both ends. Traps on a range
/// without length.
pub const smoothstep := fn(range: Range($T), value: T) -> T
requires T: Float and (range.start < range.end or range.start > range.end)
{
    let t := clamp(inverse_lerp(range, value), 0.0 ..= 1.0);
    return t * t * (3.0 - 2.0 * t);
};

/// The `t` at which `lerp` over the range gives `value`, unclamped. Traps on a range without length.
pub const inverse_lerp := fn(range: Range($T), value: T) -> T
requires T: Float and (range.start < range.end or range.start > range.end)
{
    return (value - range.start) / (range.end - range.start);
};

/// `x` carried from one range to the other, `remap(level, 0..1, -60..0)`. Past the ends it goes on; `clamp` it after.
pub const remap := fn(x: $T, from: Range(T), onto: Range(T)) -> T
requires T: Float
{
    return lerp(onto.start, onto.end, inverse_lerp(from, x));
};

/// The nearest of `offset`, `offset + step`, `offset - step` and so on, a half away from zero.
pub const snap := fn(value: $T, step: T, offset: T = 0) -> T
requires T: Float and step > T.zero
{
    return round((value - offset) / step) * step + offset;
};

/// The share of the way to a target that a follower at `rate` per second covers in `seconds`. Two steps cover as much
/// as one twice as long, so the motion does not depend on the frame rate.
pub const damp_share := fn(rate: $T, seconds: T) -> T
requires T: Float and rate >= T.zero and seconds >= T.zero
{
    return -expm1(-rate * seconds);
};

/// Degrees to radians, within 1.5 ULP: one product with the nearest constant. `degrees` is the way back.
pub const radians := fn(angle: $T) -> T
requires T: Float
{
    return angle * (pi / 180);
};

pub const degrees := fn(angle: $T) -> T
requires T: Float
{
    return angle * (180 / pi);
};

/// The same direction in [-pi, pi), to about `T`'s last bit however many turns the angle has.
pub const angle_wrap := fn(angle: $T) -> T
requires T: Float and is_finite(angle)
{
    let half: T = pi;
    let wrapped := through_f64(angle, elementary.angle_wrap, shader.angle_wrap);
    // An `f64` just below pi rounds to the nearest `f32`, which is the other end of the same direction.
    return if wrapped >= half { -half } else { wrapped };
};

/// The size of the shorter turn between two directions, in [0, pi].
pub const angle_distance := fn(from: $T, to: T) -> T
requires T: Float
{
    return abs(angle_wrap(to - from));
};

// VECTORS

/// The sum of the lanes from `x` on, in that order, so a float vector's rounding is fixed.
pub const sum := fn(vector: $V) -> V.Lane
requires V: Vector and V.Lane: Numeric
{
    return lanes_summed(vector);
};

pub const dot := fn(left: $V, right: V) -> V.Lane
requires V: Vector and V.Lane: Numeric
{
    return lanes_summed(lanes_joined(left, right, fn(a, b) a * b));
};

/// Right-handed: `cross(x, y)` of the axes is `z`.
pub const cross := fn(left: f32x3, right: f32x3) -> f32x3 {
    return left.yzx * right.zxy - left.zxy * right.yzx;
};

pub const cross := fn(left: f64x3, right: f64x3) -> f64x3 {
    return left.yzx * right.zxy - left.zxy * right.yzx;
};

/// The square root of `dot(vector, vector)`, so the square must fit the lane type: an `f32` vector longer than about
/// 1.8e19 gives an infinity. `normalize` has no such bound.
pub const length := fn(vector: $V) -> V.Lane
requires V: Vector and V.Lane: Float
{
    return sqrt(dot(vector, vector));
};

pub const distance := fn(from: $V, to: V) -> V.Lane
requires V: Vector and V.Lane: Float
{
    return length(lanes_joined(to, from, fn(a, b) a - b));
};

/// The same direction with length 1. Traps on a zero vector, and on one with a lane that is infinite or a NaN.
pub const normalize := fn(vector: $V) -> V
requires V: Vector and V.Lane: Float
{
    let .some(unit) := direction_of(vector) else {
        meta.trap(.predicate, "a vector without a direction was normalized");
    };
    return unit;
};

/// `fallback` where `normalize` would trap.
pub const normalize_or := fn(vector: $V, fallback: V) -> V
requires V: Vector and V.Lane: Float
{
    return direction_of(vector).or(fallback);
};

/// The same direction with length 1 for a vector that is known to have one: one dot, one square root and one product.
/// A zero vector gives NaN lanes and one whose square overflows or vanishes gives an infinite or a zero length, where
/// `normalize` traps; use it for a vector that is a direction already, such as the lanes of a rotation.
pub const normalize_unchecked := fn(vector: $V) -> V
requires V: Vector and V.Lane: Float
{
    return vector * (1 / length(vector));
};

/// Whether the vector's length is 1 to within `tolerance`. It compares the square of the length, `dot`, with the
/// squares of the two ends of the range, so no square root is taken; a length within a rounding of an end may answer
/// the other way than the root would.
pub const is_unit := fn(vector: $V, tolerance: V.Lane = 1e-3) -> b8
requires V: Vector and V.Lane: Float
{
    let squared := dot(vector, vector);
    let shortest: V.Lane = if tolerance < 1 { (1 - tolerance) * (1 - tolerance) } else { 0 };
    let longest := (1 + tolerance) * (1 + tolerance);
    return squared >= shortest and squared <= longest;
};

/// The unit direction `azimuth` radians around up, from +x toward +z, and `elevation` above the xz plane.
pub const from_spherical := fn(azimuth: f32, elevation: f32) -> f32x3 {
    let level := cos(elevation);
    return .{ level * cos(azimuth), sin(elevation), level * sin(azimuth) };
};

/// `direction` held within `angle` radians of `axis`: unchanged inside the cone, else turned toward the axis onto its
/// rim. A direction straight against the axis has no side to turn on and becomes the axis. The result has length 1 to
/// the last bits, also where the two inputs only meet the clause's tolerance.
pub const cone_clamp := fn(direction: f32x3, axis: f32x3, angle: f32) -> f32x3
requires is_unit(direction) and is_unit(axis)
{
    let from := normalize(direction);
    let along := normalize(axis);
    let cosine := clamp(dot(from, along), -1.0 ..= 1.0);
    if acos(cosine) <= angle {
        return from;
    }
    let .some(across) := perpendicular(from, along) else {
        return along;
    };
    return along * cos(angle) + across * sin(angle);
};

/// The unit direction across `axis` on the side of it that `direction` lies on. `.none` where the two are parallel or
/// opposite to within an `f32`'s rounding, so that no side is known.
pub const perpendicular := fn(direction: f32x3, axis: f32x3) -> ?f32x3
requires is_unit(direction) and is_unit(axis)
{
    // To the last bit and not only to the clause's tolerance, or a difference in length would pass for a side.
    let from := normalize(direction);
    let along := normalize(axis);
    // Of two directions nearly parallel the difference is exact, and of two nearly opposite the sum.
    let apart := if dot(from, along) < 0.0 { from + along } else { from - along };
    let across := apart - along * dot(apart, along);
    if length(across) < 4.0 * f32.epsilon {
        return .none;
    }
    // Of a short one the rounding is a large part, and what of it lies along the axis goes in a second step.
    let near := normalize(across);
    return .some(normalize(near - along * dot(near, along)));
};

/// How many lanes a vector type has, for code over vectors of any size: `for axis in 0..math.lanes_count(V)`.
pub const lanes_count := fn(V: type) -> u64
requires V: Vector
{
    return lanes_counted(meta.zero(V));
};

/// A comparison's result, a `b8` for each lane of `V`, read by `all` and `any`.
pub const Mask := fn(V: type) -> type
requires V: Vector
{
    return switch lanes_counted(meta.zero(V)) {
        case 2: { b8x2 };
        case 3: { b8x3 };
        case 4: { b8x4 };
        case 8: { b8x8 };
        case 16: { b8x16 };
        case 32: { b8x32 };
        case _: { b8x64 };
    };
};

pub const lanes_less := fn(left: $V, right: V) -> Mask(V)
requires V: Vector and V.Lane: Numeric
{
    return lanes_compared(left, right, fn(a, b) a < b);
};

pub const lanes_less_equal := fn(left: $V, right: V) -> Mask(V)
requires V: Vector and V.Lane: Numeric
{
    return lanes_compared(left, right, fn(a, b) a <= b);
};

pub const lanes_greater := fn(left: $V, right: V) -> Mask(V)
requires V: Vector and V.Lane: Numeric
{
    return lanes_compared(left, right, fn(a, b) a > b);
};

pub const lanes_greater_equal := fn(left: $V, right: V) -> Mask(V)
requires V: Vector and V.Lane: Numeric
{
    return lanes_compared(left, right, fn(a, b) a >= b);
};

pub const lanes_equal := fn(left: $V, right: V) -> Mask(V)
requires V: Vector and V.Lane: Numeric
{
    return lanes_compared(left, right, fn(a, b) a == b);
};

pub const lanes_not_equal := fn(left: $V, right: V) -> Mask(V)
requires V: Vector and V.Lane: Numeric
{
    return lanes_compared(left, right, fn(a, b) a != b);
};

pub const all := fn(mask: $M) -> b8
requires M: Vector and M.Lane == b8
{
    let lanes: b8[_] = .{ mask };
    let mut every: b8 = true;
    for lane in lanes {
        every = *lane and every;
    }
    return every;
};

pub const any := fn(mask: $M) -> b8
requires M: Vector and M.Lane == b8
{
    let lanes: b8[_] = .{ mask };
    let mut some: b8 = false;
    for lane in lanes {
        some = *lane or some;
    }
    return some;
};

/// `function` over every lane, `lanes_map(position, fn(lane) math.floor(lane))`.
pub const lanes_map := fn(vector: $V, $function: fn(lane: V.Lane) -> V.Lane) -> V
requires V: Vector
{
    return lanes_mapped(vector, function);
};

// `Vector` grants a body the lane type alone, so what walks the lanes is checked per instance, R-084. An array literal
// lays a vector's lanes out in order, R-045, and takes its length from them.
const lanes_counted := fn(vector: $V) -> u64 {
    let lanes: V.Lane[_] = .{ vector };
    return lanes.count;
};

const lanes_mapped := fn(vector: $V, $function: fn(lane: V.Lane) -> V.Lane) -> V {
    let mut result := vector;
    for index in 0 .. lanes_counted(vector) {
        result[index] = function(vector[index]);
    }
    return result;
};

const lanes_joined := fn(left: $V, right: V, $function: fn(a: V.Lane, b: V.Lane) -> V.Lane) -> V {
    let mut result := left;
    for index in 0 .. lanes_counted(left) {
        result[index] = function(left[index], right[index]);
    }
    return result;
};

const lanes_compared := fn(left: $V, right: V, $function: fn(a: V.Lane, b: V.Lane) -> b8) -> Mask(V) {
    let mut mask := meta.zero(Mask(V));
    for index in 0 .. lanes_counted(left) {
        mask[index] = function(left[index], right[index]);
    }
    return mask;
};

const lanes_tested := fn(vector: $V, $function: fn(lane: V.Lane) -> b8) -> Mask(V) {
    return lanes_compared(vector, vector, fn(lane, _) function(lane));
};

const lanes_clamped := fn(vector: $V, range: RangeInclusive(V)) -> V {
    let mut result := vector;
    for index in 0 .. lanes_counted(vector) {
        result[index] = clamp(vector[index], range.start[index] ..= range.end[index]);
    }
    return result;
};

const lanes_summed := fn(vector: $V) -> V.Lane {
    let mut total := vector[0];
    for index in 1 .. lanes_counted(vector) {
        total += vector[index];
    }
    return total;
};

/// `.none` for a zero vector and for one with a lane that is infinite or a NaN. The largest lane is divided out first,
/// so no square overflows or vanishes.
const direction_of := fn(vector: $V) -> ?V {
    let mut largest := V.Lane.zero;
    for index in 0 .. lanes_counted(vector) {
        largest = max(largest, abs(vector[index]));
    }
    if not is_finite(largest) or largest <= V.Lane.zero {
        return .none;
    }
    // A subnormal's quotients would lose their low bits, so it is lifted into the normal range first.
    let lift: V.Lane = if largest < 0x1p-100 { 0x1p100 } else { 1 };
    let near := vector * lift / (largest * lift);
    return near / length(near);
};

// MATRICES

/// The identity of a square matrix type, `identity(f32x4x4)`.
pub const identity := fn(M: type) -> M {
    let mut result := meta.zero(M);
    for index in 0 .. lanes_counted(result[0]) {
        result[index][index] = 1;
    }
    return result;
};

/// Rows for columns: the inverse of a rotation, and how a matrix written by rows is entered.
pub const transpose := fn(matrix: $M) -> M {
    let mut result := matrix;
    let count := lanes_counted(matrix[0]);
    for column in 0 .. count {
        for row in 0 .. count {
            result[row][column] = matrix[column][row];
        }
    }
    return result;
};

// Projections go onto a clip space with x and y in -1 to 1, y up, and a depth from 0 to 1. A view is right-handed and
// looks down -z.

/// For drawing in two dimensions: the rectangle fills clip space, and a depth passes through as it is.
pub const orthographic := fn(edges: struct { left: f32; right: f32; top: f32; bottom: f32; }) -> f32x4x4
requires edges.left != edges.right and edges.top != edges.bottom
{
    let width := edges.right - edges.left;
    let height := edges.top - edges.bottom;
    return .{
        f32x4.{ 2.0 / width, 0, 0, 0 },
        f32x4.{ 0, 2.0 / height, 0, 0 },
        f32x4.{ 0, 0, 1, 0 },
        f32x4.{ -(edges.right + edges.left) / width, -(edges.top + edges.bottom) / height, 0, 1 },
    };
};

/// What a camera sees: `aspect` is width over height, and the depths are distances in front of it.
pub const View := struct {
    aspect: f32;
    near: f32;
    far: f32;
} requires aspect > 0.0 and near < far;

/// Distance shrinks things. `field_of_view` is the whole angle from bottom to top, in radians. `view.far` may be an
/// infinity here.
pub const perspective := fn(field_of_view: f32, view: View) -> f32x4x4
requires field_of_view > 0.0 and field_of_view < pi and view.near > 0.0
{
    let focal := 1.0 / tan(field_of_view * 0.5);
    // Its limit where the view has no far end.
    let share: f32 = if is_finite(view.far) { view.far / (view.near - view.far) } else { -1.0 };
    return .{
        f32x4.{ focal / view.aspect, 0, 0, 0 },
        f32x4.{ 0, focal, 0, 0 },
        f32x4.{ 0, 0, share, -1 },
        f32x4.{ 0, 0, view.near * share, 0 },
    };
};

/// The same view without a vanishing point: `height` is all it shows from bottom to top, at every distance.
pub const orthographic_view := fn(height: f32, view: View) -> f32x4x4
requires height > 0.0 and is_finite(view.far)
{
    let depth := view.near - view.far;
    return .{
        f32x4.{ 2.0 / (height * view.aspect), 0, 0, 0 },
        f32x4.{ 0, 2.0 / height, 0, 0 },
        f32x4.{ 0, 0, 1.0 / depth, 0 },
        f32x4.{ 0, 0, view.near / depth, 1 },
    };
};

/// The view matrix of a camera at `eye` aimed at `target`. The identity where `target` is `eye` or straight along `up`,
/// since no frame follows from those, and a camera is often placed before it is aimed.
pub const look_at := fn(eye: f32x3, target: f32x3, up: f32x3) -> f32x4x4 {
    let .some(forward) := direction_of(target - eye) else {
        return identity(f32x4x4);
    };
    let .some(above) := perpendicular(normalize_or(up, .{ 0, 1, 0 }), forward) else {
        return identity(f32x4x4);
    };
    let right := cross(forward, above);
    // The view carries the world into the camera's frame, so its rotation is the transpose of the camera's axes.
    return .{
        f32x4.{ right.x, above.x, -forward.x, 0 },
        f32x4.{ right.y, above.y, -forward.y, 0 },
        f32x4.{ right.z, above.z, -forward.z, 0 },
        f32x4.{ -dot(right, eye), -dot(above, eye), dot(forward, eye), 1 },
    };
};

/// A model matrix: scale, then rotate, then move.
pub const model := fn(translation: f32x3, rotation: f32x3x3, scale: f32x3) -> f32x4x4 {
    return .{
        f32x4.{ rotation[0] * scale.x, 0 },
        f32x4.{ rotation[1] * scale.y, 0 },
        f32x4.{ rotation[2] * scale.z, 0 },
        f32x4.{ translation, 1 },
    };
};
