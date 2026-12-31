//! Exact arithmetic of number literals, R-262, R-310, and their conversion into the scalar types: schoolbook big
//! integers, a literal's value as an exact fraction, and `f32` and `f64` rounded once, from that fraction, to nearest
//! even. A literal whose value 128 bits hold never comes here on its way into an integer type; `lang::integer_parse`
//! reads it.

use std::borrow::Cow;
use std::cmp::Ordering;

use crate::lang::{Integer, Scalar};
use crate::syntax::{number_fault, number_radix};

/// The most bits an integer literal's value takes, R-262.
pub const INTEGER_BITS_MAX: u64 = 65_536;
/// A nonzero float literal's magnitude lies within 2 to minus this and 2 to this, R-262.
pub const EXPONENT_MAX: u64 = 100_000;

/// The bits of a limb.
const LIMB_BITS: u64 = u64::BITS as u64;
/// The most decimal digits an integer of `INTEGER_BITS_MAX` bits has, so more need no arithmetic to refuse.
const INTEGER_DIGITS_MAX: usize = 19_729;
/// Past this decimal exponent every magnitude passes 2 to `EXPONENT_MAX`, below 10^30103.
const DECIMAL_EXPONENT_MAX: i64 = 30_103;
/// The significant digits a float's value is read from, R-262: more than any `f64`, any point halfway between two of
/// them, 767 in decimal, or any 128-bit integer has.
const FLOAT_DIGITS_MAX: usize = 800;
/// The same beside the bounds of a decimal float, 2 to minus `EXPONENT_MAX` having 69,898 significant digits.
const BOUND_DIGITS_MAX: usize = 69_900;

#[cfg(test)]
thread_local! {
    /// The limbs every `Natural::multiply_add` of the thread passed over.
    static STEPS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// A natural number as its 64-bit limbs, the lowest first, the last never zero.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Natural {
    limbs: Vec<u64>,
}

/// A whole quotient and what remains.
struct Division {
    quotient: Natural,
    remainder: Natural,
}

impl Natural {
    pub fn from_limbs(mut limbs: Vec<u64>) -> Self {
        while limbs.last() == Some(&0) {
            limbs.pop();
        }
        Self { limbs }
    }

    pub fn limbs(&self) -> &[u64] {
        &self.limbs
    }

    pub fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    /// The position of the highest set bit plus one, 0 for zero.
    pub fn bit_length(&self) -> u64 {
        self.limbs.last().map_or(0, |last| self.limbs.len() as u64 * LIMB_BITS - u64::from(last.leading_zeros()))
    }

    /// `self * factor + addend`, in place.
    fn multiply_add(&mut self, factor: u64, addend: u64) {
        #[cfg(test)]
        STEPS.set(STEPS.get() + self.limbs.len() as u64);
        let mut carry = addend;
        for limb in &mut self.limbs {
            let wide = u128::from(*limb) * u128::from(factor) + u128::from(carry);
            *limb = wide as u64;
            carry = (wide >> LIMB_BITS) as u64;
        }
        if carry != 0 {
            self.limbs.push(carry);
        }
    }

    /// The value of `count` digits in `radix`, each below it.
    fn from_digits<Digits>(digits: Digits, count: usize, radix: u32) -> Self
    where
        Digits: Iterator<Item = u8>,
    {
        if radix.is_power_of_two() {
            return Self::from_bit_groups(digits, count, u64::from(radix.trailing_zeros()));
        }
        let radix = u64::from(radix);
        let mut value = Self { limbs: Vec::with_capacity(decimal_limbs_max(count)) };
        // As many digits as one limb holds are gathered before each pass over the limbs.
        let (mut gathered, mut scale) = (0u64, 1u64);
        for digit in digits {
            gathered = gathered * radix + u64::from(digit);
            scale *= radix;
            if scale > u64::MAX / radix {
                value.multiply_add(scale, gathered);
                (gathered, scale) = (0, 1);
            }
        }
        value.multiply_add(scale, gathered);
        Self::from_limbs(value.limbs)
    }

    /// The value of `count` digits of `digit_bits` bits each, every one put where its bits lie.
    fn from_bit_groups<Digits>(digits: Digits, count: usize, digit_bits: u64) -> Self
    where
        Digits: Iterator<Item = u8>,
    {
        let mut position = count as u64 * digit_bits;
        let mut limbs = vec![0u64; position.div_ceil(LIMB_BITS) as usize];
        for digit in digits {
            position -= digit_bits;
            let index = (position / LIMB_BITS) as usize;
            let shift = position % LIMB_BITS;
            limbs[index] |= u64::from(digit) << shift;
            // An octal digit may lie across two limbs.
            if shift + digit_bits > LIMB_BITS {
                limbs[index + 1] |= u64::from(digit) >> (LIMB_BITS - shift);
            }
        }
        Self::from_limbs(limbs)
    }

    /// `self` times 10 to `exponent`.
    fn scale_decimal(mut self, exponent: u64) -> Self {
        const DIGITS: u32 = 19;
        self.limbs.reserve(decimal_limbs_max(exponent as usize));
        for _ in 0..exponent / u64::from(DIGITS) {
            self.multiply_add(10u64.pow(DIGITS), 0);
        }
        self.multiply_add(10u64.pow((exponent % u64::from(DIGITS)) as u32), 0);
        self
    }

    fn shift_left(&self, bits: u64) -> Self {
        if self.is_zero() {
            return Self::default();
        }
        let shift = (bits % LIMB_BITS) as u32;
        let whole = (bits / LIMB_BITS) as usize;
        let mut limbs = Vec::with_capacity(whole + self.limbs.len() + 1);
        limbs.resize(whole, 0);
        let mut carry = 0;
        for limb in &self.limbs {
            limbs.push(limb << shift | carry);
            carry = if shift == 0 { 0 } else { limb >> (u64::BITS - shift) };
        }
        limbs.push(carry);
        Self::from_limbs(limbs)
    }

    /// The order of `self` against `other`, which is not zero, times 2 to `bits`, a product that is not written out.
    fn shifted_order(&self, other: &Self, bits: u64) -> Ordering {
        debug_assert!(!other.is_zero(), "zero shifted has no highest bit to compare");
        let by_length = self.bit_length().cmp(&(other.bit_length() + bits));
        if by_length != Ordering::Equal {
            return by_length;
        }
        // As long as each other, they have as many limbs too.
        for (index, limb) in self.limbs.iter().enumerate().rev() {
            let by_limb = limb.cmp(&other.shifted_limb(bits, index));
            if by_limb != Ordering::Equal {
                return by_limb;
            }
        }
        Ordering::Equal
    }

    /// The limb at `index` of `self` times 2 to `bits`.
    fn shifted_limb(&self, bits: u64, index: usize) -> u64 {
        let Some(source) = index.checked_sub((bits / LIMB_BITS) as usize) else { return 0 };
        let shift = u32::try_from(bits % LIMB_BITS).expect("a limb has 64 bits");
        let own = self.limbs.get(source).copied().unwrap_or(0) << shift;
        if shift == 0 || source == 0 {
            return own;
        }
        own | self.limbs[source - 1] >> (u64::BITS - shift)
    }

    /// Subtracts `other`, which is no larger.
    fn subtract(&mut self, other: &Self) {
        let mut borrow = false;
        for (index, limb) in self.limbs.iter_mut().enumerate() {
            let (partial, first) = limb.overflowing_sub(other.limbs.get(index).copied().unwrap_or(0));
            let (difference, second) = partial.overflowing_sub(u64::from(borrow));
            *limb = difference;
            borrow = first || second;
        }
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
    }

    /// The quotient by a nonzero `divisor` and the remainder, one limb of the quotient after the other as on paper:
    /// Knuth, The Art of Computer Programming, volume 2, 4.3.1, algorithm D. It costs what the multiplication of the
    /// quotient and the divisor does.
    fn divide_whole(&self, divisor: &Self) -> Division {
        if self < divisor {
            return Division { quotient: Self::default(), remainder: self.clone() };
        }
        if let &[divisor] = divisor.limbs.as_slice() {
            return self.divide_by_limb(divisor);
        }
        // With the divisor's highest bit set, a limb of the quotient guessed from two limbs is at most two too large.
        let shift = u64::from(divisor.limbs.last().map_or(0, |last| last.leading_zeros()));
        let divisor = divisor.shift_left(shift).limbs;
        let mut remainder = self.shift_left(shift).limbs;
        remainder.push(0);
        let quotient_limbs = remainder.len() - divisor.len();
        let mut quotient = vec![0; quotient_limbs];
        for position in (0..quotient_limbs).rev() {
            let window = &mut remainder[position..=position + divisor.len()];
            quotient[position] = quotient_limb_take(window, &divisor);
        }
        let remainder = Self::from_limbs(remainder).shift_right(shift);
        Division { quotient: Self::from_limbs(quotient), remainder }
    }

