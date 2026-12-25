//! What a scalar operation gives over the bits of its operands, as COMPILER_SPEC's opcode table says: exact integers,
//! IEEE 754 floats rounded to nearest even with subnormals kept, R-042, and the conversions between them.
//!
//! Rust fixes the results of a float's operators and casts on every host but for a NaN's bits, so each new NaN is
//! written as the canonical quiet one. Only a fused multiply-add would reach the host's `libm`, so it is computed here.

use super::Opcode;
use crate::lang::{Integer, Scalar, TrapKind};

/// The bits of a scalar's width.
pub(super) fn mask(scalar: Scalar) -> u128 {
    u128::MAX >> (128 - scalar.bits())
}

/// The value of a signed scalar's bits.
fn signed(scalar: Scalar, bits: u128) -> i128 {
    let unused = 128 - scalar.bits();
    (bits << unused) as i128 >> unused
}

/// A scalar operation, a call of its own: inlined it would take registers from every other instruction of the loop,
/// which runs the operations of two integers itself through `integer_operate`. `first` is what a `MultiplyAdd` adds,
/// and a conversion, a negation or a `BitNot` has `left` alone.
#[inline(never)]
pub(super) fn operate(
    opcode: Opcode,
    scalar: Scalar,
    target: Scalar,
    [first, left, right]: [u128; 3],
) -> Result<u128, TrapKind> {
    match opcode {
        Opcode::Convert => convert(scalar, target, left),
        Opcode::ConvertWrap => Ok(widened(scalar, left) & mask(target)),
        Opcode::ConvertRound => convert_float(scalar, target, left, f64::round_ties_even),
        Opcode::ConvertTruncate => convert_float(scalar, target, left, f64::trunc),
        Opcode::ConvertSaturate => Ok(convert_saturate(scalar, target, left)),
        // Two's complement: the low bits of a sum, a difference and a product are the same for both signs.
        Opcode::AddWrap => Ok(left.wrapping_add(right) & mask(scalar)),
        Opcode::SubtractWrap => Ok(left.wrapping_sub(right) & mask(scalar)),
        Opcode::MultiplyWrap => Ok(left.wrapping_mul(right) & mask(scalar)),
        Opcode::BitNot => Ok(!left & mask(scalar)),
        _ => match scalar {
            Scalar::F32 => Ok(float_operate(opcode, &SINGLE, [first, left, right])),
            Scalar::F64 => Ok(float_operate(opcode, &DOUBLE, [first, left, right])),
            _ => integer_operate(opcode, scalar, left, right),
        },
    }
}

// --------------------------------------------------------------------------------------------------------- integers

/// An operation of two integers, exact or its trap. Inlined since most instructions of a program are one.
#[inline(always)]
pub(super) fn integer_operate(opcode: Opcode, scalar: Scalar, left: u128, right: u128) -> Result<u128, TrapKind> {
    let bits = match opcode {
        Opcode::BitAnd => left & right,
        Opcode::BitOr => left | right,
        Opcode::BitXor => left ^ right,
        // Equal values have equal bits.
        Opcode::Equal => u128::from(left == right),
        Opcode::NotEqual => u128::from(left != right),
        // A count is unsigned whatever it shifts.
        Opcode::ShiftLeft | Opcode::ShiftRight => return shift(opcode, scalar, left, right),
        _ if scalar.is_signed() => return signed_operate(opcode, scalar, left, right),
        Opcode::Less => u128::from(left < right),
        Opcode::LessOrEqual => u128::from(left <= right),
        Opcode::Greater => u128::from(left > right),
        Opcode::GreaterOrEqual => u128::from(left >= right),
        _ if scalar.bits() <= u64::BITS => return short_unsigned_operate(opcode, scalar, left as u64, right as u64),
        Opcode::Add => left.checked_add(right).ok_or(TrapKind::Overflow)?,
        Opcode::Subtract => left.checked_sub(right).ok_or(TrapKind::Overflow)?,
        Opcode::Multiply => left.checked_mul(right).ok_or(TrapKind::Overflow)?,
        Opcode::Divide => left.checked_div(right).ok_or(TrapKind::Division)?,
        Opcode::Remainder => left.checked_rem(right).ok_or(TrapKind::Division)?,
        _ => panic!("{opcode:?} takes no two integers"),
    };
    Ok(bits)
}

