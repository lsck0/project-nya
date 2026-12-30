//! The elementary functions over `f64`, the one libm of R-042. Every one is built from additions, multiplications,
//! divisions, integer arithmetic and `fma`, all of which IEEE 754 rounds in one way, so a result has the same bits in
//! the interpreter, in every build mode and on every target. Most of them carry a second `f64` of precision to the end
//! and round once. `std/math` gives them to programs; the bounds in ULP stand here, at each function.
scope elementary;

const bits := scope "std/bits";
const build := scope "std/build";
const convert := scope "std/convert";
const cpu := scope "std/cpu";
const meta := scope "std/meta";

const MANTISSA_BITS: s32 = 52;
const EXPONENT_BIAS: s32 = 1023;
const MANTISSA_MASK: u64 = 0x000FFFFFFFFFFFFF;
const SIGN_MASK: u64 = 0x8000000000000000;
const MANTISSA_UNIT: f64 = 0x1p52;

/// Below it a function that starts as `x` rounds to `x`.
const LINEAR_BELOW: f64 = 0x1p-27;

/// `high + low`, the first the sum rounded to `f64` and the second what that rounding lost: about 106 bits.
pub const Double := struct {
    high: f64;
    low: f64 = 0.0;
};

const HALF_PI: Double = .{ high = 0x1.921FB54442D18p0, low = 0x1.1A62633145C07p-54 };
const PI: Double = .{ high = 0x1.921FB54442D18p1, low = 0x1.1A62633145C07p-53 };
const LN_2: Double = .{ high = 0x1.62E42FEFA39EFp-1, low = 0x1.ABC9E3B39803Fp-56 };
const INVERSE_LN_2: Double = .{ high = 0x1.71547652B82FEp0, low = 0x1.777D0FFDA0D24p-56 };
const INVERSE_LN_10: Double = .{ high = 0x1.BCB7B1526E50Ep-2, low = 0x1.95355BAAAFAD3p-57 };
const TWO_THIRDS: Double = .{ high = 0x1.5555555555555p-1, low = 0x1.5555555555555p-55 };
const ONE_SIXTH: Double = .{ high = 0x1.5555555555555p-3, low = 0x1.5555555555555p-57 };
const HALF_LN_TAU: f64 = 0x1.D67F1C864BEB5p-1;
const QUARTER_PI: f64 = 0x1.921FB54442D18p-1;
const SQUARE_ROOT_2: f64 = 0x1.6A09E667F3BCDp0;

/// `ln(2)` in two parts, the first with enough low zero bits that its product with any exponent is exact.
const LN_2_COARSE: f64 = 0x1.62E42FEEp-1;
const LN_2_REST: f64 = 0x1.A39EF35793C76p-33;

/// The bits of `2 / pi`, 64 zero bits before its binary point so that a window of them never starts before the table.
const TWO_OVER_PI: u64[_] = .{
    0x0000000000000000,
    0xA2F9836E4E441529,
    0xFC2757D1F534DDC0,
    0xDB6295993C439041,
    0xFE5163ABDEBBC561,
    0xB7246E3A424DD2E0,
    0x06492EEA09D1921C,
    0xFE1DEB1CB129A73E,
    0xE88235F52EBB4484,
    0xE99C7026B45F7E41,
    0x3991D639835339F4,
    0x9C845F8BBDF9283B,
    0x1FF897FFDE05980F,
    0xEF2F118B5A0A6D1F,
    0x6D367ECF27CB09B7,
    0x4F463F669E5FEA2D,
    0x7527BAC7EBE5F17B,
    0x3D0739F78A5292EA,
    0x6BFB5FB11F8D5D08,
    0x56033046FC7B6BAB,
};

/// `arctangent(index / 8)`.
const ARCTANGENTS: Double[_] = .{
    .{ high = 0.0 },
    .{ high = 0x1.FD5BA9AAC2F6Ep-4, low = -0x1.CD37686760C17p-59 },
    .{ high = 0x1.F5B75F92C80DDp-3, low = 0x1.8AB6E3CF7AFBDp-57 },
    .{ high = 0x1.6F61941E4DEF1p-2, low = -0x1.C63AAE6F6E918p-56 },
    .{ high = 0x1.DAC670561BB4Fp-2, low = 0x1.A2B7F222F65E2p-56 },
    .{ high = 0x1.1E00BABDEFEB4p-1, low = -0x1.928DF287A668Fp-58 },
    .{ high = 0x1.4978FA3269EE1p-1, low = 0x1.2419A87F2A458p-56 },
    .{ high = 0x1.700A7C5784634p-1, low = -0x1.8C34D25AADEF6p-56 },
    .{ high = 0x1.921FB54442D18p-1, low = 0x1.1A62633145C07p-55 },
};

// Taylor coefficients, each series cut where the next term is below a fiftieth of an ULP over the range its function
// reduces to. The comment is the power the first one multiplies; a series in `x * x` steps by two.

