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

    /// The value of digits in `radix`, each below it.
    fn from_digits(digits: impl Iterator<Item = u8>, radix: u32) -> Self {
        let radix = u64::from(radix);
        let mut value = Self::default();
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

    /// `self` times 10 to `exponent`.
    fn scale_decimal(mut self, exponent: u64) -> Self {
        const DIGITS: u32 = 19;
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
        let mut limbs = vec![0; (bits / LIMB_BITS) as usize];
        let mut carry = 0;
        for limb in &self.limbs {
            limbs.push(limb << shift | carry);
            carry = if shift == 0 { 0 } else { limb >> (u64::BITS - shift) };
        }
        limbs.push(carry);
        Self::from_limbs(limbs)
    }

    /// Halves the number, its lowest bit dropped.
    fn halve(&mut self) {
        let mut carry = 0;
        for limb in self.limbs.iter_mut().rev() {
            let low = *limb & 1;
            *limb = *limb >> 1 | carry << (u64::BITS - 1);
            carry = low;
        }
        if self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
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

    /// The quotient by a nonzero `divisor` and the remainder, or `None` when the quotient passes 128 bits: one compare
    /// and subtraction per bit of the quotient.
    fn divide(&self, divisor: &Self) -> Option<(u128, Self)> {
        let excess = self.bit_length().saturating_sub(divisor.bit_length());
        if excess > u64::from(u128::BITS) {
            return None;
        }
        let mut remainder = self.clone();
        let mut shifted = divisor.shift_left(excess);
        let mut quotient = 0u128;
        for step in 0..=excess {
            if quotient >> (u128::BITS - 1) != 0 {
                return None;
            }
            quotient <<= 1;
            if remainder >= shifted {
                remainder.subtract(&shifted);
                quotient |= 1;
            }
            if step < excess {
                shifted.halve();
            }
        }
        Some((quotient, remainder))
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

/// The digits of a literal's run from `start`, without its `_`, and where the run ends.
fn digits_read(text: &[u8], start: usize, radix: u32) -> (Vec<u8>, usize) {
    let mut digits = Vec::new();
    let mut end = start;
    while let Some(&byte) = text.get(end) {
        match char::from(byte).to_digit(radix) {
            Some(value) => digits.push(value as u8),
            None if byte == b'_' => {}
            None => break,
        }
        end += 1;
    }
    (digits, end)
}

/// `digits` cut to its first `count` and, when a digit past them is not zero, a 1 after those: a number strictly
/// between the same two of `count` digits.
fn digits_cut(digits: &[u8], count: usize) -> Cow<'_, [u8]> {
    match digits.split_at_checked(count) {
        Some((kept, rest)) if rest.iter().any(|&digit| digit != 0) => Cow::Owned([kept, &[1]].concat()),
        Some((kept, _)) => Cow::Borrowed(kept),
        None => Cow::Borrowed(digits),
    }
}

impl Number {
    /// The value of a number token under a `-` when `negative`, R-262: an integer in base 10, 16, 8 or 2, a decimal
    /// float or a hexadecimal one with its binary exponent.
    pub fn parse(text: &[u8], negative: bool) -> Result<Self, NumberFault> {
        if number_fault(text).is_some() {
            return Err(NumberFault::Malformed);
        }
        let (radix, start) = number_radix(text);
        let (mut digits, mut end) = digits_read(text, start, radix);
        let mut fraction_digits = 0;
        let has_fraction = text.get(end) == Some(&b'.');
        if has_fraction {
            let (fraction, fraction_end) = digits_read(text, end + 1, radix);
            fraction_digits = fraction.len() as i64;
            digits.extend(fraction);
            end = fraction_end;
        }
        // Only an exponent stands behind the digits of a literal.
        let has_exponent = end < text.len();
        let mut exponent = 0i64;
        if has_exponent {
            let sign = text.get(end + 1).filter(|byte| matches!(byte, b'+' | b'-'));
            let (exponent_digits, _) = digits_read(text, end + 1 + usize::from(sign.is_some()), 10);
            for digit in exponent_digits {
                // Far past every bound and far from the edge of an `i64`, whatever number of digits is added to it.
                exponent = (exponent * 10 + i64::from(digit)).min(1 << 48);
            }
            if sign == Some(&b'-') {
                exponent = -exponent;
            }
        }
        let leading_zeros = digits.iter().take_while(|digit| **digit == 0).count();
        let digits = &digits[leading_zeros..];
        if !has_fraction && !has_exponent {
            return Self::integer_of(digits, radix, negative);
        }
        let form = if radix == 10 { Form::DecimalFloat } else { Form::HexadecimalFloat };
        Self::float_of(digits, form, exponent, fraction_digits, negative)
    }

    fn integer_of(digits: &[u8], radix: u32, negative: bool) -> Result<Self, NumberFault> {
        let past = NumberFault::PastBound(Form::Integer);
        let digits_max = if radix == 10 { INTEGER_DIGITS_MAX } else { INTEGER_BITS_MAX as usize };
        if digits.len() > digits_max {
            return Err(past);
        }
        let numerator = Natural::from_digits(digits.iter().copied(), radix);
        if numerator.bit_length() > INTEGER_BITS_MAX {
            return Err(past);
        }
        Ok(Self { form: Form::Integer, negative, numerator, denominator: Natural::from_limbs(vec![1]) })
    }

    /// The value, read in time linear in the digits: `digits` without leading zeros, the last `fraction_digits` of them
    /// after the point, times the form's base of an exponent to `exponent`.
    fn float_of(
        digits: &[u8],
        form: Form,
        exponent: i64,
        fraction_digits: i64,
        negative: bool,
    ) -> Result<Self, NumberFault> {
        let one = Natural::from_limbs(vec![1]);
        if digits.is_empty() {
            return Ok(Self { form, negative, numerator: Natural::default(), denominator: one });
        }
        let past = NumberFault::PastBound(form);
        // The magnitude is judged from the digits alone first, so an exponent past the bound is never raised to.
        let (numerator, denominator) = if form == Form::DecimalFloat {
            let magnitude = digits.len() as i64 + exponent - fraction_digits;
            if !(-DECIMAL_EXPONENT_MAX..=DECIMAL_EXPONENT_MAX + 1).contains(&magnitude) {
                return Err(past);
            }
            let beside_bound = magnitude.abs() >= DECIMAL_EXPONENT_MAX - 1;
            let digits = digits_cut(digits, if beside_bound { BOUND_DIGITS_MAX } else { FLOAT_DIGITS_MAX });
            let scale = magnitude - digits.len() as i64;
            let value = Natural::from_digits(digits.iter().copied(), 10);
            let power = scale.unsigned_abs();
            if scale < 0 { (value, one.scale_decimal(power)) } else { (value.scale_decimal(power), one) }
        } else {
            let digits_scale = digits.len() as i64 - fraction_digits;
            let digits = digits_cut(digits, FLOAT_DIGITS_MAX);
            let scale = exponent + 4 * (digits_scale - digits.len() as i64);
            let value = Natural::from_digits(digits.iter().copied(), 16);
            let magnitude = value.bit_length() as i64 + scale;
            if magnitude.unsigned_abs() > EXPONENT_MAX + 1 {
                return Err(past);
            }
            let power = scale.unsigned_abs();
            if scale < 0 { (value, one.shift_left(power)) } else { (value.shift_left(power), one) }
        };
        if numerator > denominator.shift_left(EXPONENT_MAX) || numerator.shift_left(EXPONENT_MAX) < denominator {
            return Err(past);
        }
        Ok(Self { form, negative, numerator, denominator })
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
        match self.numerator.divide(&self.denominator) {
            Some((quotient, remainder)) if remainder.is_zero() && quotient <= bound => Ok(signed(quotient)),
            Some((quotient, _)) if quotient < bound => {
                let (near, far) = (signed(quotient).to_string(), signed(quotient + 1).to_string());
                let (below, above) = if self.negative { (far, near) } else { (near, far) };
                Err(NumberFault::Inexact { below, above })
            }
            _ => Err(NumberFault::OutOfRange { minimum: minimum.to_string(), maximum: maximum.to_string() }),
        }
    }

    /// The value of an integer literal of at most 128 bits, as an untyped constant keeps it, R-261.
    pub fn integer_untyped(&self) -> Option<Integer> {
        let limbs = self.numerator.limbs();
        let holds = self.form == Form::Integer && limbs.len() <= 2;
        let magnitude = limbs.iter().rev().fold(0u128, |value, limb| value << LIMB_BITS | u128::from(*limb));
        holds.then(|| if self.negative { Integer::negative(magnitude) } else { Integer::positive(magnitude) })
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
        let (scaled, unit) = self.scaled(estimate);
        let highest = if scaled >= unit { estimate } else { estimate - 1 };
        if highest > format.exponent_max {
            return Err(out_of_range());
        }
        let exponent = (highest - i64::from(format.precision) + 1).max(format.exponent_min);
        let (scaled, unit) = self.scaled(exponent);
        let (significand, remainder) = scaled.divide(&unit).ok_or_else(out_of_range)?;
        let below = format.bits(significand as u64, exponent);
        let rounded = match remainder.shift_left(1).cmp(&unit) {
            _ if remainder.is_zero() => below,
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
    fn scaled(&self, exponent: i64) -> (Natural, Natural) {
        let shift = exponent.unsigned_abs();
        if exponent < 0 {
            (self.numerator.shift_left(shift), self.denominator.clone())
        } else {
            (self.numerator.clone(), self.denominator.shift_left(shift))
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

#[cfg(test)]
mod tests {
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
}