/// The arithmetic of an unsigned scalar of at most 64 bits.
#[inline(always)]
fn short_unsigned_operate(opcode: Opcode, scalar: Scalar, left: u64, right: u64) -> Result<u128, TrapKind> {
    let exact = match opcode {
        Opcode::Add => left.checked_add(right),
        Opcode::Subtract => left.checked_sub(right),
        Opcode::Multiply => left.checked_mul(right),
        Opcode::Divide => return left.checked_div(right).map(u128::from).ok_or(TrapKind::Division),
        Opcode::Remainder => return left.checked_rem(right).map(u128::from).ok_or(TrapKind::Division),
        _ => panic!("{opcode:?} takes no two integers"),
    };
    let largest = u64::MAX >> (u64::BITS - scalar.bits());
    exact.filter(|&bits| bits <= largest).map(u128::from).ok_or(TrapKind::Overflow)
}

/// The operations of `integer_operate` that read the sign of a signed scalar.
fn signed_operate(opcode: Opcode, scalar: Scalar, left: u128, right: u128) -> Result<u128, TrapKind> {
    macro_rules! operate_at {
        ($signed:ident, $unsigned:ident) => {{
            let unused = $signed::BITS - scalar.bits();
            let left = ((left as $unsigned) << unused) as $signed >> unused;
            let right = ((right as $unsigned) << unused) as $signed >> unused;
            let exact = match opcode {
                Opcode::Less => return Ok(u128::from(left < right)),
                Opcode::LessOrEqual => return Ok(u128::from(left <= right)),
                Opcode::Greater => return Ok(u128::from(left > right)),
                Opcode::GreaterOrEqual => return Ok(u128::from(left >= right)),
                Opcode::Add => left.checked_add(right),
                Opcode::Subtract => left.checked_sub(right),
                Opcode::Multiply => left.checked_mul(right),
                Opcode::Divide | Opcode::Remainder if right == 0 => return Err(TrapKind::Division),
                Opcode::Divide => left.checked_div(right),
                // The minimum over -1 traps in both, though its remainder is zero.
                Opcode::Remainder if right == -1 && left == $signed::MIN >> unused => None,
                Opcode::Remainder => left.checked_rem(right),
                _ => panic!("{opcode:?} takes no two integers"),
            };
            let exact = exact.ok_or(TrapKind::Overflow)?;
            let is_held = (exact << unused) >> unused == exact;
            if is_held { Ok(exact as u128 & mask(scalar)) } else { Err(TrapKind::Overflow) }
        }};
    }
    if scalar.bits() <= u64::BITS { operate_at!(i64, u64) } else { operate_at!(i128, u128) }
}

/// A value shifted by a count, a `shift` trap on one at or past the value's width, R-116. The count is unsigned and may
/// be wider than the value, so it is compared whole, never as a `scalar`.
fn shift(opcode: Opcode, scalar: Scalar, value: u128, count: u128) -> Result<u128, TrapKind> {
    if count >= u128::from(scalar.bits()) {
        return Err(TrapKind::Shift);
    }
    let count = count as u32;
    let shifted = match opcode {
        Opcode::ShiftLeft => value << count,
        Opcode::ShiftRight if scalar.is_signed() => (signed(scalar, value) >> count) as u128,
        Opcode::ShiftRight => value >> count,
        _ => panic!("{opcode:?} is no shift"),
    };
    Ok(shifted & mask(scalar))
}

/// A scalar's bits at 128, a signed one's sign extended.
fn widened(scalar: Scalar, bits: u128) -> u128 {
    if scalar.is_signed() { signed(scalar, bits) as u128 } else { bits }
}