// x^3
const SINE: f64[_] = .{
    -1.0 / 6.0,
    1.0 / 120.0,
    -1.0 / 5040.0,
    1.0 / 362880.0,
    -1.0 / 39916800.0,
    1.0 / 6227020800.0,
    -1.0 / 1307674368000.0,
    1.0 / 355687428096000.0,
};
// x^4
const COSINE: f64[_] = .{
    1.0 / 24.0,
    -1.0 / 720.0,
    1.0 / 40320.0,
    -1.0 / 3628800.0,
    1.0 / 479001600.0,
    -1.0 / 87178291200.0,
    1.0 / 20922789888000.0,
    -1.0 / 6402373705728000.0,
};
// x^5
const SINE_HYPERBOLIC: f64[_] = .{
    1.0 / 120.0,
    1.0 / 5040.0,
    1.0 / 362880.0,
    1.0 / 39916800.0,
    1.0 / 6227020800.0,
    1.0 / 1307674368000.0,
    1.0 / 355687428096000.0,
};
// x^3, in steps of one
const EXPONENTIAL: f64[_] = .{
    1.0 / 6.0,
    1.0 / 24.0,
    1.0 / 120.0,
    1.0 / 720.0,
    1.0 / 5040.0,
    1.0 / 40320.0,
    1.0 / 362880.0,
    1.0 / 3628800.0,
    1.0 / 39916800.0,
    1.0 / 479001600.0,
    1.0 / 6227020800.0,
    1.0 / 87178291200.0,
};
// x^5
const LOGARITHM: f64[_] = .{
    2.0 / 5.0,
    2.0 / 7.0,
    2.0 / 9.0,
    2.0 / 11.0,
    2.0 / 13.0,
    2.0 / 15.0,
    2.0 / 17.0,
    2.0 / 19.0,
    2.0 / 21.0,
    2.0 / 23.0,
    2.0 / 25.0,
};
// x^3
const ARCTANGENT: f64[_] = .{ -1.0 / 3.0, 1.0 / 5.0, -1.0 / 7.0, 1.0 / 9.0, -1.0 / 11.0, 1.0 / 13.0, -1.0 / 15.0 };
// x^-1, Stirling's series
const STIRLING: f64[_] = .{
    1.0 / 12.0,
    -1.0 / 360.0,
    1.0 / 1260.0,
    -1.0 / 1680.0,
    1.0 / 1188.0,
    -691.0 / 360360.0,
    1.0 / 156.0,
};

/// Whether the build may assume the instruction for a fused multiply-add, which `x86_64` alone keeps optional.
pub const HAS_FUSED := switch build.target.arch {
    case .x86_64: { cpu.Feature.fma in build.target.features };
    case .aarch64: { true };
    case .riscv64: { true };
    case .wasm64: { false };
};

@intrinsic("f32.float_multiply_add")
pub const multiply_add_instruction: fn(left: f32, right: f32, addend: f32) -> f32;
@intrinsic("f64.float_multiply_add")
pub const multiply_add_instruction: fn(left: f64, right: f64, addend: f64) -> f64;

/// `left * right + addend`, rounded once: by the instruction where the build has it, else by `multiply_add_software`.
/// Both give the same bits.
pub const multiply_add := fn(left: f32, right: f32, addend: f32) -> f32 {
    return if HAS_FUSED {
        multiply_add_instruction(left, right, addend)
    } else {
        multiply_add_software(left, right, addend)
    };
};

pub const multiply_add := fn(left: f64, right: f64, addend: f64) -> f64 {
    return if HAS_FUSED {
        multiply_add_instruction(left, right, addend)
    } else {
        multiply_add_software(left, right, addend)
    };
};

/// `multiply_add` out of additions and products that round. The product of two `f32` is exact in an `f64`. The sum is
/// rounded to odd there, so that no tie arises that the exact sum does not have, and the second rounding is the only
/// one that counts.
pub const multiply_add_software := fn(left: f32, right: f32, addend: f32) -> f32 {
    let sum := two_sum(f64.(left) * right, addend);
    let pattern := convert.bits(sum.high);
    if not is_finite(sum.high) or sum.low == 0.0 or (pattern % 2) == 1 {
        return convert.round_nearest(f32, sum.high);
    }
    let is_more := (sum.low > 0.0) == (sum.high > 0.0);
    return convert.round_nearest(f32, from_bits(if is_more { pattern + 1 } else { pattern - 1 }));
};

/// `multiply_add` in integers alone.
pub const multiply_add_software := fn(left: f64, right: f64, addend: f64) -> f64 {
    if not is_finite(left) or not is_finite(right) or left == 0.0 or right == 0.0 {
        return left * right + addend;
    }
    // The product may pass the range where the exact one, or its sum with the addend, does not.
    if not is_finite(addend) {
        return addend;
    }
    if addend == 0.0 {
        return left * right;
    }
    let first := whole_of(left);
    let second := whole_of(right);
    let third := whole_of(addend);
    // The highest set bit is 124 or 125 of the product and 124 of the addend, so that their sum stays below 2^127.
    let product := (u128.(first.whole) * second.whole) << 20;
    let product_power := first.power + second.power - 20;
    let added := u128.(third.whole) << 72;
    let added_power := third.power - 72;
    let power := s32_most(product_power, added_power);
    // The zeros at the low end leave with any shift up to 20. After a longer one the first bits of the difference stand
    // so far above the sticky bit that it only ever breaks a tie.
    let product_part := shifted_sticky(product, power - product_power);
    let added_part := shifted_sticky(added, power - added_power);
    let is_product_negative := is_negative(left) != is_negative(right);
    if is_product_negative == is_negative(addend) {
        return rounded(product_part + added_part, power, is_product_negative);
    }
    if product_part == added_part {
        return 0.0;
    }
    if product_part > added_part {
        return rounded(product_part - added_part, power, is_product_negative);
    }
    return rounded(added_part - product_part, power, is_negative(addend));
};

/// A size as `whole * 2^power`, `whole` from 2^52 to below 2^53.
const Whole := struct {
    whole: u64;
    power: s32;
};