    fn divide_by_limb(&self, divisor: u64) -> Division {
        let mut quotient = self.limbs.clone();
        let mut remainder = 0u64;
        for limb in quotient.iter_mut().rev() {
            let dividend = u128::from(remainder) << LIMB_BITS | u128::from(*limb);
            *limb = (dividend / u128::from(divisor)) as u64;
            remainder = (dividend % u128::from(divisor)) as u64;
        }
        Division { quotient: Self::from_limbs(quotient), remainder: Self::from_limbs(vec![remainder]) }
    }

    /// `divide_whole`, or `None` when the quotient passes 128 bits.
    fn divide(&self, divisor: &Self) -> Option<(u128, Self)> {
        if self.bit_length().saturating_sub(divisor.bit_length()) > u64::from(u128::BITS) {
            return None;
        }
        let division = self.divide_whole(divisor);
        Some((division.quotient.as_u128()?, division.remainder))
    }
}

/// The bits a thousand decimal digits take at most, a thousand times the binary logarithm of ten rounded up.
const DECIMAL_DIGITS_THOUSAND_BITS: usize = 3_322;

/// The most limbs a number of `count` decimal digits takes.
fn decimal_limbs_max(count: usize) -> usize {
    count * DECIMAL_DIGITS_THOUSAND_BITS / (LIMB_BITS as usize * 1_000) + 1
}

/// How often `divisor`, of two limbs or more and its highest bit set, goes into `window`, which has one limb more and
/// holds less than 2 to the 64 times the divisor; the window keeps what remains.
fn quotient_limb_take(window: &mut [u64], divisor: &[u64]) -> u64 {
    let count = divisor.len();
    let divisor_high = u128::from(divisor[count - 1]);
    let divisor_next = u128::from(divisor[count - 2]);
    let window_high = u128::from(window[count]) << LIMB_BITS | u128::from(window[count - 1]);
    let window_next = u128::from(window[count - 2]);

    let mut guess = window_high / divisor_high;
    let mut left_over = window_high % divisor_high;
    while guess > u128::from(u64::MAX) || guess * divisor_next > (left_over << LIMB_BITS | window_next) {
        guess -= 1;
        left_over += divisor_high;
        if left_over > u128::from(u64::MAX) {
            break;
        }
    }

    let mut guess = guess as u64;
    let is_too_large = multiple_subtract(window, divisor, guess);
    if is_too_large {
        guess -= 1;
        divisor_add_back(window, divisor);
    }
    guess
}

/// Subtracts `factor` times `divisor` from `window`; whether the difference is negative, `window` then 2 to its width
/// more.
fn multiple_subtract(window: &mut [u64], divisor: &[u64], factor: u64) -> bool {
    let mut carry = 0u64;
    let mut borrow = false;
    for (index, limb) in window.iter_mut().enumerate() {
        let divisor_limb = divisor.get(index).copied().unwrap_or(0);
        let product = u128::from(divisor_limb) * u128::from(factor) + u128::from(carry);
        carry = (product >> LIMB_BITS) as u64;
        let (partial, first) = limb.overflowing_sub(product as u64);
        let (difference, second) = partial.overflowing_sub(u64::from(borrow));
        *limb = difference;
        borrow = first || second;
    }
    borrow
}

/// Adds `divisor` to `window`, the carry past its last limb dropped, which undoes the borrow of a guess one too large.
fn divisor_add_back(window: &mut [u64], divisor: &[u64]) {
    let mut carry = false;
    for (index, limb) in window.iter_mut().enumerate() {
        let (partial, first) = limb.overflowing_add(divisor.get(index).copied().unwrap_or(0));
        let (sum, second) = partial.overflowing_add(u64::from(carry));
        *limb = sum;
        carry = first || second;
    }
}

impl Ord for Natural {
    fn cmp(&self, other: &Self) -> Ordering {
        let by_length = self.limbs.len().cmp(&other.limbs.len());
        by_length.then_with(|| self.limbs.iter().rev().cmp(other.limbs.iter().rev()))
    }
}

impl PartialOrd for Natural {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// How a literal is written, which decides how it enters a float type, R-262.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Form {
    Integer,
    DecimalFloat,
    HexadecimalFloat,
}

/// Why a number token gives a type no value, R-262, R-310, its values as a message writes them.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum NumberFault {
    /// No literal of R-262, which the parser reports.
    Malformed,
    /// The value passes the bound of its form.
    PastBound(Form),
    /// Below the type's smallest value or above its largest.
    OutOfRange { minimum: String, maximum: String },
    /// Between two neighbouring values of the type.
    Inexact { below: String, above: String },
}

/// A literal's value: `numerator / denominator`, the denominator never zero, under its sign. It is exact, except that a
/// float of more than `FLOAT_DIGITS_MAX` significant digits stands for one between the same two values of every scalar
/// type and on the same side of the point halfway between them, so its conversions are the exact value's.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Number {
    pub form: Form,
    /// Whether a `-` stands before it, a zero's included, since `-0.0` is a float of its own.
    pub negative: bool,
    pub numerator: Natural,
    pub denominator: Natural,
}

/// A binary float type: its precision with the implicit bit and the exponent of its smallest subnormal.
struct FloatFormat {
    precision: u32,
    exponent_min: i64,
    exponent_max: i64,
}

impl FloatFormat {
    fn of(scalar: Scalar) -> Self {
        if scalar == Scalar::F32 {
            Self { precision: f32::MANTISSA_DIGITS, exponent_min: -149, exponent_max: 127 }
        } else {
            Self { precision: f64::MANTISSA_DIGITS, exponent_min: -1074, exponent_max: 1023 }
        }
    }

    /// The bits of `significand` times 2 to `exponent`, a value `Number::float` scaled: the significand has the full
    /// precision or the exponent is the smallest. One past the full precision, a rounding's carry, moves into the
    /// exponent, since the significand's bits lie right below it.
    fn bits(&self, significand: u64, exponent: i64) -> u64 {
        let implicit = 1u64 << (self.precision - 1);
        if significand < implicit {
            return significand;
        }
        let biased = (exponent - self.exponent_min + 1) as u64;
        (biased << (self.precision - 1)) + (significand - implicit)
    }

    /// The bits of the largest finite value.
    fn largest(&self) -> u64 {
        self.bits((1 << self.precision) - 1, self.exponent_max - i64::from(self.precision) + 1)
    }
}

/// The digits a literal's text starts with, read where they stand. `text` goes from the first digit to the last, their
/// `_` and the point among them, `significant` counts the digits from the first that is not zero, and `fraction` those
/// after the point.
struct WrittenDigits<'text> {
    text: &'text [u8],
    radix: u32,
    has_point: bool,
    significant: usize,
    fraction: usize,
}

/// The value of a literal's first digits and how many of them it has.
struct CutDigits {
    value: Natural,
    count: usize,
}

impl<'text> WrittenDigits<'text> {
    /// The digits from the start of `text` to its exponent or its end.
    fn read(text: &'text [u8], radix: u32) -> Self {
        let mut written = Self { text, radix, has_point: false, significant: 0, fraction: 0 };
        for (index, &byte) in text.iter().enumerate() {
            match char::from(byte).to_digit(radix) {
                Some(digit) => {
                    written.significant += usize::from(digit != 0 || written.significant > 0);
                    written.fraction += usize::from(written.has_point);
                }
                None if byte == b'_' => {}
                None if byte == b'.' => written.has_point = true,
                None => {
                    written.text = &text[..index];
                    break;
                }
            }
        }
        written
    }

    /// The digits from the first that is not zero.
    fn significant_digits(&self) -> impl Iterator<Item = u8> {
        let digits = self.text.iter().filter_map(|&byte| char::from(byte).to_digit(self.radix));
        digits.map(|digit| digit as u8).skip_while(|&digit| digit == 0)
    }