/// An integer scalar's value.
fn integer_read(scalar: Scalar, bits: u128) -> Integer {
    if scalar.is_signed() && signed(scalar, bits) < 0 {
        return Integer::negative(signed(scalar, bits).unsigned_abs());
    }
    Integer::positive(bits)
}

/// The largest magnitude an integer type holds of a sign.
fn magnitude_max(scalar: Scalar, negative: bool) -> u128 {
    if scalar.is_signed() {
        return (mask(scalar) >> 1) + u128::from(negative);
    }
    if negative { 0 } else { mask(scalar) }
}

/// The bits of an integer whose magnitude the type holds.
fn integer_bits(scalar: Scalar, integer: Integer) -> u128 {
    if integer.negative { integer.magnitude.wrapping_neg() & mask(scalar) } else { integer.magnitude }
}

/// The bits of an integer, an `overflow` trap when the type does not hold it.
fn integer_write(scalar: Scalar, integer: Integer) -> Result<u128, TrapKind> {
    if integer.magnitude > magnitude_max(scalar, integer.negative) {
        return Err(TrapKind::Overflow);
    }
    Ok(integer_bits(scalar, integer))
}

/// An index of a lane or a column as a `u64` below `count`, a `bounds` trap when it is none, R-045.
pub(super) fn lane_index(scalar: Scalar, bits: u128, count: u128) -> Result<u128, TrapKind> {
    let index = integer_read(scalar, bits);
    if index.negative || index.magnitude >= count { Err(TrapKind::Bounds) } else { Ok(index.magnitude) }
}

// ----------------------------------------------------------------------------------------------------- conversions

/// The first power of two past every `u128`, 2^128.
const PAST_U128: f64 = f64::from_bits(0x47f0_0000_0000_0000);

/// `convert`: the value itself as another type, an `overflow` trap when the type does not hold it. A float's `-0.0` is
/// the integer 0, and a NaN any float type's, never an integer.
fn convert(from: Scalar, to: Scalar, bits: u128) -> Result<u128, TrapKind> {
    if from.is_float() {
        return float_convert(from, to, bits);
    }
    let integer = integer_read(from, bits);
    if !to.is_float() {
        return integer_write(to, integer);
    }
    let digits = integer.magnitude.checked_ilog2().map_or(0, |top| top + 1 - integer.magnitude.trailing_zeros());
    if digits > format_of(to).precision { Err(TrapKind::Overflow) } else { Ok(integer_round(from, to, bits)) }
}

/// `convert` of a float.
fn float_convert(from: Scalar, to: Scalar, bits: u128) -> Result<u128, TrapKind> {
    let value = float_read(from, bits);
    if !to.is_float() {
        return if value.fract() != 0.0 { Err(TrapKind::Overflow) } else { convert_float(from, to, bits, f64::trunc) };
    }
    let written = float_write(to, value);
    let is_kept = value.is_nan() || float_read(to, written) == value;
    if is_kept { Ok(written) } else { Err(TrapKind::Overflow) }
}

/// `convert_round` and `convert_truncate`: a float to an integer by `round`, an `overflow` trap on what the type does
/// not hold, and any number to a float by its nearest.
fn convert_float(from: Scalar, to: Scalar, bits: u128, round: fn(f64) -> f64) -> Result<u128, TrapKind> {
    if !from.is_float() {
        return Ok(integer_round(from, to, bits));
    }
    let value = float_read(from, bits);
    if to.is_float() {
        return Ok(float_write(to, value));
    }
    let whole = round(value);
    if !whole.is_finite() || whole.abs() >= PAST_U128 {
        return Err(TrapKind::Overflow);
    }
    integer_write(to, float_whole(whole))
}

/// `convert_saturate`: toward zero and clamped to the type's range, a NaN as zero.
fn convert_saturate(from: Scalar, to: Scalar, bits: u128) -> u128 {
    let integer = if from.is_float() { float_whole(float_read(from, bits)) } else { integer_read(from, bits) };
    let magnitude = integer.magnitude.min(magnitude_max(to, integer.negative));
    integer_bits(to, Integer { magnitude, ..integer })
}