const whole_of := fn(x: f64) -> Whole {
    let size := magnitude(x);
    let power := exponent(size) - MANTISSA_BITS;
    return .{ whole = convert.exact(u64, scale(size, -power)), power };
};

/// `value >> places`, its lowest bit set where a set bit left.
const shifted_sticky := fn(value: u128, places: s32) -> u128
requires value > 0 and places >= 0
{
    if places >= 128 {
        return 1;
    }
    let count := convert.exact(u32, places);
    let kept := value >> count;
    return if (kept << count) == value { kept } else { kept | 1 };
};

/// `total * 2^power` in the nearest `f64`, a half to the even one, with a sign before it.
const rounded := fn(total: u128, power: s32, has_minus: b8) -> f64
requires total > 0 and power > -4000 and power < 4000
{
    let width := 128 - convert.exact(s32, bits.leading_zeros(total));
    // What does not fit 53 bits, or lies below the smallest subnormal's bit.
    let dropped := s32_most(width - 53, -1074 - power);
    let mut whole := total;
    if dropped > 0 {
        let count := convert.exact(u32, s32_least(dropped, 127));
        let half := u128.(1) << (count - 1);
        let kept := total >> count;
        let rest := total - (kept << count);
        // Past 127 places the total is below the half, too.
        let rounds_up := dropped < 128 and (rest > half or (rest == half and (kept % 2) == 1));
        whole = if rounds_up { kept + 1 } else { kept };
    }
    let size := scale(convert.exact(f64, whole), power + s32_most(dropped, 0));
    return if has_minus { -size } else { size };
};

/// The float whose bits these are.
pub const from_bits := fn(bits: u64) -> f64 {
    let mut value: f64 = 0.0;
    let target := meta.bytes_mut(&mut value);
    let source := meta.bytes(&bits);
    for index in 0 .. source.count {
        target[index] = source[index];
    }
    return value;
};

pub const is_negative := fn(x: f64) -> b8 {
    return (convert.bits(x) & SIGN_MASK) != 0;
};

pub const magnitude := fn(x: f64) -> f64 {
    return from_bits(convert.bits(x) & ~SIGN_MASK);
};

pub const copy_sign := fn(x: f64, sign: f64) -> f64 {
    return if is_negative(sign) { -magnitude(x) } else { magnitude(x) };
};

pub const is_nan := fn(x: f64) -> b8 {
    return x != x;
};

const is_finite := fn(x: f64) -> b8 {
    return magnitude(x) < f64.infinity;
};

/// The `n` with `2^n <= x < 2^(n + 1)`.
pub const exponent := fn(x: f64) -> s32
requires x > 0.0 and x < f64.infinity
limit depth 2
{
    let field := convert.bits(x) >> 52;
    if field == 0 {
        return exponent(x * 0x1p54) - 54;
    }
    return convert.exact(s32, field) - EXPONENT_BIAS;
};

/// `x * 2^power`, rounded once however far below the normal range it lands.
pub const scale := fn(x: f64, power: s32) -> f64 {
    let mut result := x;
    let mut rest := power;
    if rest > 1023 {
        result *= 0x1p1023;
        rest = s32_least(rest - 1023, 1023);
    } else if rest < -1022 {
        // 54 bits stay above the subnormal range, so only the last product rounds.
        result *= 0x1p-968;
        rest = s32_most(rest + 968, -1022);
    }
    return result * from_bits(convert.exact(u64, rest + EXPONENT_BIAS) << 52);
};

const s32_least := fn(left: s32, right: s32) -> s32 {
    return if left < right { left } else { right };
};

const s32_most := fn(left: s32, right: s32) -> s32 {
    return if left > right { left } else { right };
};

const two_sum := fn(left: f64, right: f64) -> Double {
    let high := left + right;
    let right_kept := high - left;
    return .{ high, low = (left - (high - right_kept)) + (right - right_kept) };
};

/// `left * right` as the rounded product and the exact error that rounding made. With the instruction it is one fused
/// multiply-add; without it, Dekker's product of Veltkamp's halves, 17 plain operations that give the same bits, while
/// the operands and the product keep clear of overflow and of the underflow that would round the error. At the edges
/// of the range it is the software `multiply_add`.
const two_product := fn(left: f64, right: f64) -> Double {
    let high := left * right;
    if HAS_FUSED {
        return .{ high, low = multiply_add_instruction(left, right, -high) };
    }
    // Written so that a NaN fails every comparison and takes the software path with an infinity.
    let are_halves_exact := left > -SPLIT_OPERAND_MAX and left < SPLIT_OPERAND_MAX and
        right > -SPLIT_OPERAND_MAX and right < SPLIT_OPERAND_MAX and
        (high >= SPLIT_PRODUCT_MIN or high <= -SPLIT_PRODUCT_MIN);
    if not are_halves_exact {
        return .{ high, low = multiply_add_software(left, right, -high) };
    }
    let left_split := split_halves(left);
    let right_split := split_halves(right);
    let large := left_split.high * right_split.high - high;
    let middle := left_split.high * right_split.low + left_split.low * right_split.high;
    return .{ high, low = (large + middle) + left_split.low * right_split.low };
};

/// The operands of Veltkamp's split, which multiplies by 2^27 + 1, stay below 2^995, and the product above 2^-916 so
/// that the product of the two low halves, 2^-106 of it, is a normal number.
const SPLIT_OPERAND_MAX: f64 = 1.0e299;
const SPLIT_PRODUCT_MIN: f64 = 1.0e-250;

