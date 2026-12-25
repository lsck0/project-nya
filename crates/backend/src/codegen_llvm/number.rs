//! What codegen writes for numbers beyond one LLVM instruction, over the facade: the conversions of R-042 and R-347,
//! each lane checked before an instruction whose result would be poison, and the fused multiply-add of a target
//! without one, written out in integers since LLVM would call libm's `fma`.

use nya_native::{
    FloatCompare, FloatOperation, FunctionId, IntegerOperation, Lane, ModuleWriter, NativeError, Predicate, ValueId,
    ValueType,
};

use super::{invalid, value_type};
use crate::ir::opcode::Opcode;
use crate::ir::{Class, Type};

/// Writes the check that traps `overflow` when its `i1`, one per lane, is true.
type Trap<'trap> = &'trap mut dyn FnMut(&mut ModuleWriter<'_>, ValueId) -> Result<(), NativeError>;

/// The bits of a float's significand, its leading one among them.
fn precision(class: Class) -> u32 {
    match class {
        Class::F16 => 11,
        Class::F32 => 24,
        _ => 53,
    }
}

/// The bits of `value` as `class`, `f32` or `f64`, rounded to nearest.
fn float_bits(class: Class, value: f64) -> u128 {
    if class == Class::F32 { u128::from((value as f32).to_bits()) } else { u128::from(value.to_bits()) }
}

/// Two to the bits an integer's magnitude has: one past its maximum.
fn integer_limit(class: Class) -> f64 {
    2f64.powi(magnitude_bits(class) as i32)
}

/// The bits of an integer's magnitude: its width without the sign.
fn magnitude_bits(class: Class) -> u32 {
    class.bits() - u32::from(class.is_signed())
}

/// Whether `conversion_write` writes a check for a conversion between lanes of these classes: none where `target` holds
/// every value of `source`, a boolean holding 0 and 1 alone, R-329.
pub(super) fn conversion_traps(opcode: Opcode, source: Class, target: Class) -> bool {
    let exact = opcode == Opcode::Convert;
    match (source.is_float(), target.is_float()) {
        (false, false) if target.is_boolean() => source != Class::B1,
        (false, false) => source.is_signed() && !target.is_signed() || magnitude_bits(source) > magnitude_bits(target),
        (false, true) => exact && magnitude_bits(source) > precision(target),
        (true, true) => exact && target.bits() < source.bits(),
        (true, false) => true,
    }
}

/// A conversion row between numbers of as many lanes, R-042; an LLVM type on the way may have wider lanes than any
/// nya vector of as many.
pub(super) fn conversion_write(
    writer: &mut ModuleWriter<'_>,
    opcode: Opcode,
    value: ValueId,
    [source_type, target_type]: [Type; 2],
    trap: Trap<'_>,
) -> Result<ValueId, NativeError> {
    let class = |lanes: Type| lanes.lane().ok_or_else(|| invalid("an aggregate where a number stands"));
    let classes @ [source, target] = [class(source_type)?, class(target_type)?];
    let types @ [source_type, _] = [value_type(source_type), value_type(target_type)];
    match (source.is_float(), target.is_float()) {
        (false, false) => match opcode {
            Opcode::ConvertWrap => writer.integer_resize_unsigned(value, target.bits()),
            Opcode::ConvertSaturate => integer_saturate(writer, value, types, classes),
            _ => integer_convert(writer, value, types, classes, trap),
        },
        (false, true) => {
            // An `f16` goes through `f32`, which holds every integer up to 2^24 and so every one an `f16` does.
            let wide = if target == Class::F16 { Class::F32 } else { target };
            let float = writer.integer_to_float(value, source.is_signed(), wide.bits())?;
            if magnitude_bits(source) <= precision(target) {
                return writer.float_resize(float, target.bits());
            }
            if opcode == Opcode::Convert && magnitude_bits(source) > precision(wide) {
                let limit = float_bits(wide, integer_limit(source));
                let limit = writer.splat_constant(source_type.with_lane(Lane::Float(wide.bits())), limit)?;
                let past = writer.float_compare(FloatCompare::GreaterOrEqual, float, limit)?;
                trap(writer, past)?;
                let back = writer.float_to_integer(float, source.is_signed(), source.bits())?;
                let changed = writer.compare(Predicate::NotEqual, back, value)?;
                trap(writer, changed)?;
            }
            float_narrow(writer, opcode, float, wide, target, trap)
        }
        (true, true) => float_narrow(writer, opcode, value, source, target, trap),
        (true, false) => {
            let wide = if source == Class::F16 { Class::F32 } else { source };
            let float = writer.float_resize(value, wide.bits())?;
            let types = [source_type.with_lane(Lane::Float(wide.bits())), types[1]];
            float_to_integer(writer, opcode, float, types, [wide, target], trap)
        }
    }
}

/// An exact conversion between integers, `b1` and `b8`, the booleans as unsigned: the value is resized and traps
/// `overflow` when the target does not hold it, a narrowing that does not round-trip or a sign the target lacks, and
/// for `b1` and `b8`, which hold only 0 and 1, R-329, any other value. A scalar `b1` is a byte and one in a vector a
/// bit, so the widths are the LLVM types'.
fn integer_convert(
    writer: &mut ModuleWriter<'_>,
    value: ValueId,
    [source_type, target_type]: [ValueType; 2],
    [source, target]: [Class; 2],
    trap: Trap<'_>,
) -> Result<ValueId, NativeError> {
    let bits = |value_type: ValueType| match value_type.lane() {
        Some(Lane::Integer(bits)) => Ok(bits),
        _ => Err(invalid("an integer conversion of no integer")),
    };
    let (source_bits, target_bits) = (bits(source_type)?, bits(target_type)?);
    let resized = writer.integer_resize(value, target_bits, source.is_signed())?;
    if target.is_boolean() {
        if source != Class::B1 {
            let one = writer.splat_constant(source_type, 1)?;
            let not_boolean = writer.compare(Predicate::GreaterUnsigned, value, one)?;
            trap(writer, not_boolean)?;
        }
        return Ok(resized);
    }
    if target_bits < source_bits {
        let back = writer.integer_resize(resized, source_bits, target.is_signed())?;
        let changed = writer.compare(Predicate::NotEqual, back, value)?;
        trap(writer, changed)?;
    }
    if source.is_signed() && !target.is_signed() {
        let zero = writer.splat_constant(source_type, 0)?;
        let negative = writer.compare(Predicate::LessSigned, value, zero)?;
        trap(writer, negative)?;
    } else if !source.is_signed() && target.is_signed() && target_bits <= source_bits && source != Class::B1 {
        let zero = writer.splat_constant(target_type, 0)?;
        let negative = writer.compare(Predicate::LessSigned, resized, zero)?;
        trap(writer, negative)?;
    }
    Ok(resized)
}

/// The least and greatest value of an integer class, as its bits.
fn integer_range(class: Class) -> (u128, u128) {
    let ones = u128::MAX >> (128 - class.bits());
    if class.is_signed() { (1 << (class.bits() - 1), ones >> 1) } else { (0, ones) }
}

/// An integer clamped to the target's range: each end the source reaches past is compared in the source's class.
fn integer_saturate(
    writer: &mut ModuleWriter<'_>,
    value: ValueId,
    [source_type, target_type]: [ValueType; 2],
    [source, target]: [Class; 2],
) -> Result<ValueId, NativeError> {
    let (target_minimum, target_maximum) = integer_range(target);
    let mut result = writer.integer_resize(value, target.bits(), source.is_signed())?;
    if magnitude_bits(source) > magnitude_bits(target) {
        let greater = if source.is_signed() { Predicate::GreaterSigned } else { Predicate::GreaterUnsigned };
        let limit = writer.splat_constant(source_type, target_maximum)?;
        let above = writer.compare(greater, value, limit)?;
        let maximum = writer.splat_constant(target_type, target_maximum)?;
        result = writer.select(above, maximum, result)?;
    }
    if source.is_signed() && (!target.is_signed() || source.bits() > target.bits()) {
        // The target's minimum in the source's class: zero, or the sign extended.
        let limit = if target.is_signed() { u128::MAX << (target.bits() - 1) } else { 0 };
        let limit = writer.splat_constant(source_type, limit)?;
        let below = writer.compare(Predicate::LessSigned, value, limit)?;
        let minimum = writer.splat_constant(target_type, target_minimum)?;
        result = writer.select(below, minimum, result)?;
    }
    Ok(result)
}

/// A float as another float class: an exact narrowing traps when the narrow value is another number, a NaN and an
/// infinity passing as themselves.
fn float_narrow(
    writer: &mut ModuleWriter<'_>,
    opcode: Opcode,
    value: ValueId,
    source: Class,
    target: Class,
    trap: Trap<'_>,
) -> Result<ValueId, NativeError> {
    let resized = writer.float_resize(value, target.bits())?;
    if opcode == Opcode::Convert && target.bits() < source.bits() {
        let back = writer.float_resize(resized, source.bits())?;
        let changed = writer.float_compare(FloatCompare::OrderedNotEqual, back, value)?;
        trap(writer, changed)?;
    }
    Ok(resized)
}

/// The float rounded to an integral one, ties to even: adding and subtracting two to the precision less one, by the
/// value's sign, rounds every magnitude below it, and any other is integral already.
fn float_round_even(
    writer: &mut ModuleWriter<'_>,
    value: ValueId,
    float_type: ValueType,
    class: Class,
) -> Result<ValueId, NativeError> {
    let limit = 2f64.powi(precision(class) as i32 - 1);
    let positive = writer.splat_constant(float_type, float_bits(class, limit))?;
    let negative = writer.splat_constant(float_type, float_bits(class, -limit))?;
    let zero = writer.splat_constant(float_type, 0)?;
    let below_zero = writer.float_compare(FloatCompare::Less, value, zero)?;
    let magic = writer.select(below_zero, negative, positive)?;
    let sum = writer.float_binary(FloatOperation::Add, value, magic)?;
    let rounded = writer.float_binary(FloatOperation::Subtract, sum, magic)?;
    let under = writer.float_compare(FloatCompare::Less, value, positive)?;
    let over = writer.float_compare(FloatCompare::Greater, value, negative)?;
    let small = writer.integer_binary(IntegerOperation::And, under, over)?;
    writer.select(small, rounded, value)
}

/// An `f32` or `f64` as an integer, `float_to_integer` reached only by a lane in range.
fn float_to_integer(
    writer: &mut ModuleWriter<'_>,
    opcode: Opcode,
    value: ValueId,
    [float_type, target_type]: [ValueType; 2],
    [source, target]: [Class; 2],
    trap: Trap<'_>,
) -> Result<ValueId, NativeError> {
    let value =
        if opcode == Opcode::ConvertRound { float_round_even(writer, value, float_type, source)? } else { value };
    // Truncation keeps a value above the minimum less one, compared against the minimum itself where the float class
    // cannot tell the two apart.
    let limit = integer_limit(target);
    let minimum = if target.is_signed() { -limit } else { 0.0 };
    let (low, low_compare) = if target.is_signed() && target.bits() > precision(source) {
        (minimum, FloatCompare::GreaterOrEqual)
    } else {
        (minimum - 1.0, FloatCompare::Greater)
    };
    let low = writer.splat_constant(float_type, float_bits(source, low))?;
    let high = writer.splat_constant(float_type, float_bits(source, limit))?;
    let above_low = writer.float_compare(low_compare, value, low)?;
    let below_high = writer.float_compare(FloatCompare::Less, value, high)?;
    let inside = writer.integer_binary(IntegerOperation::And, above_low, below_high)?;
    if opcode == Opcode::ConvertSaturate {
        let zero = writer.splat_constant(float_type, 0)?;
        let safe = writer.select(inside, value, zero)?;
        let integer = writer.float_to_integer(safe, target.is_signed(), target.bits())?;
        let (minimum, maximum) = integer_range(target);
        let maximum = writer.splat_constant(target_type, maximum)?;
        let minimum = writer.splat_constant(target_type, minimum)?;
        let past_high = writer.float_compare(FloatCompare::GreaterOrEqual, value, high)?;
        let capped = writer.select(past_high, maximum, integer)?;
        let past_low =
            if low_compare == FloatCompare::Greater { FloatCompare::LessOrEqual } else { FloatCompare::Less };
        let past_low = writer.float_compare(past_low, value, low)?;
        return writer.select(past_low, minimum, capped);
    }
    let holds = writer.splat_constant(float_type.with_lane(Lane::Integer(1)), 1)?;
    let outside = writer.integer_binary(IntegerOperation::Xor, inside, holds)?;
    trap(writer, outside)?;
    let integer = writer.float_to_integer(value, target.is_signed(), target.bits())?;
    if opcode == Opcode::Convert {
        let back = writer.integer_to_float(integer, target.is_signed(), source.bits())?;
        let changed = writer.float_compare(FloatCompare::NotEqual, back, value)?;
        trap(writer, changed)?;
    }
    Ok(integer)
}

/// An IEEE 754 binary format, `f32` or `f64`.
#[derive(Clone, Copy)]
struct Format {
    bits: u32,
    /// The bits of the fraction, the leading one not among them.
    fraction: u32,
    /// The exponent field of an infinity and a NaN.
    exponent_maximum: u32,
}

impl Format {
    fn new(class: Class) -> Self {
        let fraction = precision(class) - 1;
        Self { bits: class.bits(), fraction, exponent_maximum: (1 << (class.bits() - 1 - fraction)) - 1 }
    }

    fn infinity(self) -> u128 {
        u128::from(self.exponent_maximum) << self.fraction
    }

    fn bias(self) -> u32 {
        self.exponent_maximum / 2
    }
}

/// A float a multiply-add takes, as itself and as the integer of its bits, and two facts of it, each an `i1`.
struct MultiplyAddOperand {
    value: ValueId,
    raw: ValueId,
    is_infinite_or_nan: ValueId,
    is_zero: ValueId,
}

/// The body being written, its values integers named by their widths.
struct Bits<'writer, 'context> {
    writer: &'writer mut ModuleWriter<'context>,
}

impl Bits<'_, '_> {
    fn constant(&mut self, bits: u32, value: u128) -> Result<ValueId, NativeError> {
        self.writer.integer_constant(bits, value)
    }

    fn with(&mut self, operation: IntegerOperation, left: ValueId, right: ValueId) -> Result<ValueId, NativeError> {
        self.writer.integer_binary(operation, left, right)
    }

    fn with_constant(
        &mut self,
        operation: IntegerOperation,
        left: ValueId,
        bits: u32,
        right: u128,
    ) -> Result<ValueId, NativeError> {
        let right = self.constant(bits, right)?;
        self.with(operation, left, right)
    }

    fn compare_constant(
        &mut self,
        predicate: Predicate,
        left: ValueId,
        bits: u32,
        right: u128,
    ) -> Result<ValueId, NativeError> {
        let right = self.constant(bits, right)?;
        self.writer.compare(predicate, left, right)
    }

    /// Returns `value` when `condition` is true and goes on when false.
    fn return_when(
        &mut self,
        condition: ValueId,
        value: impl FnOnce(&mut ModuleWriter<'_>) -> Result<ValueId, NativeError>,
    ) -> Result<(), NativeError> {
        let (leave, proceed) = (self.writer.block_create()?, self.writer.block_create()?);
        self.writer.branch(condition, leave, proceed)?;
        self.writer.block_begin(leave)?;
        let value = value(self.writer)?;
        self.writer.return_value(Some(value))?;
        self.writer.block_begin(proceed)
    }

    /// The parameter at `index` of a function of floats of `format`.
    fn operand_read(&mut self, format: Format, index: u32) -> Result<MultiplyAddOperand, NativeError> {
        let bits = format.bits;
        let value = self.writer.parameter(index)?;
        let raw = self.writer.bit_cast(value, ValueType::Integer(bits))?;
        let magnitude = self.with_constant(IntegerOperation::And, raw, bits, (1 << (bits - 1)) - 1)?;
        let is_infinite_or_nan =
            self.compare_constant(Predicate::GreaterOrEqualUnsigned, magnitude, bits, format.infinity())?;
        let is_zero = self.compare_constant(Predicate::Equal, magnitude, bits, 0)?;
        Ok(MultiplyAddOperand { value, raw, is_infinite_or_nan, is_zero })
    }

    /// A finite nonzero float's significand, 128 bits wide with its leading one at `fraction`, and its biased
    /// exponent, 64 wide, a subnormal's below one: it is scaled by 2^64 first, which is exact.
    fn unpack(&mut self, format: Format, value: ValueId, raw: ValueId) -> Result<(ValueId, ValueId), NativeError> {
        let Format { bits, fraction, exponent_maximum } = format;
        let magnitude = self.with_constant(IntegerOperation::And, raw, bits, (1 << (bits - 1)) - 1)?;
        let subnormal = self.compare_constant(Predicate::LessUnsigned, magnitude, bits, 1 << fraction)?;
        let scale = u128::from(format.bias() + 64) << fraction;
        let scale = self.writer.lanes_constant(ValueType::Float(bits), &[scale])?;
        let scaled = self.writer.float_binary(FloatOperation::Multiply, value, scale)?;
        let scaled = self.writer.bit_cast(scaled, ValueType::Integer(bits))?;
        let normal = self.writer.select(subnormal, scaled, raw)?;
        let field = self.with_constant(IntegerOperation::ShiftRightLogical, normal, bits, u128::from(fraction))?;
        let field = self.with_constant(IntegerOperation::And, field, bits, u128::from(exponent_maximum))?;
        let field = self.writer.integer_resize_unsigned(field, 64)?;
        let (scaled_by, zero) = (self.constant(64, 64)?, self.constant(64, 0)?);
        let scaled_by = self.writer.select(subnormal, scaled_by, zero)?;
        let exponent = self.with(IntegerOperation::Subtract, field, scaled_by)?;
        let significand = self.with_constant(IntegerOperation::And, normal, bits, (1 << fraction) - 1)?;
        let significand = self.with_constant(IntegerOperation::Or, significand, bits, 1 << fraction)?;
        Ok((self.writer.integer_resize_unsigned(significand, 128)?, exponent))
    }
}

/// Defines `function`, of three floats of `class` to one: `left * right + addend` rounded once to nearest even, with
/// IEEE 754's results for NaN, infinities, signed zeros and subnormals. The exact product and the addend are aligned
/// in 128 bits, their leading ones at bit 124 or 125, what alignment drops kept as one sticky bit.
pub(super) fn float_multiply_add_define(
    writer: &mut ModuleWriter<'_>,
    function: FunctionId,
    class: Class,
) -> Result<(), NativeError> {
    use IntegerOperation as Do;
    let format = Format::new(class);
    let Format { bits, fraction, .. } = format;
    writer.function_body_begin(function)?;
    let mut body = Bits { writer };
    let left = body.operand_read(format, 0)?;
    let right = body.operand_read(format, 1)?;
    let addend = body.operand_read(format, 2)?;
    // A NaN or infinite addend decides alone unless a factor is one too: the product of the finite ones could round
    // to an infinity of the other sign.
    let factor_infinite = body.with(Do::Or, left.is_infinite_or_nan, right.is_infinite_or_nan)?;
    let factors_finite = body.with_constant(Do::Xor, factor_infinite, 1, 1)?;
    let addend_alone = body.with(Do::And, addend.is_infinite_or_nan, factors_finite)?;
    body.return_when(addend_alone, |writer| writer.float_binary(FloatOperation::Add, addend.value, addend.value))?;
    // The product of a zero, an infinity or a NaN is exact.
    let factor_zero = body.with(Do::Or, left.is_zero, right.is_zero)?;
    let product_exact = body.with(Do::Or, factor_infinite, factor_zero)?;
    body.return_when(product_exact, |writer| {
        let product = writer.float_binary(FloatOperation::Multiply, left.value, right.value)?;
        writer.float_binary(FloatOperation::Add, product, addend.value)
    })?;
    body.return_when(addend.is_zero, |writer| writer.float_binary(FloatOperation::Multiply, left.value, right.value))?;

    // From here an exponent `e` gives its 128-bit significand the unit 2^(e - bias - 124).
    let (left_significand, left_exponent) = body.unpack(format, left.value, left.raw)?;
    let (right_significand, right_exponent) = body.unpack(format, right.value, right.raw)?;
    let (addend_significand, addend_exponent) = body.unpack(format, addend.value, addend.raw)?;
    let product = body.with(Do::Multiply, left_significand, right_significand)?;
    let product = body.with_constant(Do::ShiftLeft, product, 128, u128::from(124 - 2 * fraction))?;
    let product_exponent = body.with(Do::Add, left_exponent, right_exponent)?;
    let product_exponent = body.with_constant(Do::Subtract, product_exponent, 64, u128::from(format.bias()))?;
    let product_sign = body.with(Do::Xor, left.raw, right.raw)?;
    let addend_significand = body.with_constant(Do::ShiftLeft, addend_significand, 128, u128::from(124 - fraction))?;

    // The one of the lower exponent is shifted to the other's.
    let distance = body.with(Do::Subtract, product_exponent, addend_exponent)?;
    let product_low = body.compare_constant(Predicate::LessSigned, distance, 64, 0)?;
    let zero = body.constant(64, 0)?;
    let negated = body.with(Do::Subtract, zero, distance)?;
    let distance = body.writer.select(product_low, negated, distance)?;
    let far = body.compare_constant(Predicate::GreaterUnsigned, distance, 64, 127)?;
    let farthest = body.constant(64, 127)?;
    let distance = body.writer.select(far, farthest, distance)?;
    let distance = body.writer.integer_resize_unsigned(distance, 128)?;
    let high = body.writer.select(product_low, addend_significand, product)?;
    let low = body.writer.select(product_low, product, addend_significand)?;
    let high_sign = body.writer.select(product_low, addend.raw, product_sign)?;
    let low_sign = body.writer.select(product_low, product_sign, addend.raw)?;
    let exponent = body.writer.select(product_low, addend_exponent, product_exponent)?;
    let aligned = body.with(Do::ShiftRightLogical, low, distance)?;
    let restored = body.with(Do::ShiftLeft, aligned, distance)?;
    let sticky = body.writer.compare(Predicate::NotEqual, restored, low)?;
    let sticky = body.writer.integer_resize_unsigned(sticky, 128)?;
    let low = body.with(Do::Or, aligned, sticky)?;

    let sum = body.with(Do::Add, high, low)?;
    let difference = body.with(Do::Subtract, high, low)?;
    let reversed = body.with(Do::Subtract, low, high)?;
    let crossed = body.writer.compare(Predicate::LessUnsigned, high, low)?;
    let difference = body.writer.select(crossed, reversed, difference)?;
    let difference_sign = body.writer.select(crossed, low_sign, high_sign)?;
    let signs = body.with(Do::Xor, high_sign, low_sign)?;
    let opposed = body.compare_constant(Predicate::LessSigned, signs, bits, 0)?;
    let mut significand = body.writer.select(opposed, difference, sum)?;
    let sign = body.writer.select(opposed, difference_sign, high_sign)?;
    let cancelled = body.compare_constant(Predicate::Equal, significand, 128, 0)?;
    body.return_when(cancelled, |writer| writer.lanes_constant(ValueType::Float(bits), &[0]))?;

    // The leading one goes to bit 126, and the exponent becomes the biased one of the result.
    let mut exponent = body.with_constant(Do::Add, exponent, 64, 2)?;
    for shift in [64u32, 32, 16, 8, 4, 2, 1] {
        let leading_zeros = body.compare_constant(Predicate::LessUnsigned, significand, 128, 1 << (127 - shift))?;
        let shifted = body.with_constant(Do::ShiftLeft, significand, 128, u128::from(shift))?;
        significand = body.writer.select(leading_zeros, shifted, significand)?;
        let lowered = body.with_constant(Do::Subtract, exponent, 64, u128::from(shift))?;
        exponent = body.writer.select(leading_zeros, lowered, exponent)?;
    }
    let overflows =
        body.compare_constant(Predicate::GreaterOrEqualSigned, exponent, 64, u128::from(format.exponent_maximum))?;

    // A result below the least normal exponent drops as many more bits, all of them past 127.
    let subnormal = body.compare_constant(Predicate::LessSigned, exponent, 64, 1)?;
    let one = body.constant(64, 1)?;
    let field = body.writer.select(subnormal, one, exponent)?;
    let deficit = body.with(Do::Subtract, field, exponent)?;
    let dropped = body.with_constant(Do::Add, deficit, 64, u128::from(126 - fraction))?;
    let vanishes = body.compare_constant(Predicate::GreaterUnsigned, dropped, 64, 127)?;
    let dropped = body.writer.select(vanishes, farthest, dropped)?;
    let least = body.constant(128, 1)?;
    let significand = body.writer.select(vanishes, least, significand)?;
    let dropped = body.writer.integer_resize_unsigned(dropped, 128)?;
    let kept = body.with(Do::ShiftRightLogical, significand, dropped)?;
    let whole = body.with(Do::ShiftLeft, kept, dropped)?;
    let rest = body.with(Do::Subtract, significand, whole)?;
    let half_shift = body.with_constant(Do::Subtract, dropped, 128, 1)?;
    let half = body.with(Do::ShiftLeft, least, half_shift)?;
    let above_half = body.writer.compare(Predicate::GreaterUnsigned, rest, half)?;
    let tie = body.writer.compare(Predicate::Equal, rest, half)?;
    let odd = body.writer.integer_resize_unsigned(kept, 1)?;
    let tie_up = body.with(Do::And, tie, odd)?;
    let up = body.with(Do::Or, above_half, tie_up)?;
    let up = body.writer.integer_resize_unsigned(up, 64)?;
    let kept = body.writer.integer_resize_unsigned(kept, 64)?;
    let kept = body.with(Do::Add, kept, up)?;

    // The kept bits hold the leading one, so they add the last one of the exponent field, and a carry the next.
    let field = body.with_constant(Do::Subtract, field, 64, 1)?;
    let field = body.with_constant(Do::ShiftLeft, field, 64, u128::from(fraction))?;
    let magnitude = body.with(Do::Add, field, kept)?;
    let infinity = body.constant(64, format.infinity())?;
    let magnitude = body.writer.select(overflows, infinity, magnitude)?;
    let magnitude = body.writer.integer_resize_unsigned(magnitude, bits)?;
    let sign = body.with_constant(Do::And, sign, bits, 1 << (bits - 1))?;
    let result = body.with(Do::Or, magnitude, sign)?;
    let result = body.writer.bit_cast(result, ValueType::Float(bits))?;
    body.writer.return_value(Some(result))
}

/// `float_multiply_add` over the target's own, or `function`'s, one lane at a time.
pub(super) fn float_multiply_add_write(
    writer: &mut ModuleWriter<'_>,
    function: Option<FunctionId>,
    operands: [ValueId; 3],
    operand_type: Type,
) -> Result<ValueId, NativeError> {
    let Some(function) = function else { return writer.float_multiply_add(operands) };
    let call = |writer: &mut ModuleWriter<'_>, operands: &[ValueId]| {
        writer.call(function, operands)?.ok_or_else(|| invalid("a multiply-add without a value"))
    };
    let ValueType::Vector(lane, lanes) = value_type(operand_type) else { return call(writer, &operands) };
    let [left, right, addend] = operands;
    let mut result = writer.splat_constant(ValueType::Vector(lane, lanes), 0)?;
    for index in 0..lanes {
        let left = writer.lane_extract(left, index)?;
        let right = writer.lane_extract(right, index)?;
        let addend = writer.lane_extract(addend, index)?;
        let scalars = [left, right, addend];
        let value = call(writer, &scalars)?;
        result = writer.lane_insert(result, value, index)?;
    }
    Ok(result)
}

/// A vector whose `lanes` lanes are all `value`.
pub(super) fn splat(writer: &mut ModuleWriter<'_>, value: ValueId, lanes: u32) -> Result<ValueId, NativeError> {
    let value_type = writer.value_type(value)?;
    let lane = value_type.lane().ok_or_else(|| invalid("a vector of pointers"))?;
    let mut vector = writer.splat_constant(ValueType::Vector(lane, lanes), 0)?;
    for index in 0..lanes {
        vector = writer.lane_insert(vector, value, index)?;
    }
    Ok(vector)
}

/// An `i1` true when any lane of a vector of `i1` is; a scalar `i1` itself.
pub(super) fn any_lane(writer: &mut ModuleWriter<'_>, value: ValueId) -> Result<ValueId, NativeError> {
    lanes_reduce(writer, value, Predicate::NotEqual, 0)
}

/// An `i1` true when every lane of a vector of `i1` is; a scalar `i1` itself.
pub(super) fn every_lane(writer: &mut ModuleWriter<'_>, value: ValueId) -> Result<ValueId, NativeError> {
    lanes_reduce(writer, value, Predicate::Equal, u128::MAX)
}

fn lanes_reduce(
    writer: &mut ModuleWriter<'_>,
    value: ValueId,
    predicate: Predicate,
    with: u128,
) -> Result<ValueId, NativeError> {
    let ValueType::Vector(Lane::Integer(1), lanes) = writer.value_type(value)? else { return Ok(value) };
    let mask = writer.bit_cast(value, ValueType::Integer(lanes))?;
    let with = writer.integer_constant(lanes, with)?;
    writer.compare(predicate, mask, with)
}

/// The facade's lane of a class, `None` for a `ptr` and for `void`.
pub(super) fn lane(class: Class) -> Option<Lane> {
    match class {
        Class::Pointer | Class::Void => None,
        class if class.is_float() => Some(Lane::Float(class.bits())),
        class => Some(Lane::Integer(class.bits())),
    }
}