    /// The value of the significant digits.
    fn value(&self) -> Natural {
        Natural::from_digits(self.significant_digits(), self.significant, self.radix)
    }

    /// The value of the first `count_max` significant digits and, when a digit past them is not zero, of a 1 after
    /// those: a number strictly between the same two of `count_max` digits.
    fn value_cut(&self, count_max: usize) -> CutDigits {
        if self.significant <= count_max {
            return CutDigits { value: self.value(), count: self.significant };
        }
        let drops_value = self.significant_digits().skip(count_max).any(|digit| digit != 0);
        let digits = self.significant_digits().take(count_max).chain(drops_value.then_some(1));
        let count = count_max + usize::from(drops_value);
        CutDigits { value: Natural::from_digits(digits, count, self.radix), count }
    }
}

/// The exponent of a literal, `text` from its letter on, 0 for a literal without one.
fn exponent_read(text: &[u8]) -> i64 {
    let digits = text.iter().filter(|byte| byte.is_ascii_digit());
    // Far past every bound and far from the edge of an `i64`, whatever number of digits is added to it.
    let magnitude = digits.fold(0i64, |value, digit| (value * 10 + i64::from(digit - b'0')).min(1 << 48));
    if text.get(1) == Some(&b'-') { -magnitude } else { magnitude }
}

/// The whole part of a magnitude and whether it is all of it.
struct WholePart {
    quotient: u128,
    is_exact: bool,
}

impl Number {
    /// The value of a number token under a `-` when `negative`, R-262: an integer in base 10, 16, 8 or 2, a decimal
    /// float or a hexadecimal one with its binary exponent; or the fraction `text` wrote.
    pub fn parse(text: &[u8], negative: bool) -> Result<Self, NumberFault> {
        if number_fault(text).is_some() {
            return Self::fraction_parse(text, negative).ok_or(NumberFault::Malformed);
        }
        let (radix, start) = number_radix(text);
        let digits = WrittenDigits::read(&text[start..], radix);
        // Only an exponent stands behind the digits of a literal.
        let exponent = &text[start + digits.text.len()..];
        if !digits.has_point && exponent.is_empty() {
            return Self::integer_of(&digits, negative);
        }
        Self::float_of(&digits, exponent_read(exponent), negative)
    }

    fn integer_of(digits: &WrittenDigits, negative: bool) -> Result<Self, NumberFault> {
        let past = NumberFault::PastBound(Form::Integer);
        let digits_max = if digits.radix == 10 { INTEGER_DIGITS_MAX } else { INTEGER_BITS_MAX as usize };
        if digits.significant > digits_max {
            return Err(past);
        }
        let numerator = digits.value();
        if numerator.bit_length() > INTEGER_BITS_MAX {
            return Err(past);
        }
        Ok(Self { form: Form::Integer, negative, numerator, denominator: Natural::from_limbs(vec![1]) })
    }

    /// The value of a float's digits times its base of an exponent to `exponent`, read in time linear in the digits.
    fn float_of(digits: &WrittenDigits, exponent: i64, negative: bool) -> Result<Self, NumberFault> {
        let form = if digits.radix == 10 { Form::DecimalFloat } else { Form::HexadecimalFloat };
        let one = Natural::from_limbs(vec![1]);
        if digits.significant == 0 {
            return Ok(Self { form, negative, numerator: Natural::default(), denominator: one });
        }
        let whole_digits = digits.significant as i64 - digits.fraction as i64;
        let past = NumberFault::PastBound(form);
        // The magnitude is judged from the digits alone first, so an exponent past the bound is never raised to.
        let (numerator, denominator) = if form == Form::DecimalFloat {
            let magnitude = whole_digits + exponent;
            if !(-DECIMAL_EXPONENT_MAX..=DECIMAL_EXPONENT_MAX + 1).contains(&magnitude) {
                return Err(past);
            }
            let beside_bound = magnitude.abs() >= DECIMAL_EXPONENT_MAX - 1;
            let CutDigits { value, count } =
                digits.value_cut(if beside_bound { BOUND_DIGITS_MAX } else { FLOAT_DIGITS_MAX });
            let scale = magnitude - count as i64;
            let power = scale.unsigned_abs();
            if scale < 0 { (value, one.scale_decimal(power)) } else { (value.scale_decimal(power), one) }
        } else {
            let CutDigits { value, count } = digits.value_cut(FLOAT_DIGITS_MAX);
            let scale = exponent + 4 * (whole_digits - count as i64);
            let magnitude = value.bit_length() as i64 + scale;
            if magnitude.unsigned_abs() > EXPONENT_MAX + 1 {
                return Err(past);
            }
            let power = scale.unsigned_abs();
            if scale < 0 { (value, one.shift_left(power)) } else { (value.shift_left(power), one) }
        };
        let number = Self { form, negative, numerator, denominator };
        if number.passes_float_bounds() { Err(past) } else { Ok(number) }
    }

    /// Whether the magnitude, which is not zero, lies outside 2 to minus `EXPONENT_MAX` to 2 to `EXPONENT_MAX`.
    fn passes_float_bounds(&self) -> bool {
        let bound = EXPONENT_MAX as i64;
        self.order_to_power(bound) == Ordering::Greater || self.order_to_power(-bound) == Ordering::Less
    }

    /// The order of the magnitude, which is not zero, against 2 to `exponent`.
    fn order_to_power(&self, exponent: i64) -> Ordering {
        let bits = exponent.unsigned_abs();
        if exponent < 0 {
            self.denominator.shifted_order(&self.numerator, bits).reverse()
        } else {
            self.numerator.shifted_order(&self.denominator, bits)
        }
    }

    /// The value as one of the integer type `scalar`, exact or refused, R-262.
    pub fn integer(&self, scalar: Scalar) -> Result<Integer, NumberFault> {
        let (minimum, maximum) = scalar.range();
        let signed =
            |magnitude| if self.negative { Integer::negative(magnitude) } else { Integer::positive(magnitude) };
        let bound = match (self.negative, minimum.negative) {
            (false, _) => maximum.magnitude,
            (true, true) => minimum.magnitude,
            (true, false) => 0,
        };
        match self.whole_part() {
            Some(WholePart { quotient, is_exact: true }) if quotient <= bound => Ok(signed(quotient)),
            Some(WholePart { quotient, .. }) if quotient < bound => {
                let (near, far) = (signed(quotient).to_string(), signed(quotient + 1).to_string());
                let (below, above) = if self.negative { (far, near) } else { (near, far) };
                Err(NumberFault::Inexact { below, above })
            }
            _ => Err(NumberFault::OutOfRange { minimum: minimum.to_string(), maximum: maximum.to_string() }),
        }
    }

    /// The magnitude rounded down, `None` when that passes 128 bits.
    fn whole_part(&self) -> Option<WholePart> {
        if self.form == Form::Integer {
            return self.numerator.as_u128().map(|quotient| WholePart { quotient, is_exact: true });
        }
        let (quotient, remainder) = self.numerator.divide(&self.denominator)?;
        Some(WholePart { quotient, is_exact: remainder.is_zero() })
    }

    /// The value of an integer literal of at most 128 bits, as an untyped constant keeps it, R-261.
    pub fn integer_untyped(&self) -> Option<Integer> {
        let magnitude = self.numerator.as_u128().filter(|_| self.form == Form::Integer)?;
        Some(if self.negative { Integer::negative(magnitude) } else { Integer::positive(magnitude) })
    }