/// `value` as two floats of 26 bits each that add up to it exactly, Veltkamp's split.
const split_halves := fn(value: f64) -> Double {
    let scaled := 134217729.0 * value;
    let high := scaled - (scaled - value);
    return .{ high, low = value - high };
};

@precedence(.add)
const Double.(_ + _) := fn(left: Double, right: Double) -> Double {
    let sum := two_sum(left.high, right.high);
    return two_sum(sum.high, sum.low + (left.low + right.low));
};

const Double.(-_) := fn(value: Double) -> Double {
    return .{ high = -value.high, low = -value.low };
};

@precedence(.add)
const Double.(_ - _) := fn(left: Double, right: Double) -> Double {
    return left + -right;
};

@precedence(.multiply)
const Double.(_ * _) := fn(left: Double, right: Double) -> Double {
    let product := two_product(left.high, right.high);
    return two_sum(product.high, product.low + (left.high * right.low + left.low * right.high));
};

@precedence(.multiply)
const Double.(_ / _) := fn(left: Double, right: Double) -> Double {
    let quotient := left.high / right.high;
    let rest := multiply_add(-quotient, right.high, left.high);
    return two_sum(quotient, (rest + (left.low - quotient * right.low)) / right.high);
};

const Double.scaled := fn(value: Double, power: s32) -> Double {
    return .{ high = scale(value.high, power), low = scale(value.low, power) };
};

/// `coefficients[0] + coefficients[1] * x + ...`, by Horner's rule from the last one.
const series := fn(x: f64, coefficients: Slice(*f64)) -> f64 {
    let mut sum: f64 = 0.0;
    for index in 0 .. coefficients.count {
        sum = sum * x + coefficients[coefficients.count - 1 - index];
    }
    return sum;
};

/// Correctly rounded: IEEE 754's square root.
///
/// Newton's iteration gives the root to within a unit or two, and the exact remainder in integers settles the rest.
pub const square_root := fn(x: f64) -> f64 {
    if is_nan(x) or x == 0.0 or x == f64.infinity {
        return x;
    }
    if x < 0.0 {
        return f64.nan;
    }
    // 1200 is even and past every exponent, so the division never sees a negative.
    let half := convert.exact(s32, convert.exact(u32, exponent(x) + 1200) / 2) - 600;
    let radicand := scale(x, -2 * half);
    let mut inverse := from_bits(0x5FE6EB50C7B537A9 - (convert.bits(radicand) >> 1));
    unroll for _ in 0 .. 4 {
        inverse *= 1.5 - 0.5 * radicand * inverse * inverse;
    }

    let target := u128.(convert.truncate(u64, radicand * MANTISSA_UNIT)) << 52;
    let mut root := u128.(convert.truncate(u64, radicand * inverse * MANTISSA_UNIT));
    while root * root > target limit iterations 64 {
        root -= 1;
    }
    while (root + 1) * (root + 1) <= target limit iterations 64 {
        root += 1;
    }
    if target - root * root > root {
        root += 1;
    }
    return scale(convert.exact(f64, root), half - MANTISSA_BITS);
};

const Double.square_root := fn(value: Double) -> Double {
    let root := square_root(value.high);
    if root == 0.0 {
        return .{ high = 0.0 };
    }
    let rest := multiply_add(-root, root, value.high) + value.low;
    return two_sum(root, rest / (2.0 * root));
};

/// Within 0.51 ULP.
pub const cube_root := fn(x: f64) -> f64 {
    let positive := magnitude(x);
    if not is_finite(x) or x == 0.0 {
        return x;
    }
    let third := convert.exact(s32, convert.exact(u32, exponent(positive) + 1200) / 3) - 400;
    let radicand := scale(positive, -3 * third);
    let mut root := 0.8 + 0.16 * radicand;
    unroll for _ in 0 .. 5 {
        root -= (root * root * root - radicand) / (3.0 * root * root);
    }
    let cube := two_product(root, root) * Double.{ high = root };
    let rest := (radicand - cube.high) - cube.low;
    return copy_sign(scale(root + rest / (3.0 * root * root), third), x);
};

/// Within 0.75 ULP, and without overflow or underflow on the way.
pub const hypotenuse := fn(x: f64, y: f64) -> f64 {
    let first := magnitude(x);
    let second := magnitude(y);
    if first == f64.infinity or second == f64.infinity {
        return f64.infinity;
    }
    if is_nan(x) or is_nan(y) {
        return f64.nan;
    }
    let long := if first > second { first } else { second };
    let short := if first > second { second } else { first };
    if short == 0.0 or exponent(long) - exponent(short) > 64 {
        return long;
    }
    let power := exponent(long);
    let long_scaled := scale(long, -power);
    let short_scaled := scale(short, -power);
    let squared := two_product(long_scaled, long_scaled) + two_product(short_scaled, short_scaled);
    return scale(squared.square_root().high, power);
};

/// Exact: what is left of `x` after the whole multiples of `divisor` toward zero, with the sign of `x`.
pub const remainder := fn(x: f64, divisor: f64) -> f64 {
    let dividend := magnitude(x);
    let modulus := magnitude(divisor);
    if not is_finite(x) or is_nan(divisor) or modulus == 0.0 {
        return f64.nan;
    }
    if dividend < modulus {
        return x;
    }
    // Both as an integer times a power of two, the smallest subnormal's at the least.
    let dividend_power := s32_most(exponent(dividend) - MANTISSA_BITS, -1074);
    let modulus_power := s32_most(exponent(modulus) - MANTISSA_BITS, -1074);
    let modulus_whole := convert.exact(u64, scale(modulus, -modulus_power));
    let mut rest := convert.exact(u64, scale(dividend, -dividend_power)) % modulus_whole;
    let mut shift := convert.exact(u32, dividend_power - modulus_power);
    while shift > 0 limit iterations 40 {
        let step: u32 = if shift < 64 { shift } else { 64 };
        rest = convert.exact(u64, (u128.(rest) << step) % modulus_whole);
        shift -= step;
    }
    return copy_sign(scale(convert.exact(f64, rest), modulus_power), x);
};