/// A float toward zero, its magnitude at most `u128`'s largest and a NaN as zero, both as Rust casts them.
fn float_whole(value: f64) -> Integer {
    let magnitude = value.abs() as u128;
    if value < 0.0 { Integer::negative(magnitude) } else { Integer::positive(magnitude) }
}

/// An integer as the nearest float, ties to even, a `u128` past `f32`'s range as its infinity.
fn integer_round(from: Scalar, to: Scalar, bits: u128) -> u128 {
    let (value, is_signed) = (widened(from, bits), from.is_signed());
    match (to, is_signed) {
        (Scalar::F32, false) => u128::from((value as f32).to_bits()),
        (Scalar::F32, true) => u128::from((value as i128 as f32).to_bits()),
        (Scalar::F64, false) => u128::from((value as f64).to_bits()),
        (Scalar::F64, true) => u128::from((value as i128 as f64).to_bits()),
        _ => panic!("{to} is no float"),
    }
}

// ----------------------------------------------------------------------------------------------------------- floats

/// An IEEE 754 binary format.
struct Format {
    scalar: Scalar,
    /// The significant bits, the one a normal number leaves out among them.
    precision: u32,
    /// The power of two of the smallest subnormal's one bit.
    exponent_min: i32,
    infinity: u128,
}

const SINGLE: Format = Format { scalar: Scalar::F32, precision: 24, exponent_min: -149, infinity: 0x7f80_0000 };
const DOUBLE: Format =
    Format { scalar: Scalar::F64, precision: 53, exponent_min: -1074, infinity: 0x7ff0_0000_0000_0000 };

fn format_of(scalar: Scalar) -> &'static Format {
    match scalar {
        Scalar::F32 => &SINGLE,
        Scalar::F64 => &DOUBLE,
        _ => panic!("{scalar} is no float"),
    }
}

/// A float's value, which an `f64` holds exactly.
fn float_read(scalar: Scalar, bits: u128) -> f64 {
    if scalar == Scalar::F32 { f64::from(f32::from_bits(bits as u32)) } else { f64::from_bits(bits as u64) }
}

/// The nearest float of the type, ties to even, a NaN as the canonical quiet one.
fn float_write(scalar: Scalar, value: f64) -> u128 {
    let bits = if scalar == Scalar::F32 { u128::from((value as f32).to_bits()) } else { u128::from(value.to_bits()) };
    canonical(format_of(scalar), bits)
}

/// The bits, those of any NaN replaced by the canonical quiet NaN with a clear sign, R-042.
fn canonical(format: &Format, bits: u128) -> u128 {
    let is_nan = bits & (mask(format.scalar) >> 1) > format.infinity;
    if is_nan { format.infinity | 1 << (format.precision - 2) } else { bits }
}

/// The bits of a float, or the canonical NaN's, R-289.
pub(super) fn float_canonical(scalar: Scalar, bits: u128) -> u128 {
    canonical(format_of(scalar), bits)
}

/// The answer of a comparison of floats, all three false beside a NaN, `None` for any other operation.
fn compared(opcode: Opcode, equal: bool, less: bool, greater: bool) -> Option<bool> {
    match opcode {
        Opcode::Equal => Some(equal),
        Opcode::NotEqual => Some(!equal),
        Opcode::Less => Some(less),
        Opcode::LessOrEqual => Some(less || equal),
        Opcode::Greater => Some(greater),
        Opcode::GreaterOrEqual => Some(greater || equal),
        _ => None,
    }
}

fn float_operate(opcode: Opcode, format: &Format, [first, left, right]: [u128; 3]) -> u128 {
    macro_rules! of {
        ($float:ident, $bits:ident) => {{
            let (x, y) = ($float::from_bits(left as $bits), $float::from_bits(right as $bits));
            if let Some(answer) = compared(opcode, x == y, x < y, x > y) {
                return u128::from(answer);
            }
            let value = match opcode {
                Opcode::Add => x + y,
                Opcode::Subtract => x - y,
                Opcode::Multiply => x * y,
                Opcode::Divide => x / y,
                Opcode::Negate => -x,
                Opcode::MultiplyAdd => return multiply_add(format, left, right, first),
                _ => panic!("{opcode:?} takes no two floats"),
            };
            canonical(format, u128::from(value.to_bits()))
        }};
    }
    if format.scalar == Scalar::F32 { of!(f32, u32) } else { of!(f64, u64) }
}