    /// The bits of the value as one of the float type `scalar`, R-262: a decimal float rounds to nearest even, an
    /// integer or a hexadecimal float is exact or refused, and none passes the largest finite value.
    pub fn float(&self, scalar: Scalar) -> Result<u64, NumberFault> {
        let format = FloatFormat::of(scalar);
        let sign = u64::from(self.negative && !(self.form == Form::Integer && self.numerator.is_zero()));
        let signed = |bits: u64| sign << (scalar.bits() - 1) | bits;
        if self.numerator.is_zero() {
            return Ok(signed(0));
        }
        let largest = format.largest();
        let out_of_range = || NumberFault::OutOfRange {
            minimum: self.float_text(scalar, 1 << (scalar.bits() - 1) | largest),
            maximum: self.float_text(scalar, largest),
        };
        // The exponent of the value's highest bit, which the lengths give up to one.
        let estimate = self.numerator.bit_length() as i64 - self.denominator.bit_length() as i64;
        let highest = if self.order_to_power(estimate) == Ordering::Less { estimate - 1 } else { estimate };
        if highest > format.exponent_max {
            return Err(out_of_range());
        }
        let exponent = (highest - i64::from(format.precision) + 1).max(format.exponent_min);
        let (scaled, unit) = self.scaled(exponent);
        let (significand, remainder) = scaled.divide(&unit).ok_or_else(out_of_range)?;
        let below = format.bits(significand as u64, exponent);
        if remainder.is_zero() {
            return if below > largest { Err(out_of_range()) } else { Ok(signed(below)) };
        }
        let rounded = match unit.shifted_order(&remainder, 1).reverse() {
            _ if self.form != Form::DecimalFloat && below < largest => {
                let (near, far) = (self.float_text(scalar, signed(below)), self.float_text(scalar, signed(below + 1)));
                let (below, above) = if self.negative { (far, near) } else { (near, far) };
                return Err(NumberFault::Inexact { below, above });
            }
            _ if self.form != Form::DecimalFloat => return Err(out_of_range()),
            Ordering::Less => below,
            Ordering::Equal => below + (below & 1),
            Ordering::Greater => below + 1,
        };
        if rounded > largest { Err(out_of_range()) } else { Ok(signed(rounded)) }
    }

    /// The numerator and denominator of the magnitude divided by 2 to `exponent`.
    fn scaled(&self, exponent: i64) -> (Cow<'_, Natural>, Cow<'_, Natural>) {
        let shift = exponent.unsigned_abs();
        if exponent < 0 {
            (Cow::Owned(self.numerator.shift_left(shift)), Cow::Borrowed(&self.denominator))
        } else {
            (Cow::Borrowed(&self.numerator), Cow::Owned(self.denominator.shift_left(shift)))
        }
    }

    /// The value of the float type's `bits` as this literal's form writes it: an integer's digits all exact, a float's
    /// the shortest that read back.
    fn float_text(&self, scalar: Scalar, bits: u64) -> String {
        let narrow = (scalar == Scalar::F32).then(|| f32::from_bits(bits as u32));
        let wide = narrow.map_or_else(|| f64::from_bits(bits), f64::from);
        match (self.form, narrow) {
            (Form::Integer, _) => format!("{wide:.0}"),
            (_, Some(narrow)) => format!("{narrow:?}"),
            (_, None) => format!("{wide:?}"),
        }
    }
}

// ------------------------------------------------------------------------------------------------------------ folding

/// Past this many bits a fraction is no longer reduced, so an operator's cost stays that of a multiplication.
const REDUCED_BITS_MAX: u64 = 2_048;
/// The most bits a fraction's numerator or denominator takes: what the two bounds of its magnitude lie apart.
const FRACTION_BITS_MAX: u64 = 2 * EXPONENT_MAX;

/// Why an operator over untyped numbers has no value, R-261.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum FoldFault {
    DivisionByZero,
    /// `%`, a shift or a bitwise operator with a float operand.
    IntegersOnly,
    NegativeShift,
    /// The exact value passes the bound of its form, R-262.
    PastBound(Form),
}

/// An untyped value: a literal's, a constant's, or what an operator over those gives.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum FoldValue {
    Number(Number),
    /// A character that stands alone, R-100, since no operator gives one.
    Character(char),
    Boolean(bool),
}

impl FoldValue {
    /// The number an operator reads: a character is the integer of its scalar value, R-100. `None` for a boolean.
    pub fn number(&self) -> Option<Cow<'_, Number>> {
        match self {
            Self::Number(number) => Some(Cow::Borrowed(number)),
            Self::Character(character) => {
                let scalar_value = Integer::positive(u128::from(u32::from(*character)));
                Some(Cow::Owned(Number::of_integer(scalar_value)))
            }
            Self::Boolean(_) => None,
        }
    }
}

/// The numerators of two fractions over one denominator.
struct JoinedFractions {
    left: Natural,
    right: Natural,
    denominator: Natural,
}

impl Natural {
    fn of(value: u128) -> Self {
        Self::from_limbs(vec![value as u64, (value >> LIMB_BITS) as u64])
    }

    /// The value when 128 bits hold it.
    fn as_u128(&self) -> Option<u128> {
        let value = || self.limbs.iter().rev().fold(0u128, |value, limb| value << LIMB_BITS | u128::from(*limb));
        (self.limbs.len() <= 2).then(value)
    }

    fn add(&self, other: &Self) -> Self {
        let (long, short) = if self.limbs.len() >= other.limbs.len() { (self, other) } else { (other, self) };
        let mut limbs = long.limbs.clone();
        let mut carry = false;
        for (index, limb) in limbs.iter_mut().enumerate() {
            let (partial, first) = limb.overflowing_add(short.limbs.get(index).copied().unwrap_or(0));
            let (sum, second) = partial.overflowing_add(u64::from(carry));
            *limb = sum;
            carry = first || second;
        }
        limbs.push(u64::from(carry));
        Self::from_limbs(limbs)
    }

    fn multiply(&self, other: &Self) -> Self {
        let mut limbs = vec![0u64; self.limbs.len() + other.limbs.len()];
        for (start, &factor) in self.limbs.iter().enumerate() {
            let mut carry = 0u64;
            for (index, &limb) in other.limbs.iter().enumerate() {
                let slot = &mut limbs[start + index];
                let wide = u128::from(factor) * u128::from(limb) + u128::from(*slot) + u128::from(carry);
                *slot = wide as u64;
                carry = (wide >> LIMB_BITS) as u64;
            }
            limbs[start + other.limbs.len()] = carry;
        }
        Self::from_limbs(limbs)
    }

    /// Divided by 2 to `bits`, what falls off dropped.
    fn shift_right(&self, bits: u64) -> Self {
        let whole = usize::try_from(bits / LIMB_BITS).unwrap_or(usize::MAX).min(self.limbs.len());
        let shift = (bits % LIMB_BITS) as u32;
        let mut limbs = self.limbs[whole..].to_vec();
        if shift == 0 {
            return Self::from_limbs(limbs);
        }
        for index in 0..limbs.len() {
            let above = limbs.get(index + 1).map_or(0, |next| next << (u64::BITS - shift));
            limbs[index] = limbs[index] >> shift | above;
        }
        Self::from_limbs(limbs)
    }

    /// The greatest common divisor of two numbers that are not both zero.
    fn common_divisor(&self, other: &Self) -> Self {
        let (mut left, mut right) = (self.clone(), other.clone());
        while !right.is_zero() {
            let remainder = left.divide_whole(&right).remainder;
            left = std::mem::replace(&mut right, remainder);
        }
        left
    }

    /// The infinite two's complement of the number under its sign, in `width` limbs, more than its own.
    fn complement(&self, negative: bool, width: usize) -> Vec<u64> {
        let mut limbs = self.limbs.clone();
        limbs.resize(width, 0);
        if negative {
            let mut carry = true;
            for limb in &mut limbs {
                (*limb, carry) = (!*limb).overflowing_add(u64::from(carry));
            }
        }
        limbs
    }
}

impl Number {
    fn new(form: Form, negative: bool, numerator: Natural, denominator: Natural) -> Self {
        let has_sign = form != Form::Integer || !numerator.is_zero();
        Self { form, negative: negative && has_sign, numerator, denominator }
    }

    fn whole(negative: bool, magnitude: Natural) -> Self {
        Self::new(Form::Integer, negative, magnitude, Natural::of(1))
    }

    pub fn of_integer(value: Integer) -> Self {
        Self::whole(value.negative, Natural::of(value.magnitude))
    }

    /// The number as `parse` reads it back, a `-` before it apart: an integer's digits, and any other value as the
    /// fraction it is, which no source writes.
    pub fn text(&self) -> String {
        let digits = |number: &Natural| match number.as_u128() {
            Some(value) => value.to_string(),
            None => number.limbs.iter().rev().fold("0x".to_owned(), |text, limb| format!("{text}{limb:016x}")),
        };
        let sign = if self.negative { "-" } else { "" };
        let form = match self.form {
            Form::Integer => return format!("{sign}{}", digits(&self.numerator)),
            Form::DecimalFloat => "",
            Form::HexadecimalFloat => FRACTION_HEXADECIMAL,
        };
        format!("{sign}{}/{}{form}", digits(&self.numerator), digits(&self.denominator))
    }