/// The sine and the cosine of an angle within a quarter turn, before their last rounding.
const sine_reduced := fn(angle: Double) -> Double {
    let square := angle.high * angle.high;
    let rest_sum := angle.high * square * series(square, SINE[..]) + angle.low * (1.0 - 0.5 * square);
    return two_sum(angle.high, rest_sum);
};

const cosine_reduced := fn(angle: Double) -> Double {
    let square := two_product(angle.high, angle.high);
    let one := two_sum(1.0, -0.5 * square.high);
    let rest_sum := square.high * square.high * series(square.high, COSINE[..]);
    return two_sum(one.high, one.low + (rest_sum - 0.5 * square.low - angle.high * angle.low));
};

const Reduced := struct {
    /// Which quarter turn the angle was nearest to, 0 to 3.
    quadrant: u64;
    rest: Double;
};

/// Payne and Hanek's reduction: the angle times `2 / pi` in integers, keeping only the bits of `2 / pi` that decide the
/// quadrant and 126 bits after it. No `f64` lies closer to a multiple of `pi / 2` than 2^-62 of a quarter turn, so at
/// least 64 bits of the rest are always right, whatever the angle's size.
const angle_reduce := fn(angle: f64) -> Reduced
requires angle >= 0.0 and angle < f64.infinity
{
    if angle <= QUARTER_PI {
        return .{ quadrant = 0, rest = .{ high = angle } };
    }
    let mantissa := u128.((convert.bits(angle) & MANTISSA_MASK) | (MANTISSA_MASK + 1));
    let offset := convert.exact(u64, exponent(angle) - MANTISSA_BITS + 62);
    let word := offset / 64;
    let shift := offset % 64;
    let mut window: u64[3] = .{ 0, 0, 0 };
    for index in u64.(0) .. 3 {
        let pair := (u128.(TWO_OVER_PI[word + index]) << 64) | TWO_OVER_PI[word + index + 1];
        window[index] = convert.truncate(u64, (pair << shift) >> 64);
    }

    // The product modulo 2^192, whose top two bits are the quadrant.
    let low := mantissa * window[2];
    let middle := mantissa * window[1] + (low >> 64);
    let top := convert.truncate(u64, mantissa * window[0]) +% convert.truncate(u64, middle >> 64);
    let mut fraction := (u128.(top) << 66) | (u128.(convert.truncate(u64, middle)) << 2);
    fraction |= (low >> 62) & 3;
    let mut quadrant := top >> 62;
    let mut sign: f64 = 1.0;
    if fraction >> 127 == 1 {
        quadrant = (quadrant + 1) % 4;
        fraction = 0 -% fraction;
        sign = -1.0;
    }

    let turn := fraction >> 1;
    let high := convert.round_nearest(f64, turn);
    let low_whole := convert.exact(s128, turn) - convert.exact(s128, high);
    let quarter: Double = .{
        high = sign * high * 0x1p-127,
        low = sign * convert.round_nearest(f64, low_whole) * 0x1p-127,
    };
    return .{ quadrant, rest = quarter * HALF_PI };
};

/// Within 0.79 ULP over the whole range; a zero keeps its sign, and an infinity gives a NaN.
pub const sine := fn(x: f64) -> f64 {
    if not is_finite(x) {
        return f64.nan;
    }
    if magnitude(x) < LINEAR_BELOW {
        return x;
    }
    let reduced := angle_reduce(magnitude(x));
    let value := if reduced.quadrant % 2 == 0 { sine_reduced(reduced.rest) } else { cosine_reduced(reduced.rest) };
    return if (reduced.quadrant >= 2) != (x < 0.0) { -value.high } else { value.high };
};

/// Within 0.77 ULP over the whole range.
pub const cosine := fn(x: f64) -> f64 {
    if not is_finite(x) {
        return f64.nan;
    }
    let reduced := angle_reduce(magnitude(x));
    let value := if reduced.quadrant % 2 == 0 { cosine_reduced(reduced.rest) } else { sine_reduced(reduced.rest) };
    return if reduced.quadrant == 1 or reduced.quadrant == 2 { -value.high } else { value.high };
};

/// Within 0.9 ULP over the whole range; a zero keeps its sign.
pub const tangent := fn(x: f64) -> f64 {
    if not is_finite(x) {
        return f64.nan;
    }
    if magnitude(x) < LINEAR_BELOW {
        return x;
    }
    let reduced := angle_reduce(magnitude(x));
    let opposite := sine_reduced(reduced.rest);
    let adjacent := cosine_reduced(reduced.rest);
    let value := if reduced.quadrant % 2 == 0 { opposite / adjacent } else { -(adjacent / opposite) };
    return if x < 0.0 { -value.high } else { value.high };
};