/// A finite number: `digits` times two to the power of `exponent`, negated when `negative`.
#[derive(Clone, Copy)]
struct Number {
    negative: bool,
    digits: u128,
    exponent: i32,
}

impl Number {
    /// The value of a finite float.
    fn read(format: &Format, bits: u128) -> Self {
        let stored = format.precision - 1;
        let biased = bits >> stored & (format.infinity >> stored);
        let fraction = bits & ((1 << stored) - 1);
        let negative = bits >> (format.scalar.bits() - 1) == 1;
        if biased == 0 {
            return Self { negative, digits: fraction, exponent: format.exponent_min };
        }
        Self { negative, digits: fraction | 1 << stored, exponent: format.exponent_min + biased as i32 - 1 }
    }

    /// The same number, not zero, with its top digit at `TOP_BIT`.
    fn raised(self) -> Self {
        let shift = self.digits.leading_zeros() - (u128::BITS - 1 - TOP_BIT);
        Self { digits: self.digits << shift, exponent: self.exponent - shift as i32, ..self }
    }
}

/// Where the top bit of both terms of a sum is put: their carry still fits, and a product's 106 bits leave zeros below
/// for the bits an alignment shifts out to be kept as one.
const TOP_BIT: u32 = 126;

/// `left * right + added`, rounded once.
fn multiply_add(format: &Format, left: u128, right: u128, added: u128) -> u128 {
    let is_finite = |bits: u128| bits & format.infinity != format.infinity;
    let magnitude_bits = mask(format.scalar) >> 1;
    let is_exact_zero = left & magnitude_bits == 0 || right & magnitude_bits == 0;
    if !is_finite(left) || !is_finite(right) || is_exact_zero {
        let product = float_operate(Opcode::Multiply, format, [0, left, right]);
        return float_operate(Opcode::Add, format, [0, product, added]);
    }
    if !is_finite(added) {
        return canonical(format, added);
    }
    let left = Number::read(format, left);
    let right = Number::read(format, right);
    let product = Number {
        negative: left.negative != right.negative,
        digits: left.digits * right.digits,
        exponent: left.exponent + right.exponent,
    };
    let added = Number::read(format, added);
    if added.digits == 0 {
        return rounded(format, product);
    }
    let product = product.raised();
    let added = added.raised();
    let is_product_larger = (product.exponent, product.digits) >= (added.exponent, added.digits);
    let larger = if is_product_larger { product } else { added };
    let smaller = if is_product_larger { added } else { product };
    let distance = (larger.exponent - smaller.exponent) as u32;
    let kept = smaller.digits.checked_shr(distance).unwrap_or(0);
    let is_lossy = kept.checked_shl(distance) != Some(smaller.digits);
    let smaller_digits = kept | u128::from(is_lossy);
    if larger.negative == smaller.negative {
        return rounded(format, Number { digits: larger.digits + smaller_digits, ..larger });
    }
    // Two equal terms of opposite signs are a zero with a clear sign.
    if larger.digits == smaller_digits {
        return 0;
    }
    rounded(format, Number { digits: larger.digits - smaller_digits, ..larger })
}

/// The nearest float to a number that is not zero, ties to even.
fn rounded(format: &Format, number: Number) -> u128 {
    let top = number.exponent + number.digits.ilog2() as i32;
    let lowest = (top + 1 - format.precision as i32).max(format.exponent_min);
    let shift = lowest - number.exponent;
    let magnitude =
        if shift <= 0 { number.digits << -shift } else { digits_round(number.digits, shift.unsigned_abs()) };
    // A carry into the next power of two raises the exponent by itself, and so does the one that makes a normal number.
    let implied = 1 << (format.precision - 1);
    let bits = if magnitude < implied {
        magnitude
    } else {
        ((lowest - format.exponent_min + 1) as u128) * implied + (magnitude - implied)
    };
    let sign = u128::from(number.negative) << (format.scalar.bits() - 1);
    sign | bits.min(format.infinity)
}