    /// The fraction `text` wrote, `None` for a token's text, which has no `/`.
    fn fraction_parse(text: &[u8], negative: bool) -> Option<Self> {
        let text = std::str::from_utf8(text).ok()?;
        let (numerator, rest) = text.split_once('/')?;
        let (denominator, form) = match rest.strip_suffix(FRACTION_HEXADECIMAL) {
            Some(denominator) => (denominator, Form::HexadecimalFloat),
            None => (rest, Form::DecimalFloat),
        };
        let digits = |text: &str| {
            let (digits, radix) = text.strip_prefix("0x").map_or((text, 10), |digits| (digits, 16));
            WrittenDigits::read(digits.as_bytes(), radix).value()
        };
        Some(Self::new(form, negative, digits(numerator), digits(denominator)))
    }

    /// The form of an operator's result: a float beside a float, and one that rounds into its type beside a decimal
    /// one, R-262.
    fn form_joined(&self, other: &Self) -> Form {
        match (self.form, other.form) {
            (Form::Integer, form) | (form, Form::Integer) => form,
            (Form::HexadecimalFloat, Form::HexadecimalFloat) => Form::HexadecimalFloat,
            _ => Form::DecimalFloat,
        }
    }

    /// The number in lowest terms, or the fault of one past its form's bound.
    fn bounded(mut self) -> Result<Self, FoldFault> {
        let past = FoldFault::PastBound(self.form);
        if self.form == Form::Integer {
            return if self.numerator.bit_length() > INTEGER_BITS_MAX { Err(past) } else { Ok(self) };
        }
        if self.numerator.is_zero() {
            self.denominator = Natural::of(1);
            return Ok(self);
        }
        if self.numerator.bit_length().max(self.denominator.bit_length()) <= REDUCED_BITS_MAX {
            let divisor = self.numerator.common_divisor(&self.denominator);
            self.numerator = self.numerator.divide_whole(&divisor).quotient;
            self.denominator = self.denominator.divide_whole(&divisor).quotient;
            return Ok(self);
        }
        let is_past = self.numerator.bit_length().max(self.denominator.bit_length()) > FRACTION_BITS_MAX
            || self.passes_float_bounds();
        if is_past { Err(past) } else { Ok(self) }
    }

    /// The numerators of both over one denominator.
    fn joined(&self, other: &Self) -> JoinedFractions {
        if self.denominator == other.denominator {
            return JoinedFractions {
                left: self.numerator.clone(),
                right: other.numerator.clone(),
                denominator: self.denominator.clone(),
            };
        }
        JoinedFractions {
            left: self.numerator.multiply(&other.denominator),
            right: other.numerator.multiply(&self.denominator),
            denominator: self.denominator.multiply(&other.denominator),
        }
    }

    /// `-self`: an integer zero has no sign, and a float's flips.
    pub fn negated(&self) -> Self {
        Self::new(self.form, !self.negative, self.numerator.clone(), self.denominator.clone())
    }

    /// `~self` of an integer: `-self - 1`.
    pub fn inverted(&self) -> Result<Self, FoldFault> {
        if self.form != Form::Integer {
            return Err(FoldFault::IntegersOnly);
        }
        self.negated().sum(&Self::whole(true, Natural::of(1)))
    }

    /// The exact sum; a zero is negative only when both terms are negative zeros, R-261.
    fn sum(&self, other: &Self) -> Result<Self, FoldFault> {
        let JoinedFractions { mut left, mut right, denominator } = self.joined(other);
        let (negative, magnitude) = if self.negative == other.negative {
            (self.negative, left.add(&right))
        } else {
            match left.cmp(&right) {
                Ordering::Equal => (false, Natural::default()),
                Ordering::Greater => {
                    left.subtract(&right);
                    (self.negative, left)
                }
                Ordering::Less => {
                    right.subtract(&left);
                    (other.negative, right)
                }
            }
        };
        Self::new(self.form_joined(other), negative, magnitude, denominator).bounded()
    }

    fn difference(&self, other: &Self) -> Result<Self, FoldFault> {
        // An integer zero beside a float is `0.0`, whose sign flips as any float's.
        self.sum(&Self { negative: !other.negative, ..other.clone() })
    }

    fn product(&self, other: &Self) -> Result<Self, FoldFault> {
        let form = self.form_joined(other);
        // A product has the bits of both factors or one less, so one far past the bound is never computed.
        let bits_min = (self.numerator.bit_length() + other.numerator.bit_length()).saturating_sub(1);
        let is_zero = self.numerator.is_zero() || other.numerator.is_zero();
        if form == Form::Integer && !is_zero && bits_min > INTEGER_BITS_MAX {
            return Err(FoldFault::PastBound(form));
        }
        let numerator = self.numerator.multiply(&other.numerator);
        let denominator = self.denominator.multiply(&other.denominator);
        Self::new(form, self.negative != other.negative, numerator, denominator).bounded()
    }

    /// The exact quotient, or of two integers the one truncated toward zero.
    fn quotient(&self, other: &Self) -> Result<Self, FoldFault> {
        if other.numerator.is_zero() {
            return Err(FoldFault::DivisionByZero);
        }
        let negative = self.negative != other.negative;
        let form = self.form_joined(other);
        if form == Form::Integer {
            return Ok(Self::whole(negative, self.numerator.divide_whole(&other.numerator).quotient));
        }
        let numerator = self.numerator.multiply(&other.denominator);
        let denominator = self.denominator.multiply(&other.numerator);
        Self::new(form, negative, numerator, denominator).bounded()
    }

    /// An integer shifted by a non-negative one, to the right as its two's complement, so it floors.
    fn shifted(&self, amount: &Self, left: bool) -> Result<Self, FoldFault> {
        if amount.negative {
            return Err(FoldFault::NegativeShift);
        }
        let bits = amount.numerator.as_u128().and_then(|bits| u64::try_from(bits).ok()).unwrap_or(u64::MAX);
        if !left {
            return Ok(self.shifted_right(bits));
        }
        if !self.numerator.is_zero() && self.numerator.bit_length().saturating_add(bits) > INTEGER_BITS_MAX {
            return Err(FoldFault::PastBound(Form::Integer));
        }
        Ok(Self::whole(self.negative, self.numerator.shift_left(bits)))
    }

    /// Floored, so a negative number's magnitude rounds up: `-7 >> 1` is `-4`.
    fn shifted_right(&self, bits: u64) -> Self {
        if !self.negative {
            return Self::whole(false, self.numerator.shift_right(bits));
        }
        let one = Natural::of(1);
        let mut below = self.numerator.clone();
        below.subtract(&one);
        Self::whole(true, below.shift_right(bits).add(&one))
    }

    /// Two integers' infinite two's complements joined limb by limb.
    fn bitwise(&self, other: &Self, join: impl Fn(u64, u64) -> u64) -> Result<Self, FoldFault> {
        let width = self.numerator.limbs.len().max(other.numerator.limbs.len()) + 1;
        let left = self.numerator.complement(self.negative, width);
        let right = other.numerator.complement(other.negative, width);
        let joined = Natural { limbs: left.iter().zip(&right).map(|(&left, &right)| join(left, right)).collect() };
        let negative = joined.limbs[width - 1] >> (u64::BITS - 1) != 0;
        Self::whole(negative, Natural::from_limbs(joined.complement(negative, width))).bounded()
    }

    /// The order of two numbers, a negative zero equal to any other.
    fn order(&self, other: &Self) -> Ordering {
        let JoinedFractions { left, right, .. } = self.joined(other);
        let is_negative = |number: &Self| number.negative && !number.numerator.is_zero();
        match (is_negative(self), is_negative(other)) {
            (false, false) => left.cmp(&right),
            (true, true) => right.cmp(&left),
            (false, true) => Ordering::Greater,
            (true, false) => Ordering::Less,
        }
    }