/// `e^x - 1` for an `x` within half of `ln(2)`.
const exponential_reduced := fn(x: Double) -> Double {
    let square := two_product(x.high, x.high);
    let first := two_sum(x.high, 0.5 * square.high);
    let rest_sum := 0.5 * square.low + x.low + x.high * x.low + square.high * x.high * series(x.high, EXPONENTIAL[..]);
    return two_sum(first.high, first.low + rest_sum);
};

const Exponential := struct {
    /// Between about 0.7 and 1.42, to be scaled by `2^power`.
    value: Double;
    power: s32;
};

const exponential_double := fn(x: Double) -> Exponential
requires magnitude(x.high) < 0x1p20
{
    let power := round_even(x.high * INVERSE_LN_2.high);
    let rest := two_sum(x.high - power * LN_2_COARSE, x.low - power * LN_2_REST);
    return .{ value = Double.{ high = 1.0 } + exponential_reduced(rest), power = convert.exact(s32, power) };
};

/// Within 0.52 ULP, and 0.75 where the result is subnormal.
pub const exponential := fn(x: f64) -> f64 {
    if is_nan(x) {
        return x;
    }
    if x > 710.0 {
        return f64.infinity;
    }
    if x < -746.0 {
        return 0.0;
    }
    let result := exponential_double(.{ high = x });
    return scale(result.value.high, result.power);
};

/// Within 0.52 ULP, and 0.75 where the result is subnormal; exact at a whole `x`.
pub const exponential_2 := fn(x: f64) -> f64 {
    if is_nan(x) {
        return x;
    }
    if x >= 1025.0 {
        return f64.infinity;
    }
    if x < -1076.0 {
        return 0.0;
    }
    let power := round_even(x);
    let value := Double.{ high = 1.0 } + exponential_reduced(Double.{ high = x - power } * LN_2);
    return scale(value.high, convert.exact(s32, power));
};

/// `e^x - 1` within 0.6 ULP, exact in sign and scale where `e^x` itself is nearly 1.
pub const exponential_minus_1 := fn(x: f64) -> f64 {
    if is_nan(x) or magnitude(x) < 0x1p-54 {
        return x;
    }
    if x > 710.0 {
        return f64.infinity;
    }
    if x < -40.0 {
        return -1.0;
    }
    if magnitude(x) < 0.34 {
        return exponential_reduced(.{ high = x }).high;
    }
    let result := exponential_double(.{ high = x });
    if result.power > 64 {
        return scale(result.value.high, result.power);
    }
    return (result.value.scaled(result.power) + Double.{ high = -1.0 }).high;
};

const Logarithm := struct {
    /// The natural logarithm of `x / 2^power`, which lies between the square roots of a half and of two.
    rest: Double;
    power: f64;
};

/// About 64 bits, which a power needs of its base's logarithm.
const logarithm_double := fn(x: f64) -> Logarithm
requires x > 0.0 and x < f64.infinity
{
    let mut power := exponent(x);
    let mut mantissa := scale(x, -power);
    if mantissa > SQUARE_ROOT_2 {
        mantissa *= 0.5;
        power += 1;
    }
    return .{ rest = logarithm_near_1(.{ high = mantissa - 1.0 }), power };
};

/// `ln(1 + beyond_1)`, where that lies between the square roots of a half and of two.
const logarithm_near_1 := fn(beyond_1: Double) -> Double {
    let mut divisor := two_sum(2.0, beyond_1.high);
    divisor.low += beyond_1.low;
    let ratio := beyond_1 / divisor;
    let square := ratio * ratio;
    let rest_sum := ratio.high * square.high * square.high * series(square.high, LOGARITHM[..]);
    let head := Double.{ high = 2.0 * ratio.high, low = 2.0 * ratio.low } + ratio * square * TWO_THIRDS;
    return two_sum(head.high, head.low + rest_sum);
};

const Logarithm.natural := fn(parts: Logarithm) -> Double {
    let coarse: Double = .{ high = parts.power * LN_2_COARSE };
    return coarse + (Double.{ high = parts.power * LN_2_REST } + parts.rest);
};

/// What every logarithm gives where no finite one exists, and `.none` where one does.
const logarithm_edge := fn(x: f64) -> ?f64 {
    if is_nan(x) or x == f64.infinity {
        return x;
    }
    if x == 0.0 {
        return -f64.infinity;
    }
    if x < 0.0 {
        return f64.nan;
    }
    return .none;
};

/// Within 0.51 ULP; minus infinity at zero and a NaN below it, as the other logarithms.
pub const logarithm := fn(x: f64) -> f64 {
    if let .some(edge) := logarithm_edge(x) {
        return edge;
    }
    return logarithm_double(x).natural().high;
};

/// `ln(1 + x)` within 0.51 ULP, where `1 + x` itself would lose most of a small `x`. A zero keeps its sign; minus
/// infinity at -1 and a NaN below it.
pub const logarithm_plus_1 := fn(x: f64) -> f64 {
    if magnitude(x) < 0x1p-54 {
        return x;
    }
    if let .some(edge) := logarithm_edge(1.0 + x) {
        return edge;
    }
    let sum := two_sum(1.0, x);
    let mut power := exponent(sum.high);
    if scale(sum.high, -power) > SQUARE_ROOT_2 {
        power += 1;
    }
    let mantissa := sum.scaled(-power);
    let rest := logarithm_near_1(two_sum(mantissa.high - 1.0, mantissa.low));
    return Logarithm.{ rest, power }.natural().high;
};

/// Within 0.51 ULP; exact at a power of two.
pub const logarithm_2 := fn(x: f64) -> f64 {
    if let .some(edge) := logarithm_edge(x) {
        return edge;
    }
    let result := logarithm_double(x);
    return (Double.{ high = result.power } + result.rest * INVERSE_LN_2).high;
};