/// The digits over two to the power of `shift`, which is not zero, to the nearest integer, ties to even.
fn digits_round(digits: u128, shift: u32) -> u128 {
    // Past every digit the value is below half of the lowest bit.
    if shift >= u128::BITS {
        return 0;
    }
    let whole = digits >> shift;
    let remainder = digits & ((1 << shift) - 1);
    let half = 1 << (shift - 1);
    let is_raised = remainder > half || remainder == half && whole & 1 == 1;
    whole + u128::from(is_raised)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shift_left(scalar: Scalar, value: u128, count: u128) -> Result<u128, TrapKind> {
        operate(Opcode::ShiftLeft, scalar, scalar, [0, value, count])
    }

    fn shift_right(scalar: Scalar, value: u128, count: u128) -> Result<u128, TrapKind> {
        operate(Opcode::ShiftRight, scalar, scalar, [0, value, count])
    }

    /// The bits a register holds of a signed value.
    fn bits_of(scalar: Scalar, value: i128) -> u128 {
        value as u128 & mask(scalar)
    }

    /// The exact result of an operation, `None` where it has none, and a comparison's answer as 0 or 1.
    fn exact(opcode: Opcode, left: i128, right: i128) -> Option<i128> {
        match opcode {
            Opcode::Add => Some(left + right),
            Opcode::Subtract => Some(left - right),
            Opcode::Multiply => left.checked_mul(right),
            Opcode::Divide => Some(left / right),
            Opcode::Remainder => Some(left % right),
            Opcode::BitAnd => Some(left & right),
            Opcode::BitOr => Some(left | right),
            Opcode::BitXor => Some(left ^ right),
            Opcode::Equal => Some(i128::from(left == right)),
            Opcode::NotEqual => Some(i128::from(left != right)),
            Opcode::Less => Some(i128::from(left < right)),
            Opcode::LessOrEqual => Some(i128::from(left <= right)),
            Opcode::Greater => Some(i128::from(left > right)),
            Opcode::GreaterOrEqual => Some(i128::from(left >= right)),
            _ => panic!("{opcode:?} is not modelled"),
        }
    }

    #[test]
    fn an_operation_of_integers_is_exact_or_traps() {
        const OPCODES: [Opcode; 14] = [
            Opcode::Add,
            Opcode::Subtract,
            Opcode::Multiply,
            Opcode::Divide,
            Opcode::Remainder,
            Opcode::BitAnd,
            Opcode::BitOr,
            Opcode::BitXor,
            Opcode::Equal,
            Opcode::NotEqual,
            Opcode::Less,
            Opcode::LessOrEqual,
            Opcode::Greater,
            Opcode::GreaterOrEqual,
        ];
        for &scalar in Scalar::INTEGERS.iter().filter(|scalar| scalar.bits() <= 64) {
            let shifted_one = |shift: u32| 1i128 << shift;
            let (minimum, maximum) = match scalar.is_signed() {
                true => (-shifted_one(scalar.bits() - 1), shifted_one(scalar.bits() - 1) - 1),
                false => (0, shifted_one(scalar.bits()) - 1),
            };
            let half = shifted_one(scalar.bits() / 2);
            let values: Vec<i128> = match scalar.bits() {
                8 => (minimum..=maximum).collect(),
                _ => [minimum, minimum + 1, -half, -2, -1, 0, 1, 2, 3, half - 1, half, maximum - 1, maximum]
                    .into_iter()
                    .filter(|&value| value >= minimum)
                    .collect(),
            };
            for (&left, &right) in values.iter().flat_map(|left| values.iter().map(move |right| (left, right))) {
                for opcode in OPCODES {
                    let is_division = matches!(opcode, Opcode::Divide | Opcode::Remainder);
                    let given = integer_operate(opcode, scalar, bits_of(scalar, left), bits_of(scalar, right));
                    let expected = if is_division && right == 0 {
                        Err(TrapKind::Division)
                    } else if is_division && scalar.is_signed() && right == -1 && left == minimum {
                        Err(TrapKind::Overflow)
                    } else {
                        let held = exact(opcode, left, right).filter(|value| (minimum..=maximum).contains(value));
                        held.map(|value| bits_of(scalar, value)).ok_or(TrapKind::Overflow)
                    };
                    assert_eq!(given, expected, "{left} {opcode:?} {right} of {scalar}");
                }
            }
        }
        // Past 64 bits a result may leave the 128 that hold it.
        let largest = u128::MAX;
        assert_eq!(integer_operate(Opcode::Add, Scalar::U128, largest, 1), Err(TrapKind::Overflow));
        assert_eq!(integer_operate(Opcode::Multiply, Scalar::U128, largest, 1), Ok(largest));
        let minimum = bits_of(Scalar::S128, i128::MIN);
        assert_eq!(integer_operate(Opcode::Divide, Scalar::S128, minimum, largest), Err(TrapKind::Overflow));
        assert_eq!(integer_operate(Opcode::Remainder, Scalar::S128, minimum, largest), Err(TrapKind::Overflow));
        assert_eq!(integer_operate(Opcode::Less, Scalar::S128, minimum, 0), Ok(1));
    }

    #[test]
    fn r116_a_left_shift_discards_the_bits_shifted_out() {
        assert_eq!(shift_left(Scalar::U8, 129, 1), Ok(2));
        assert_eq!(shift_left(Scalar::U8, 0xff, 7), Ok(0x80));
        assert_eq!(shift_left(Scalar::U32, 0xffff_ffff, 31), Ok(0x8000_0000));
        assert_eq!(shift_left(Scalar::U128, u128::MAX, 127), Ok(1 << 127));
        assert_eq!(shift_left(Scalar::S8, 0x40, 1), Ok(bits_of(Scalar::S8, -128)), "the sign bit is no overflow");
        assert_eq!(shift_left(Scalar::S8, bits_of(Scalar::S8, -127), 1), Ok(2));
    }

    #[test]
    fn r116_a_right_shift_keeps_the_sign_of_a_signed_value_alone() {
        assert_eq!(shift_right(Scalar::U8, 0x80, 7), Ok(1));
        assert_eq!(shift_right(Scalar::U128, u128::MAX, 127), Ok(1));
        assert_eq!(shift_right(Scalar::U128, 1 << 100, 99), Ok(2));
        for scalar in [Scalar::S8, Scalar::S128] {
            let minimum = 1 << (scalar.bits() - 1);
            let count_max = u128::from(scalar.bits() - 1);
            assert_eq!(shift_right(scalar, bits_of(scalar, -7), 1), Ok(bits_of(scalar, -4)), "{scalar} rounds down");
            assert_eq!(shift_right(scalar, minimum, count_max), Ok(bits_of(scalar, -1)), "{scalar}");
            assert_eq!(shift_right(scalar, bits_of(scalar, 100), 2), Ok(25), "{scalar}");
        }
    }

    #[test]
    fn r116_a_count_at_or_past_the_width_traps_whatever_its_own_type() {
        for scalar in [Scalar::U8, Scalar::S8, Scalar::U16, Scalar::U32, Scalar::S64, Scalar::U128, Scalar::S128] {
            let width = u128::from(scalar.bits());
            for shift_of in [shift_left, shift_right] {
                assert_eq!(shift_of(scalar, 1, 0), Ok(1), "{scalar} by nothing");
                assert!(shift_of(scalar, 1, width - 1).is_ok(), "{scalar} by one less than its width");
                // The low bits of the second and the third are a zero in the value's own type, or in a `u64`.
                for count in [width, 1 << width.min(127), 1 << 64, u128::MAX] {
                    assert_eq!(shift_of(scalar, 1, count), Err(TrapKind::Shift), "{scalar} by {count}");
                }
            }
        }
    }
}