    /// `self symbol other` as untyped numbers fold, R-261; `None` for an operator that does not.
    pub fn fold(&self, symbol: &str, other: &Self) -> Option<Result<FoldValue, FoldFault>> {
        let integers = self.form == Form::Integer && other.form == Form::Integer;
        let is_order = |found: &[Ordering]| Some(Ok(FoldValue::Boolean(found.contains(&self.order(other)))));
        let number = match symbol {
            "+" => self.sum(other),
            "-" => self.difference(other),
            "*" => self.product(other),
            "/" => self.quotient(other),
            "==" => return is_order(&[Ordering::Equal]),
            "!=" => return is_order(&[Ordering::Less, Ordering::Greater]),
            "<" => return is_order(&[Ordering::Less]),
            "<=" => return is_order(&[Ordering::Less, Ordering::Equal]),
            ">" => return is_order(&[Ordering::Greater]),
            ">=" => return is_order(&[Ordering::Greater, Ordering::Equal]),
            "%" | "<<" | ">>" | "&" | "|" | "^" if !integers => Err(FoldFault::IntegersOnly),
            "%" if other.numerator.is_zero() => Err(FoldFault::DivisionByZero),
            "%" => Ok(Self::whole(self.negative, self.numerator.divide_whole(&other.numerator).remainder)),
            "<<" => self.shifted(other, true),
            ">>" => self.shifted(other, false),
            "&" => self.bitwise(other, |left, right| left & right),
            "|" => self.bitwise(other, |left, right| left | right),
            "^" => self.bitwise(other, |left, right| left ^ right),
            _ => return None,
        };
        Some(number.map(FoldValue::Number))
    }
}

/// What ends the text of a fraction whose form is a hexadecimal float's.
const FRACTION_HEXADECIMAL: &str = "p0";

#[cfg(test)]
mod tests {
    use harness::sim::{Random, Seed};

    use super::*;

    fn parse(text: &str) -> Number {
        Number::parse(text.as_bytes(), false).unwrap_or_else(|fault| panic!("{text}: {fault:?}"))
    }

    #[test]
    fn a_malformed_number_has_no_value() {
        for text in ["12km", "0755", "0x1.8", "0x", "1e+"] {
            assert_eq!(Number::parse(text.as_bytes(), false), Err(NumberFault::Malformed), "{text}");
        }
    }

    #[test]
    fn number_holds_each_bound_and_refuses_one_past_it() {
        let widest = format!("0x{}", "F".repeat(16_384));
        assert_eq!(parse(&widest).numerator.bit_length(), INTEGER_BITS_MAX);
        for held in ["0x1p100000", "0x1p-100000", "1e30102", "1e-30102", "0e999999999999999999999"] {
            parse(held);
        }
        let past_integer = format!("0x1{}", "0".repeat(16_384));
        for (past, form) in [
            (past_integer.as_str(), Form::Integer),
            ("0x1.8p100000", Form::HexadecimalFloat),
            ("0x1.8p-100001", Form::HexadecimalFloat),
            ("1e30103", Form::DecimalFloat),
            ("1e-30103", Form::DecimalFloat),
            ("1e99999999999999999999", Form::DecimalFloat),
        ] {
            assert_eq!(Number::parse(past.as_bytes(), false), Err(NumberFault::PastBound(form)), "{past}");
        }
    }

    /// The limbs `Natural::multiply_add` passes over while `text` is parsed and read as an `f64`.
    fn steps_of(text: &str) -> u64 {
        STEPS.set(0);
        let read = parse(text).float(Scalar::F64);
        assert!(matches!(read, Ok(_) | Err(NumberFault::OutOfRange { .. })), "{read:?}");
        STEPS.get()
    }

    #[test]
    fn a_float_of_a_million_digits_costs_what_one_of_a_hundred_thousand_does() {
        let forms: [fn(usize) -> String; 5] = [
            |count| format!("1.{}", "3".repeat(count)),
            |count| format!("0.{}", "3".repeat(count)),
            |count| format!("3{}e-{count}", "3".repeat(count)),
            |count| format!("0x1.8{}p0", "0".repeat(count)),
            |count| format!("1.{}e30102", "3".repeat(count)),
        ];
        for (form, text) in forms.iter().enumerate() {
            let (long, short) = (steps_of(&text(1_000_000)), steps_of(&text(100_000)));
            assert_eq!(long, short, "form {form}");
            assert!(long < 10_000_000, "form {form}: {long}");
        }
    }

    #[test]
    fn a_digit_past_every_one_read_still_decides_a_tie_and_a_bound() {
        let zeros = "0".repeat(200_000);
        // Halfway between 2^24 and the next `f32`, and just above it.
        assert_eq!(parse(&format!("16777217.{zeros}")).float(Scalar::F32), Ok(u64::from(16_777_216f32.to_bits())));
        assert_eq!(parse(&format!("16777217.{zeros}1")).float(Scalar::F32), Ok(u64::from(16_777_218f32.to_bits())));
        assert_eq!(parse(&format!("255.{zeros}")).integer(Scalar::U8), Ok(Integer::positive(255)));
        let inexact = NumberFault::Inexact { below: "254".to_owned(), above: "255".to_owned() };
        assert_eq!(parse(&format!("254.{zeros}1")).integer(Scalar::U8), Err(inexact));
        assert!(matches!(
            parse(&format!("0x1.{zeros}1p0")).float(Scalar::F64),
            Err(NumberFault::Inexact { below, .. }) if below == "1.0"
        ));
        let past = Err(NumberFault::PastBound(Form::HexadecimalFloat));
        assert_eq!(Number::parse(format!("0x1.{zeros}1p100000").as_bytes(), false), past);
        parse(&format!("0x1.{zeros}p100000"));
    }

    #[test]
    fn integer_is_exact_or_names_its_neighbours() {
        assert_eq!(parse("1e9").integer(Scalar::U64), Ok(Integer::positive(1_000_000_000)));
        assert_eq!(parse("0x1.8p3").integer(Scalar::U8), Ok(Integer::positive(12)));
        let largest = "340282366920938463463374607431768211455.0";
        assert_eq!(parse(largest).integer(Scalar::U128), Ok(Integer::positive(u128::MAX)));
        let negative = |text: &str| Number::parse(text.as_bytes(), true).expect("a literal");
        assert_eq!(negative("1.28e2").integer(Scalar::S8), Ok(Integer::negative(128)));
        assert_eq!(negative("0.0").integer(Scalar::U8), Ok(Integer::positive(0)));
        let inexact =
            |below: &str, above: &str| Err(NumberFault::Inexact { below: below.to_owned(), above: above.to_owned() });
        assert_eq!(parse("12.75").integer(Scalar::U8), inexact("12", "13"));
        assert_eq!(negative("0.5").integer(Scalar::S8), inexact("-1", "0"));
        let byte_range = Err(NumberFault::OutOfRange { minimum: "0".to_owned(), maximum: "255".to_owned() });
        for number in [parse("255.5"), parse("1e30000"), negative("0.5")] {
            assert_eq!(number.integer(Scalar::U8), byte_range);
        }
    }

    #[test]
    fn float_rounds_a_decimal_once_and_holds_the_rest_exact() {
        for (text, value) in [
            ("0.1", 0.1f32),
            ("16777217.0", 16_777_216.0),
            ("16777219.0", 16_777_220.0),
            ("1e-50", 0.0),
            ("1e-45", f32::from_bits(1)),
            ("3.4028235e38", f32::MAX),
            ("1.17549435e-38", f32::MIN_POSITIVE),
            ("0x1.FFFFFEp127", f32::MAX),
            ("0x1p-149", f32::from_bits(1)),
            ("16777216", 16_777_216.0),
        ] {
            assert_eq!(parse(text).float(Scalar::F32), Ok(u64::from(value.to_bits())), "{text}");
        }
        assert_eq!(Number::parse(b"0.0", true).expect("a literal").float(Scalar::F64), Ok((-0.0f64).to_bits()));
        assert_eq!(Number::parse(b"0", true).expect("a literal").float(Scalar::F64), Ok(0));
        // Halfway between the largest `f32` and the value the next exponent would start at, and just below it.
        assert!(parse("340282356779733661637539395458142568448.0").float(Scalar::F32).is_err());
        let below = parse("340282356779733661637539395458142568447.0").float(Scalar::F32);
        assert_eq!(below, Ok(u64::from(f32::MAX.to_bits())));
    }