/// Within 0.51 ULP; exact at a power of ten that an `f64` holds.
pub const logarithm_10 := fn(x: f64) -> f64 {
    if let .some(edge) := logarithm_edge(x) {
        return edge;
    }
    return (logarithm_double(x).natural() * INVERSE_LN_10).high;
};

/// Within 1 ULP: the logarithm carries about 64 bits and is multiplied by up to 709. The edges are IEEE 754's `pow`:
/// `1` to any power and anything to the power 0 are 1, even a NaN, and a negative base has a real power only at a
/// whole exponent.
pub const to_power := fn(base: f64, exponent_wanted: f64) -> f64 {
    if base == 1.0 or exponent_wanted == 0.0 {
        return 1.0;
    }
    if is_nan(base) or is_nan(exponent_wanted) {
        return f64.nan;
    }
    let size := magnitude(base);
    let exponent_size := magnitude(exponent_wanted);
    let is_growing := exponent_wanted > 0.0;
    if exponent_size == f64.infinity {
        if size == 1.0 {
            return 1.0;
        }
        return if (size > 1.0) == is_growing { f64.infinity } else { 0.0 };
    }

    // Every f64 from 2^53 on is even.
    let is_whole := truncate(exponent_wanted) == exponent_wanted;
    let is_odd := is_whole and exponent_size < 0x1p53 and convert.exact(u64, exponent_size) % 2 == 1;
    let sign: f64 = if is_odd and is_negative(base) { -1.0 } else { 1.0 };
    if size == 0.0 or size == f64.infinity {
        return if (size == 0.0) == is_growing { sign * 0.0 } else { sign * f64.infinity };
    }
    if base < 0.0 and not is_whole {
        return f64.nan;
    }

    let base_logarithm := logarithm_double(size).natural();
    let estimate := exponent_wanted * base_logarithm.high;
    if estimate > 710.0 {
        return sign * f64.infinity;
    }
    if estimate < -746.0 {
        return sign * 0.0;
    }
    let product := two_product(exponent_wanted, base_logarithm.high);
    let result := exponential_double(
        .{ high = product.high, low = product.low + exponent_wanted * base_logarithm.low },
    );
    return sign * scale(result.value.high, result.power);
};

/// The angle of a point in the first half quadrant, `0 <= y <= x`, both near 1 in scale.
const arctangent_reduced := fn(y: Double, x: Double) -> Double {
    let step := convert.truncate(u32, y.high / x.high * 8.0 + 0.5);
    let near: Double = .{ high = convert.exact(f64, step) * 0.125 };
    let ratio := (y - x * near) / (x + y * near);
    let square := ratio.high * ratio.high;
    let angle := ARCTANGENTS[step] + ratio;
    return two_sum(angle.high, angle.low + ratio.high * square * series(square, ARCTANGENT[..]));
};

/// The angle of a point in the upper half plane, `y >= 0`, the larger coordinate near 1 in scale.
const arctangent_upper := fn(y: Double, x: Double) -> f64 {
    let across := if x.high < 0.0 { -x } else { x };
    let angle := if y.high > across.high {
        HALF_PI - arctangent_reduced(across, y)
    } else {
        arctangent_reduced(y, across)
    };
    return if x.high < 0.0 { (PI - angle).high } else { angle.high };
};

/// The angle of the point `(x, y)` in [-pi, pi], within 0.51 ULP. The edges are IEEE 754's `atan2`: the sign of `y` is
/// the result's, and a zero or an infinity in both gives the angle its signs point along.
pub const arctangent_2 := fn(y: f64, x: f64) -> f64 {
    if is_nan(x) or is_nan(y) {
        return f64.nan;
    }
    let up := magnitude(y);
    let across := magnitude(x);
    let is_left := is_negative(x);
    if up == f64.infinity and across == f64.infinity {
        return copy_sign(if is_left { 3.0 * QUARTER_PI } else { QUARTER_PI }, y);
    }
    if up == 0.0 or across == f64.infinity {
        return copy_sign(if is_left { PI.high } else { 0.0 }, y);
    }
    if across == 0.0 or up == f64.infinity {
        return copy_sign(HALF_PI.high, y);
    }

    let up_power := exponent(up);
    let across_power := exponent(across);
    if up_power - across_power > 64 {
        return copy_sign(HALF_PI.high, y);
    }
    if across_power - up_power > 64 {
        return copy_sign(if is_left { PI.high } else { up / across }, y);
    }
    let shift := -s32_most(up_power, across_power);
    return copy_sign(arctangent_upper(.{ high = scale(up, shift) }, .{ high = scale(x, shift) }), y);
};

/// Within 0.51 ULP; a zero keeps its sign.
pub const arctangent := fn(x: f64) -> f64 {
    return arctangent_2(x, 1.0);
};

/// Within 0.51 ULP; a NaN outside [-1, 1].
pub const arcsine := fn(x: f64) -> f64 {
    if not (magnitude(x) <= 1.0) {
        return f64.nan;
    }
    if magnitude(x) < LINEAR_BELOW {
        return x;
    }
    return copy_sign(arctangent_upper(.{ high = magnitude(x) }, leg_of_unit(x)), x);
};

/// Within 0.51 ULP; a NaN outside [-1, 1].
pub const arccosine := fn(x: f64) -> f64 {
    if not (magnitude(x) <= 1.0) {
        return f64.nan;
    }
    return arctangent_upper(leg_of_unit(x), .{ high = x });
};