    #[test]
    fn float_names_the_values_around_an_inexact_literal() {
        let fault = |text: &str, scalar| parse(text).float(scalar).expect_err("no value");
        let inexact =
            |below: &str, above: &str| NumberFault::Inexact { below: below.to_owned(), above: above.to_owned() };
        assert_eq!(fault("16777217", Scalar::F32), inexact("16777216", "16777218"));
        assert_eq!(fault("0x1.FFFFFFp0", Scalar::F32), inexact("1.9999999", "2.0"));
        assert_eq!(fault("0x1p-150", Scalar::F32), inexact("0.0", "1e-45"));
        for (text, scalar) in [("1e39", Scalar::F32), ("0x1p128", Scalar::F32), ("1e309", Scalar::F64)] {
            assert!(matches!(fault(text, scalar), NumberFault::OutOfRange { .. }), "{text}");
        }
    }

    /// `digits` written in `radix`, a `_` and leading zeros strewn in; a `0` leads only where one may.
    fn digits_written(random: &mut Random, digits: u128, radix: u32) -> String {
        let mut text = match radix {
            16 => format!("{digits:x}"),
            8 => format!("{digits:o}"),
            2 => format!("{digits:b}"),
            _ => format!("{digits}"),
        };
        if radix != 10 {
            text.insert_str(0, &"0".repeat(random.below(40) as usize));
        }
        let mut position = text.len();
        while position > 1 {
            position -= 1 + random.below(position as u64) as usize;
            if position > 0 && random.below(3) == 0 {
                text.insert(position, '_');
            }
        }
        text
    }

    #[test]
    fn a_number_is_its_digits_however_they_are_written() {
        let mut random = Random::from_seed(Seed(0x4449_4749));
        for _ in 0..20_000 {
            let digits = (u128::from(random.next_u64()) << 64 | u128::from(random.next_u64()))
                >> random.below(u128::BITS as u64);
            for (radix, prefix) in [(10, ""), (16, "0x"), (8, "0o"), (2, "0b")] {
                let text = format!("{prefix}{}", digits_written(&mut random, digits, radix));
                assert_eq!(
                    parse(&text),
                    Number::new(Form::Integer, false, Natural::of(digits), Natural::of(1)),
                    "{text}"
                );
            }
            // The digits after the point, the exponent moving it anywhere: `value` times 10, or 16, to `scale`.
            let fraction = u128::from(random.next_u64());
            let fraction = digits_written(&mut random, fraction, 10);
            let fraction_digits = fraction.bytes().filter(|&byte| byte != b'_').count();
            let fraction_digits = u32::try_from(fraction_digits).expect("a u64 has few digits");
            let whole = u128::from(random.below(1 << 40));
            let value = whole * 10u128.pow(fraction_digits.min(19)) * if fraction_digits > 19 { 10 } else { 1 }
                + fraction.replace('_', "").parse::<u128>().expect("decimal digits");
            let exponent = random.below(80) as i64 - 40;
            let text = format!("{}.{fraction}e{exponent}", digits_written(&mut random, whole, 10));
            let scale = exponent - i64::from(fraction_digits);
            let scaled = Natural::of(if scale < 0 { 1 } else { value }).scale_decimal(scale.unsigned_abs());
            let (numerator, denominator) =
                if scale < 0 { (Natural::of(value), scaled) } else { (scaled, Natural::of(1)) };
            assert_eq!(parse(&text), Number::new(Form::DecimalFloat, false, numerator, denominator), "{text}");
        }
    }

    /// Whether `Number::float_of` found the magnitude past its bounds before it compared without the shifted numbers.
    fn passes_float_bounds_by_shifts(number: &Number) -> bool {
        number.numerator > number.denominator.shift_left(EXPONENT_MAX)
            || number.numerator.shift_left(EXPONENT_MAX) < number.denominator
    }

    /// What `Number::float` gave from the shifted numbers, `None` for a refusal.
    fn float_by_shifts(number: &Number, scalar: Scalar) -> Option<u64> {
        let format = FloatFormat::of(scalar);
        let estimate = number.numerator.bit_length() as i64 - number.denominator.bit_length() as i64;
        let (scaled, unit) = number.scaled(estimate);
        let highest = if scaled >= unit { estimate } else { estimate - 1 };
        if highest > format.exponent_max {
            return None;
        }
        let exponent = (highest - i64::from(format.precision) + 1).max(format.exponent_min);
        let (scaled, unit) = number.scaled(exponent);
        let (significand, remainder) = scaled.divide(&unit)?;
        let below = format.bits(significand as u64, exponent);
        let rounded = match remainder.shift_left(1).cmp(&unit) {
            _ if remainder.is_zero() => below,
            _ if number.form != Form::DecimalFloat => return None,
            Ordering::Less => below,
            Ordering::Equal => below + (below & 1),
            Ordering::Greater => below + 1,
        };
        (rounded <= format.largest()).then_some(rounded)
    }

    /// A magnitude beside what the float types and the bounds of a literal decide on: halfway between two values, a
    /// subnormal, the largest and smallest exponents, and more digits than are read.
    fn edge_literal(random: &mut Random) -> String {
        let nudge = |random: &mut Random| ["", "0", "1", "00000000000000000000000000000001"][random.below(4) as usize];
        match random.below(8) {
            // Halfway between two `f32`s or `f64`s that are integers, or one digit beside it.
            0 => {
                let precision = [f32::MANTISSA_DIGITS, f64::MANTISSA_DIGITS][random.below(2) as usize];
                let significand = 1u128 << precision | u128::from(random.next_u64()) >> (64 - precision) | 1;
                format!("{}.0{}", significand << random.below(60), nudge(random))
            }
            1 => format!("{:e}", f64::from_bits(random.below(1 << 52))),
            2 => format!("{:e}", f32::from_bits(u32::try_from(random.below(1 << 23)).expect("23 bits"))),
            3 => format!("{}.{}e{}", random.below(10), random.next_u64(), random.below(640) as i64 - 330),
            // Within a factor of ten of the bounds, 2^100000 being 9.99002093e30102.
            4 => {
                let sign = ["", "-"][random.below(2) as usize];
                format!("{}.{}{}e{sign}3010{}", random.below(10), random.below(1_000), nudge(random), random.below(5))
            }
            5 => {
                let sign = ["", "-"][random.below(2) as usize];
                format!("0x{:x}.{:x}p{sign}{}", random.below(3), random.below(3), 99_996 + random.below(8))
            }
            6 => {
                let exponent = [150, 149, 128, 1_022, 1_074, 1_075][random.below(6) as usize];
                format!("0x1.{:x}p{}{exponent}", random.next_u64(), ["", "-"][random.below(2) as usize])
            }
            _ => {
                let digit = random.below(10).to_string();
                let count = [30, 760, 799, 800, 801, 2_000][random.below(6) as usize];
                format!("{}.{}{}", random.below(3), digit.repeat(count), nudge(random))
            }
        }
    }

    #[test]
    fn a_magnitude_compared_unshifted_decides_what_the_shifted_one_did() {
        let mut random = Random::from_seed(Seed(0x5348_4946));
        let one = Natural::of(1);
        // The two bounds themselves, and the values right beside them.
        let power = one.shift_left(EXPONENT_MAX);
        let mut below = power.clone();
        below.subtract(&one);
        for magnitude in [&power, &below, &power.add(&one)] {
            for (numerator, denominator) in [(magnitude, &one), (&one, magnitude)] {
                let number = Number::new(Form::DecimalFloat, false, numerator.clone(), denominator.clone());
                assert_eq!(number.passes_float_bounds(), passes_float_bounds_by_shifts(&number));
            }
        }
        let (mut held, mut refused) = (0, 0);
        for _ in 0..4_000 {
            let text = edge_literal(&mut random);
            let number = match Number::parse(text.as_bytes(), false) {
                Ok(number) => number,
                Err(fault) => {
                    assert!(matches!(fault, NumberFault::PastBound(_)), "{text}: {fault:?}");
                    refused += 1;
                    continue;
                }
            };
            if number.numerator.is_zero() {
                continue;
            }
            held += 1;
            assert!(!passes_float_bounds_by_shifts(&number), "{text}");
            for scalar in [Scalar::F32, Scalar::F64] {
                assert_eq!(number.float(scalar).ok(), float_by_shifts(&number, scalar), "{text} as {scalar}");
            }
            if text.starts_with("0x") {
                continue;
            }
            // The standard library reads a decimal correctly rounded too, but gives infinity past the largest value.
            let read: f64 = text.parse().expect("a decimal");
            assert_eq!(number.float(Scalar::F64).ok(), read.is_finite().then(|| read.to_bits()), "{text}");
        }
        assert!(held > 2_000, "{held} held");
        assert!(refused > 100, "{refused} refused");
    }

    #[test]
    fn a_shifted_order_is_that_of_the_shifted_number() {
        let mut random = Random::from_seed(Seed(0x4f52_4445));
        for _ in 0..50_000 {
            let bits = random.below(200);
            let limbs = (0..1 + random.below(3)).map(|_| random.next_u64() >> random.below(64)).chain([1]).collect();
            let other = Natural::from_limbs(limbs);
            let shifted = other.shift_left(bits);
            let mut number = shifted.clone();
            match random.below(4) {
                0 => number = number.add(&Natural::of(1)),
                1 => number.subtract(&Natural::of(1)),
                2 => number = Natural::of(u128::from(random.next_u64())),
                _ => {}
            }
            assert_eq!(
                number.shifted_order(&other, bits),
                number.cmp(&shifted),
                "{number:?} against {other:?} << {bits}"
            );
        }
    }

    /// `left symbol right` over literals, `-` before one included, as `Number::text` writes it.
    fn folded(left: &str, symbol: &str, right: &str) -> Result<String, FoldFault> {
        let number = |text: &str| {
            let digits = text.strip_prefix('-');
            let number = Number::parse(digits.unwrap_or(text).as_bytes(), false).expect("a literal");
            if digits.is_some() { number.negated() } else { number }
        };
        number(left).fold(symbol, &number(right)).expect("an operator that folds").map(|value| match value {
            FoldValue::Boolean(truth) => truth.to_string(),
            FoldValue::Character(character) => panic!("an operator gives no character, {character:?}"),
            FoldValue::Number(number) => {
                let text = number.text();
                let digits = text.strip_prefix('-');
                let read = Number::parse(digits.unwrap_or(&text).as_bytes(), digits.is_some());
                assert_eq!(read.as_ref(), Ok(&number), "{text}");
                text
            }
        })
    }

    #[test]
    fn untyped_operators_are_exact_with_the_signs_of_their_requirement() {
        for (left, symbol, right, value) in [
            ("7", "/", "2", "3"),
            ("-7", "/", "2", "-3"),
            ("-7", "%", "2", "-1"),
            ("7", "%", "-2", "1"),
            ("7", "/", "2.0", "7/2"),
            ("0.1", "+", "0.2", "3/10"),
            ("-7", ">>", "1", "-4"),
            ("-1", ">>", "200", "-1"),
            ("5", ">>", "200", "0"),
            ("1", "<<", "20", "1048576"),
            ("-6", "&", "11", "10"),
            ("-6", "|", "3", "-5"),
            ("-6", "^", "-6", "0"),
            ("0xFFFFFFFFFFFFFFFF", "^", "-1", "-18446744073709551616"),
            ("0xFFFFFFFFFFFFFFFF", "+", "1", "18446744073709551616"),
            ("0", "-", "0", "0"),
            ("0.0", "*", "-2", "-0/1"),
            ("-0.0", "*", "2", "-0/1"),
            ("-0.0", "+", "-0.0", "-0/1"),
            ("-0.0", "-", "0.0", "-0/1"),
            ("-0.0", "-", "0", "-0/1"),
            ("-0.0", "+", "0.0", "0/1"),
            ("1.0", "-", "1.0", "0/1"),
            ("0x1p-1", "*", "3", "3/2p0"),
            ("0x1p-1", "*", "3.0", "3/2"),
            ("-0.0", "==", "0.0", "true"),
            ("-0.0", "<", "0.0", "false"),
            ("0.5", "<", "2", "true"),
            ("-3", "<=", "-4", "false"),
            ("1", "!=", "1.0", "false"),
        ] {
            assert_eq!(folded(left, symbol, right), Ok(value.to_owned()), "{left} {symbol} {right}");
        }
        for (left, symbol, right, fault) in [
            ("1", "/", "0", FoldFault::DivisionByZero),
            ("1.0", "/", "0.0", FoldFault::DivisionByZero),
            ("1", "%", "0", FoldFault::DivisionByZero),
            ("1.0", "%", "2", FoldFault::IntegersOnly),
            ("1", "<<", "2.0", FoldFault::IntegersOnly),
            ("1", "<<", "-1", FoldFault::NegativeShift),
            ("1", "<<", "65536", FoldFault::PastBound(Form::Integer)),
            ("0x1p100000", "*", "2.0", FoldFault::PastBound(Form::DecimalFloat)),
        ] {
            assert_eq!(folded(left, symbol, right), Err(fault), "{left} {symbol} {right}");
        }
        assert_eq!(folded("1", "<<", "65535").map(|text| text.len()), Ok(2 + 16_384));
        assert_eq!(parse("0").inverted().map(|number| number.text()), Ok("-1".to_owned()));
        assert_eq!(parse("1").fold("~=", &parse("1")), None);
    }

    #[test]
    fn untyped_integers_fold_as_128_bit_ones_do() {
        let mut random = Random::from_seed(Seed(261));
        for _ in 0..20_000 {
            let mut value = || {
                let bits = random.below(80) as u32 + 1;
                let magnitude =
                    (u128::from(random.next_u64()) << 64 | u128::from(random.next_u64())) >> (u128::BITS - bits);
                if random.below(2) == 0 { magnitude as i128 } else { -(magnitude as i128) }
            };
            let (left, right) = (value(), value() >> 20);
            let number = |value: i128| {
                let magnitude = value.unsigned_abs();
                Number::of_integer(if value < 0 { Integer::negative(magnitude) } else { Integer::positive(magnitude) })
            };
            let amount = (right.unsigned_abs() % 90) as i128;
            for (symbol, other, expected) in [
                ("+", right, Some(left + right)),
                ("-", right, Some(left - right)),
                ("*", right >> 16, left.checked_mul(right >> 16)),
                ("/", right, left.checked_div(right)),
                ("%", right, left.checked_rem(right)),
                ("&", right, Some(left & right)),
                ("|", right, Some(left | right)),
                ("^", right, Some(left ^ right)),
                (">>", amount, Some(left >> amount)),
            ] {
                let folded = number(left).fold(symbol, &number(other)).expect("it folds");
                let expected = expected.map(|value| FoldValue::Number(number(value)));
                assert_eq!(folded.ok(), expected, "{left} {symbol} {other}");
            }
        }
    }

    /// Limbs of all ones, all zeros and one bit are what a guessed limb of a quotient goes wrong at.
    #[test]
    fn a_quotient_times_its_divisor_and_the_remainder_is_the_dividend() {
        let mut random = Random::from_seed(Seed(0x6469_7669));
        let mut natural = |limbs_max: u64| {
            let mut limbs = Vec::new();
            for _ in 0..random.below(limbs_max + 1) {
                limbs.push(match random.below(5) {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 1 << random.below(64),
                    3 => u64::MAX - random.below(3),
                    _ => random.next_u64(),
                });
            }
            Natural::from_limbs(limbs)
        };
        for _ in 0..200_000 {
            let dividend = natural(7);
            let divisor = natural(4);
            if divisor.is_zero() {
                continue;
            }
            let division = dividend.divide_whole(&divisor);
            assert!(division.remainder < divisor, "{dividend:?} / {divisor:?}");
            let product = division.quotient.multiply(&divisor);
            assert_eq!(product.add(&division.remainder), dividend, "{dividend:?} / {divisor:?}");
        }
    }

    /// `-(2^n - 1) & -(2^n - 2)` is `-2^n`, one bit wider than both.
    #[test]
    fn a_bitwise_result_past_the_bound_is_the_operators_error() {
        let ones = vec![u64::MAX; (INTEGER_BITS_MAX / LIMB_BITS) as usize];
        let mut even = ones.clone();
        even[0] -= 1;
        let mut nearest = ones.clone();
        nearest[0] -= 2;
        let [left, right, joined] = [ones, even, nearest].map(|limbs| Number::whole(true, Natural::from_limbs(limbs)));
        assert!(left.fold("&", &right) == Some(Err(FoldFault::PastBound(Form::Integer))));
        assert!(left.fold("|", &right) == Some(Ok(FoldValue::Number(joined))));
    }
}