/// The other leg of a right triangle whose hypotenuse is 1.
const leg_of_unit := fn(leg: f64) -> Double {
    return (Double.{ high = 1.0 } - two_product(leg, leg)).square_root();
};

/// The hyperbolic sine of an `x` in [0, 1], by its series, since the two exponentials cancel there.
const sine_hyperbolic_near_0 := fn(x: f64) -> Double {
    let square := two_product(x, x);
    let first: Double = .{ high = x };
    let sum := first + first * square * ONE_SIXTH;
    let rest_sum := x * square.high * square.high * series(square.high, SINE_HYPERBOLIC[..]);
    return two_sum(sum.high, sum.low + rest_sum);
};

/// The hyperbolic sine and cosine of an `x` from 0 to 711, in this order.
const hyperbolic_double := fn(x: f64) -> (Double, Double) {
    let grown := exponential_double(.{ high = x });
    let shrunk := (Double.{ high = 1.0 } / grown.value).scaled(-2 * grown.power);
    let half := grown.power - 1;
    return ((grown.value - shrunk).scaled(half), (grown.value + shrunk).scaled(half));
};

/// Within 0.55 ULP; a zero keeps its sign.
pub const sine_hyperbolic := fn(x: f64) -> f64 {
    let size := magnitude(x);
    if is_nan(x) or size < LINEAR_BELOW {
        return x;
    }
    if size < 1.0 {
        return copy_sign(sine_hyperbolic_near_0(size).high, x);
    }
    if size > 711.0 {
        return copy_sign(f64.infinity, x);
    }
    let (rise, _) := hyperbolic_double(size);
    return copy_sign(rise.high, x);
};

/// Within 0.53 ULP.
pub const cosine_hyperbolic := fn(x: f64) -> f64 {
    if is_nan(x) {
        return x;
    }
    if magnitude(x) > 711.0 {
        return f64.infinity;
    }
    let (_, run) := hyperbolic_double(magnitude(x));
    return run.high;
};

/// Within 0.57 ULP; a zero keeps its sign.
pub const tangent_hyperbolic := fn(x: f64) -> f64 {
    let size := magnitude(x);
    if is_nan(x) or size < LINEAR_BELOW {
        return x;
    }
    if size > 22.0 {
        return copy_sign(1.0, x);
    }
    let (rise_far, run) := hyperbolic_double(size);
    let rise := if size < 1.0 { sine_hyperbolic_near_0(size) } else { rise_far };
    return copy_sign((rise / run).high, x);
};

/// The same direction in [-pi, pi), within 1 ULP of the larger of the result and 1 however many turns the angle has.
pub const angle_wrap := fn(angle: f64) -> f64
requires is_finite(angle)
{
    if angle >= -PI.high and angle < PI.high {
        return angle;
    }
    let reduced := angle_reduce(magnitude(angle));
    // The quarter turns nearest to it, as few as lead there from zero.
    let quarters: f64 = switch reduced.quadrant {
        case 0: { 0.0 };
        case 1: { 1.0 };
        case 2: { if reduced.rest.high < 0.0 { 2.0 } else { -2.0 } };
        case _: { -1.0 };
    };
    let size := (HALF_PI * .{ high = quarters } + reduced.rest).high;
    let wrapped := if angle < 0.0 { -size } else { size };
    // What rounds to pi is the other end of the same direction.
    return if wrapped >= PI.high { -PI.high } else { wrapped };
};

/// The natural logarithm of the gamma function, by Stirling's series from 15 on. Up to 500 the error is below 2e-14,
/// or 2e-14 of the result where that is above 1; near its zeros at 1 and 2 only the absolute bound holds.
pub const logarithm_gamma := fn(x: f64) -> f64
requires x > 0.0
{
    if x == f64.infinity {
        return x;
    }
    let mut shifted := x;
    let mut product: f64 = 1.0;
    while shifted < 15.0 limit iterations 16 {
        product *= shifted;
        shifted += 1.0;
    }
    let inverse := 1.0 / shifted;
    let rest_sum := inverse * series(inverse * inverse, STIRLING[..]);
    return (shifted - 0.5) * logarithm(shifted) - shifted + HALF_LN_TAU + rest_sum - logarithm(product);
};

/// Toward zero. Exact, as every rounding to a whole number here; a zero, an infinity and a NaN come back as they are,
/// and a result of zero has the sign of `x`.
pub const truncate := fn(x: f64) -> f64 {
    if not (magnitude(x) < MANTISSA_UNIT) {
        return x;
    }
    return copy_sign(convert.exact(f64, convert.truncate(u64, magnitude(x))), x);
};

pub const floor := fn(x: f64) -> f64 {
    let whole := truncate(x);
    return if whole > x { whole - 1.0 } else { whole };
};

pub const ceil := fn(x: f64) -> f64 {
    let whole := truncate(x);
    return if whole < x { whole + 1.0 } else { whole };
};

/// To the nearest, a half away from zero.
pub const round := fn(x: f64) -> f64 {
    let whole := truncate(x);
    return if magnitude(x - whole) >= 0.5 { whole + copy_sign(1.0, x) } else { whole };
};

/// To the nearest, a half to the even neighbour.
pub const round_even := fn(x: f64) -> f64 {
    let size := magnitude(x);
    if not (size < MANTISSA_UNIT) {
        return x;
    }
    return copy_sign((size + MANTISSA_UNIT) - MANTISSA_UNIT, x);
};
