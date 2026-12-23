//! The arithmetic, compares and conversions of a shader, scalar and lane by lane. An integer of 8 or 16 bits is held in
//! 32, always as the value it stands for, so a row that may leave its range brings it back. A row that traps on the CPU
//! traps here too, R-091; one whose operands' types or constants show it cannot is written without the check, and so
//! without a construct of its own.

use rspirv::spirv::{Decoration, GlslStd450Op, Op};

use super::body::{Emitter, Rule};
use super::words::Words;
use crate::ir::opcode::{Opcode, TrapKind};
use crate::ir::{Class, Instruction, IrFunction, Type, Value};

/// The lowest and highest value of an integer class or a boolean, which counts as an unsigned bit.
fn range_of(class: Class) -> (i128, i128) {
    match (class.is_boolean(), class.is_signed(), class.bits()) {
        (true, ..) => (0, 1),
        (_, true, bits) => (-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
        (_, false, bits) => (0, (1 << bits) - 1),
    }
}

/// The bits of a float that holds `value`, a power of two or its negative, exactly.
fn float_bits(class: Class, value: f64) -> u128 {
    if class == Class::F64 { u128::from(value.to_bits()) } else { u128::from((value as f32).to_bits()) }
}

/// A half's own arithmetic needs a feature SDL enables on no device.
const HALF_RULE: &str = "a shader reads an `f16` and computes in `f32`: widen it first, R-091";

/// The value of each lane when `value` is a constant, or the bits of one as another integer.
fn constant_lanes(function: &IrFunction, value: Value) -> Option<Vec<i128>> {
    let instruction = function.instruction(value.as_instruction()?)?;
    let (class, lanes) = instruction.type_word.as_lanes()?;
    if instruction.opcode == Opcode::Bitcast && class.is_integer() && class.bits() <= 64 {
        let operand = Value(instruction.operands[0]);
        let (_, held) = function.value_type(operand)?.as_lanes()?;
        let (span, high) = (1i128 << class.bits(), range_of(class).1);
        let as_class = |lane: i128| {
            if lane.rem_euclid(span) > high { lane.rem_euclid(span) - span } else { lane.rem_euclid(span) }
        };
        if held != lanes {
            return None;
        }
        return Some(constant_lanes(function, operand)?.into_iter().map(as_class).collect());
    }
    if instruction.opcode != Opcode::Const || !class.is_integer() || class.bits() > 64 {
        return None;
    }
    let bytes: Vec<u8> = function.constant(instruction.operands[0])?.bytes().collect();
    let size = class.bytes() as usize;
    bytes
        .chunks(size)
        .take(lanes as usize)
        .map(|lane| {
            let bits = lane.iter().rev().fold(0i128, |bits, byte| bits << 8 | i128::from(*byte));
            let is_negative = class.is_signed() && bits >> (class.bits() - 1) == 1;
            Some(if is_negative { bits - (1 << class.bits()) } else { bits })
        })
        .collect()
}

impl Emitter<'_> {
    /// Whether the row's check can fail here.
    pub fn can_trap(&self, function: &IrFunction, instruction: &Instruction) -> bool {
        let [first, second] = instruction.operands.map(Value);
        let lanes_all = |value: Value, holds: &dyn Fn(i128) -> bool| {
            constant_lanes(function, value).is_some_and(|lanes| lanes.into_iter().all(holds))
        };
        match instruction.opcode {
            Opcode::Check | Opcode::Trap => true,
            Opcode::Divide | Opcode::Remainder => !self.divides_plainly(function, second),
            Opcode::ShiftLeft | Opcode::ShiftRight => {
                let bits = instruction.type_word.lane().map_or(0, Class::bits);
                !lanes_all(second, &|lane| (0..i128::from(bits)).contains(&lane))
            }
            Opcode::Convert | Opcode::ConvertRound | Opcode::ConvertTruncate => {
                let source = function.value_type(first).and_then(Type::lane);
                let (Some(source), Some(target)) = (source, instruction.type_word.lane()) else { return true };
                match (source.is_float(), target.is_float()) {
                    (true, true) => instruction.opcode == Opcode::Convert && target.bits() < source.bits(),
                    (true, false) => true,
                    (false, true) => {
                        let exact = if target == Class::F64 { 53 } else { 24 };
                        instruction.opcode == Opcode::Convert && source.bits() > exact
                    }
                    (false, false) => {
                        let ((least, most), (low, high)) = (range_of(source), range_of(target));
                        least < low || most > high
                    }
                }
            }
            opcode => !opcode.row().traps.is_empty(),
        }
    }

    /// Whether the divisor is a constant that is neither zero nor -1 in any lane, so every dividend has a quotient.
    fn divides_plainly(&self, function: &IrFunction, divisor: Value) -> bool {
        constant_lanes(function, divisor).is_some_and(|lanes| lanes.iter().all(|lane| !matches!(lane, 0 | -1)))
    }

    fn binary_op(&mut self, opcode: Op, class: Class, lanes: u32, left: u32, right: u32) -> Rule<u32> {
        let type_id = self.words.lanes_type(class, lanes)?;
        let result = self.op_ids(opcode, type_id, &[left, right]);
        if class.is_float() {
            // Kept apart from its neighbours, so a device rounds each operation as the CPU does, R-090.
            self.words.decorate(result, Decoration::NoContraction, &[]);
        }
        Ok(result)
    }

    fn test(&mut self, opcode: Op, lanes: u32, left: u32, right: u32) -> Rule<u32> {
        let type_id = self.words.lanes_type(Class::B1, lanes)?;
        Ok(self.op_ids(opcode, type_id, &[left, right]))
    }

    fn both(&mut self, opcode: Op, lanes: u32, left: Option<u32>, right: u32) -> Rule<u32> {
        match left {
            Some(left) => self.test(opcode, lanes, left, right),
            None => Ok(right),
        }
    }

    fn not(&mut self, lanes: u32, value: u32) -> Rule<u32> {
        let type_id = self.words.lanes_type(Class::B1, lanes)?;
        Ok(self.op_ids(Op::LogicalNot, type_id, &[value]))
    }

    /// Traps unless `condition` holds in every lane.
    fn check_lanes(&mut self, lanes: u32, condition: u32, kind: TrapKind) -> Rule<()> {
        let condition = self.reduce(Op::All, lanes, condition)?;
        self.check(condition, kind)
    }

    fn reduce(&mut self, opcode: Op, lanes: u32, condition: u32) -> Rule<u32> {
        if lanes == 1 {
            return Ok(condition);
        }
        let boolean = self.words.class_type(Class::B1)?;
        Ok(self.op_ids(opcode, boolean, &[condition]))
    }

    fn select(&mut self, class: Class, lanes: u32, condition: u32, then: u32, otherwise: u32) -> Rule<u32> {
        let type_id = self.words.lanes_type(class, lanes)?;
        Ok(self.op_ids(Op::Select, type_id, &[condition, then, otherwise]))
    }

    /// The low bits of a narrow integer's 32, extended by its sign.
    fn normalized(&mut self, class: Class, lanes: u32, value: u32) -> Rule<u32> {
        if !class.is_integer() || class.bits() >= 32 {
            return Ok(value);
        }
        if class.is_signed() {
            let count = self.words.splat(Class::U32, lanes, u128::from(32 - class.bits()))?;
            let high = self.binary_op(Op::ShiftLeftLogical, class, lanes, value, count)?;
            return self.binary_op(Op::ShiftRightArithmetic, class, lanes, high, count);
        }
        let mask = self.words.splat(class, lanes, (1 << class.bits()) - 1)?;
        self.binary_op(Op::BitwiseAnd, class, lanes, value, mask)
    }

    /// The wrapped result of an addition, subtraction or multiplication, and where `is_checked` the lanes whose exact
    /// result does not fit.
    fn arithmetic(
        &mut self,
        opcode: Opcode,
        class: Class,
        lanes: u32,
        [left, right]: [u32; 2],
        is_checked: bool,
    ) -> Rule<(u32, Option<u32>)> {
        let (operation, is_add) = match opcode {
            Opcode::Add | Opcode::AddWrap | Opcode::AddOverflow => (Op::IAdd, true),
            Opcode::Subtract | Opcode::SubtractWrap | Opcode::SubtractOverflow => (Op::ISub, false),
            _ => (Op::IMul, false),
        };
        let raw = self.binary_op(operation, class, lanes, left, right)?;
        let result = self.normalized(class, lanes, raw)?;
        if !is_checked {
            return Ok((result, None));
        }
        if class.bits() < 32 {
            // 32 bits hold every exact result of 16, so it fits when bringing it back changed nothing.
            return Ok((result, Some(self.test(Op::INotEqual, lanes, raw, result)?)));
        }
        let zero = self.words.splat(class, lanes, 0)?;
        let overflows = match (operation, class.is_signed()) {
            (Op::IMul, is_signed) => {
                let one = self.words.splat(class, lanes, 1)?;
                let is_zero = self.test(Op::IEqual, lanes, left, zero)?;
                if is_signed {
                    // Divided back, but for -1, whose product overflows with the minimum alone.
                    let minus_one = self.words.splat(class, lanes, u128::MAX)?;
                    let minimum = self.words.splat(class, lanes, 1 << (class.bits() - 1))?;
                    let is_minus_one = self.test(Op::IEqual, lanes, left, minus_one)?;
                    let is_special = self.test(Op::LogicalOr, lanes, is_zero, is_minus_one)?;
                    let divisor = self.select(class, lanes, is_special, one, left)?;
                    let back = self.binary_op(Op::SDiv, class, lanes, result, divisor)?;
                    let differs = self.test(Op::INotEqual, lanes, back, right)?;
                    let is_general = self.not(lanes, is_special)?;
                    let general = self.test(Op::LogicalAnd, lanes, is_general, differs)?;
                    let is_minimum = self.test(Op::IEqual, lanes, right, minimum)?;
                    let negated = self.test(Op::LogicalAnd, lanes, is_minus_one, is_minimum)?;
                    self.test(Op::LogicalOr, lanes, general, negated)?
                } else {
                    let divisor = self.select(class, lanes, is_zero, one, left)?;
                    let back = self.binary_op(Op::UDiv, class, lanes, result, divisor)?;
                    let differs = self.test(Op::INotEqual, lanes, back, right)?;
                    let is_nonzero = self.not(lanes, is_zero)?;
                    self.test(Op::LogicalAnd, lanes, is_nonzero, differs)?
                }
            }
            (_, false) if is_add => self.test(Op::ULessThan, lanes, result, left)?,
            (_, false) => self.test(Op::ULessThan, lanes, left, right)?,
            (_, true) => {
                // The result's sign differs from the left operand's, and from the right's or its opposite's.
                let from_left = self.binary_op(Op::BitwiseXor, class, lanes, left, result)?;
                let other = if is_add { result } else { left };
                let from_right = self.binary_op(Op::BitwiseXor, class, lanes, right, other)?;
                let signs = self.binary_op(Op::BitwiseAnd, class, lanes, from_left, from_right)?;
                self.test(Op::SLessThan, lanes, signs, zero)?
            }
        };
        Ok((result, Some(overflows)))
    }

    /// The operand `id`, or where it is a constant whose check always fails one of `other`: the row behind that check
    /// never runs, and naga refuses a constant divisor of zero and a constant shift past the width all the same.
    fn operand_kept(
        &mut self,
        value: Value,
        (class, id): (Class, u32),
        holds: impl Fn(i128) -> bool,
        other: u128,
    ) -> Rule<u32> {
        let Some(constant) = constant_lanes(self.function(), value) else { return Ok(id) };
        if constant.iter().all(|lane| holds(*lane)) {
            return Ok(id);
        }
        self.words.splat(class, constant.len() as u32, other)
    }

    /// The truncating quotient, or the remainder with the dividend's sign. `OpSRem` of a negative operand is undefined
    /// in Vulkan, so the remainder is what the quotient leaves.
    fn divide(&mut self, is_remainder: bool, class: Class, lanes: u32, left: u32, right: u32) -> Rule<u32> {
        let opcode = if class.is_signed() { Op::SDiv } else { Op::UDiv };
        let quotient = self.binary_op(opcode, class, lanes, left, right)?;
        if !is_remainder {
            return Ok(quotient);
        }
        let whole = self.binary_op(Op::IMul, class, lanes, quotient, right)?;
        self.binary_op(Op::ISub, class, lanes, left, whole)
    }

    fn compare(&mut self, opcode: Opcode, class: Class, lanes: u32, left: u32, right: u32) -> Rule<u32> {
        let kind = if class.is_float() {
            0
        } else if class.is_boolean() {
            1
        } else if class.is_signed() {
            2
        } else {
            3
        };
        const FLOAT: usize = 0;
        let rows: [Op; 4] = match opcode {
            Opcode::Equal => [Op::FOrdEqual, Op::LogicalEqual, Op::IEqual, Op::IEqual],
            Opcode::NotEqual => [Op::FUnordNotEqual, Op::LogicalNotEqual, Op::INotEqual, Op::INotEqual],
            Opcode::CompareLess => [Op::FOrdLessThan, Op::Nop, Op::SLessThan, Op::ULessThan],
            Opcode::CompareLessEqual => [Op::FOrdLessThanEqual, Op::Nop, Op::SLessThanEqual, Op::ULessThanEqual],
            Opcode::CompareGreater => [Op::FOrdGreaterThan, Op::Nop, Op::SGreaterThan, Op::UGreaterThan],
            _ => [Op::FOrdGreaterThanEqual, Op::Nop, Op::SGreaterThanEqual, Op::UGreaterThanEqual],
        };
        debug_assert!(kind != FLOAT || class.is_float());
        if rows[kind] == Op::Nop {
            return Err("a boolean has no order".to_owned());
        }
        self.test(rows[kind], lanes, left, right)
    }

    /// Whether an integer lies in one of the ranges a `validated` load lists.
    pub fn is_in_ranges(&mut self, class: Class, value: u32, ranges: &[(u128, u128)]) -> Rule<u32> {
        let mut found = None;
        for (low, high) in ranges {
            let (low, high) = (self.words.constant(class, *low)?, self.words.constant(class, *high)?);
            let above = self.compare(Opcode::CompareGreaterEqual, class, 1, value, low)?;
            let below = self.compare(Opcode::CompareLessEqual, class, 1, value, high)?;
            let within = self.test(Op::LogicalAnd, 1, above, below)?;
            found = Some(self.both(Op::LogicalOr, 1, found, within)?);
        }
        found.ok_or_else(|| "a load is checked against no range".to_owned())
    }

    // ---------------------------------------------------------------------------------------------- conversions

    /// An integer's bits in another integer class's register, extended by the source's sign, not yet brought into a
    /// narrow target's range.
    fn width_change(&mut self, source: Class, target: Class, lanes: u32, value: u32) -> Rule<u32> {
        let (from, to) = (Words::held(source), Words::held(target));
        let mut value = value;
        let mut held = from;
        if from.bits() != to.bits() {
            held = match (to.bits(), from.is_signed()) {
                (64, true) => Class::S64,
                (64, false) => Class::U64,
                (_, true) => Class::S32,
                (_, false) => Class::U32,
            };
            let type_id = self.words.lanes_type(held, lanes)?;
            value = self.op_ids(if from.is_signed() { Op::SConvert } else { Op::UConvert }, type_id, &[value]);
        }
        if held != to {
            let type_id = self.words.lanes_type(to, lanes)?;
            value = self.op_ids(Op::Bitcast, type_id, &[value]);
        }
        Ok(value)
    }

    fn integer_to_integer(
        &mut self,
        opcode: Opcode,
        source: Class,
        target: Class,
        lanes: u32,
        value: u32,
    ) -> Rule<u32> {
        if opcode == Opcode::ConvertWrap {
            let changed = self.width_change(source, target, lanes, value)?;
            return self.normalized(target, lanes, changed);
        }
        let ((least, most), (low, high)) = (range_of(source), range_of(target));
        let mut value = value;
        let mut fits = None;
        for (is_needed, bound, inside, outside) in [
            (least < low, low, Opcode::CompareGreaterEqual, Opcode::CompareLess),
            (most > high, high, Opcode::CompareLessEqual, Opcode::CompareGreater),
        ] {
            if !is_needed {
                continue;
            }
            let bound = self.words.splat(source, lanes, bound as u128)?;
            if opcode == Opcode::ConvertSaturate {
                let is_outside = self.compare(outside, source, lanes, value, bound)?;
                value = self.select(source, lanes, is_outside, bound, value)?;
            } else {
                let is_inside = self.compare(inside, source, lanes, value, bound)?;
                fits = Some(self.both(Op::LogicalAnd, lanes, fits, is_inside)?);
            }
        }
        if let Some(fits) = fits {
            self.check_lanes(lanes, fits, TrapKind::Overflow)?;
        }
        if target.is_boolean() {
            let zero = self.words.splat(source, lanes, 0)?;
            return self.test(Op::INotEqual, lanes, value, zero);
        }
        self.width_change(source, target, lanes, value)
    }

    fn integer_to_float(&mut self, is_exact: bool, source: Class, target: Class, lanes: u32, value: u32) -> Rule<u32> {
        let type_id = self.words.lanes_type(target, lanes)?;
        let (there, back) =
            if source.is_signed() { (Op::ConvertSToF, Op::ConvertFToS) } else { (Op::ConvertUToF, Op::ConvertFToU) };
        let result = self.op_ids(there, type_id, &[value]);
        if is_exact {
            let (_, most) = range_of(source);
            let past = self.words.splat(target, lanes, float_bits(target, (most + 1) as f64))?;
            let is_below = self.compare(Opcode::CompareLess, target, lanes, result, past)?;
            let source_type = self.words.lanes_type(source, lanes)?;
            let returned = self.op_ids(back, source_type, &[result]);
            let is_same = self.test(Op::IEqual, lanes, returned, value)?;
            let fits = self.test(Op::LogicalAnd, lanes, is_below, is_same)?;
            self.check_lanes(lanes, fits, TrapKind::Overflow)?;
        }
        Ok(result)
    }

    fn float_to_integer(&mut self, opcode: Opcode, source: Class, target: Class, lanes: u32, value: u32) -> Rule<u32> {
        let float_type = self.words.lanes_type(source, lanes)?;
        let whole = match opcode {
            Opcode::ConvertRound => self.glsl(GlslStd450Op::RoundEven, float_type, &[value]),
            _ => self.glsl(GlslStd450Op::Trunc, float_type, &[value]),
        };
        // `whole` is an integer, so it fits from the minimum on and below the maximum plus one, both powers of two or 0.
        let (low, high) = range_of(target);
        let low = self.words.splat(source, lanes, float_bits(source, low as f64))?;
        let past = self.words.splat(source, lanes, float_bits(source, (high + 1) as f64))?;
        let is_above = self.compare(Opcode::CompareGreaterEqual, source, lanes, whole, low)?;
        let is_below = self.compare(Opcode::CompareLess, source, lanes, whole, past)?;
        let held = Words::held(target);
        let target_type = self.words.lanes_type(held, lanes)?;
        let convert = if held.is_signed() { Op::ConvertFToS } else { Op::ConvertFToU };
        if opcode == Opcode::ConvertSaturate {
            let converted = self.op_ids(convert, target_type, &[whole]);
            let (least, most) = range_of(target);
            let zero = self.words.splat(target, lanes, 0)?;
            let least = self.words.splat(target, lanes, least as u128)?;
            let most = self.words.splat(target, lanes, most as u128)?;
            let is_past = self.compare(Opcode::CompareGreaterEqual, source, lanes, whole, past)?;
            let is_under = self.compare(Opcode::CompareLess, source, lanes, whole, low)?;
            let result = self.select(target, lanes, is_above, converted, zero)?;
            let result = self.select(target, lanes, is_under, least, result)?;
            return self.select(target, lanes, is_past, most, result);
        }
        let mut fits = self.test(Op::LogicalAnd, lanes, is_above, is_below)?;
        if opcode == Opcode::Convert {
            let is_whole = self.compare(Opcode::Equal, source, lanes, whole, value)?;
            fits = self.test(Op::LogicalAnd, lanes, fits, is_whole)?;
        }
        self.check_lanes(lanes, fits, TrapKind::Overflow)?;
        Ok(self.op_ids(convert, target_type, &[whole]))
    }

    fn convert(&mut self, value: Value, instruction: &Instruction) -> Rule<()> {
        let function = self.function();
        let operand = Value(instruction.operands[0]);
        let source = function.value_type(operand).ok_or("a conversion reads no value")?;
        let (Some((source, lanes)), Some((target, _))) = (source.as_lanes(), instruction.type_word.as_lanes()) else {
            return Err("a conversion of an aggregate".to_owned());
        };
        if target == Class::F16 {
            return Err(HALF_RULE.to_owned());
        }
        let is_index = lanes == 1 && target == Class::U64 && source.is_integer() && source.bits() <= 32;
        if is_index && !self.words.is_wide {
            let operand = self.value(operand)?;
            return self.index_define(value, source, operand);
        }
        let type_id = self.words.lanes_type(target, lanes)?;
        let operand = self.value(operand)?;
        let opcode = instruction.opcode;
        let result = match (source.is_float(), target.is_float()) {
            // Held in 32 bits, which have every value of 16.
            _ if source == target || (source, target) == (Class::F16, Class::F32) => operand,
            (true, true) => {
                let narrowed = self.op_ids(Op::FConvert, type_id, &[operand]);
                if opcode == Opcode::Convert && target.bits() < source.bits() {
                    let source_type = self.words.lanes_type(source, lanes)?;
                    let back = self.op_ids(Op::FConvert, source_type, &[narrowed]);
                    let is_same = self.compare(Opcode::Equal, source, lanes, back, operand)?;
                    self.check_lanes(lanes, is_same, TrapKind::Overflow)?;
                }
                narrowed
            }
            (true, false) if target.is_boolean() => {
                return Err("a float is converted to a boolean".to_owned());
            }
            (true, false) => self.float_to_integer(opcode, source, target, lanes, operand)?,
            (false, _) if source.is_boolean() => {
                if target.is_boolean() {
                    operand
                } else {
                    let one = if target.is_float() { float_bits(target, 1.0) } else { 1 };
                    let one = self.words.splat(target, lanes, one)?;
                    let zero = self.words.splat(target, lanes, 0)?;
                    self.select(target, lanes, operand, one, zero)?
                }
            }
            (false, true) => {
                let is_exact = self.can_trap(function, instruction);
                self.integer_to_float(is_exact, source, target, lanes, operand)?
            }
            (false, false) => self.integer_to_integer(opcode, source, target, lanes, operand)?,
        };
        self.define(value, result, type_id);
        Ok(())
    }

    fn bitcast(&mut self, value: Value, instruction: &Instruction) -> Rule<()> {
        let operand = Value(instruction.operands[0]);
        let source = self.function().value_type(operand).ok_or("a bitcast reads no value")?;
        let (Some((from, from_lanes)), Some((to, lanes))) = (source.as_lanes(), instruction.type_word.as_lanes())
        else {
            return Err("a bitcast of an aggregate".to_owned());
        };
        if from == Class::F16 || to == Class::F16 {
            return Err(HALF_RULE.to_owned());
        }
        let type_id = self.words.lanes_type(to, lanes)?;
        let operand = self.value(operand)?;
        let result = if from == to {
            operand
        } else if from_lanes != lanes || from.is_boolean() || to.is_boolean() || from.bits() < 16 && !to.is_integer() {
            return Err("a shader reads a value's bits as another type of as many lanes alone".to_owned());
        } else if Words::held(from) == Words::held(to) {
            operand
        } else {
            self.op_ids(Op::Bitcast, type_id, &[operand])
        };
        let result = self.normalized(to, lanes, result)?;
        self.define(value, result, type_id);
        Ok(())
    }

    // ----------------------------------------------------------------------------------------------------- rows

    /// Every row that computes a value from values.
    pub fn number_write(&mut self, value: Value, instruction: &Instruction) -> Rule<()> {
        let function = self.function();
        let opcode = instruction.opcode;
        let [first, second] = instruction.operands.map(Value);
        if opcode.is_conversion() {
            return self.convert(value, instruction);
        }
        if opcode == Opcode::Bitcast {
            return self.bitcast(value, instruction);
        }
        let operand_type = function.value_type(first).ok_or("a row reads no value")?;
        let (class, lanes) = operand_type.as_lanes().ok_or("a row computes with an aggregate")?;
        if class == Class::F16 {
            return Err(HALF_RULE.to_owned());
        }
        let boolean = self.words.lanes_type(Class::B1, if opcode.is_compare() { lanes } else { 1 })?;
        if opcode.is_compare() {
            let result = match self.narrowed_pair(first, second)? {
                Some((left, right)) => self.compare(opcode, Class::U32, 1, left, right)?,
                None => {
                    let (left, right) = (self.value(first)?, self.value(second)?);
                    self.compare(opcode, class, lanes, left, right)?
                }
            };
            self.define(value, result, boolean);
            return Ok(());
        }
        let left = self.value(first)?;
        if matches!(opcode, Opcode::ReduceAnd | Opcode::ReduceOr) {
            let result = self.reduce(if opcode == Opcode::ReduceAnd { Op::All } else { Op::Any }, lanes, left)?;
            self.define(value, result, boolean);
            return Ok(());
        }
        let type_id = self.words.lanes_type(class, lanes)?;
        let result = match opcode {
            Opcode::BitNot if class.is_boolean() => self.not(lanes, left)?,
            Opcode::BitNot => {
                let flipped = self.op_ids(Op::Not, type_id, &[left]);
                self.normalized(class, lanes, flipped)?
            }
            Opcode::FloatNegate => self.op_ids(Op::FNegate, type_id, &[left]),
            Opcode::FloatMultiplyAdd => {
                let record = function.record(instruction).ok_or("a row's operands lie outside `extra`")?;
                let (factor, addend) = (self.value(Value(record[0]))?, self.value(Value(record[1]))?);
                self.glsl(GlslStd450Op::Fma, type_id, &[left, factor, addend])
            }
            Opcode::FloatAdd | Opcode::FloatSubtract | Opcode::FloatMultiply | Opcode::FloatDivide => {
                let right = self.value(second)?;
                let operation = match opcode {
                    Opcode::FloatAdd => Op::FAdd,
                    Opcode::FloatSubtract => Op::FSub,
                    Opcode::FloatMultiply => Op::FMul,
                    _ => Op::FDiv,
                };
                self.binary_op(operation, class, lanes, left, right)?
            }
            Opcode::BitAnd | Opcode::BitOr | Opcode::BitXor => {
                let right = self.value(second)?;
                let [bits, logical] = match opcode {
                    Opcode::BitAnd => [Op::BitwiseAnd, Op::LogicalAnd],
                    Opcode::BitOr => [Op::BitwiseOr, Op::LogicalOr],
                    _ => [Op::BitwiseXor, Op::LogicalNotEqual],
                };
                self.binary_op(if class.is_boolean() { logical } else { bits }, class, lanes, left, right)?
            }
            Opcode::Add
            | Opcode::Subtract
            | Opcode::Multiply
            | Opcode::AddWrap
            | Opcode::SubtractWrap
            | Opcode::MultiplyWrap => {
                let right = self.value(second)?;
                let is_checked = matches!(opcode, Opcode::Add | Opcode::Subtract | Opcode::Multiply);
                let (result, overflows) = self.arithmetic(opcode, class, lanes, [left, right], is_checked)?;
                if let Some(overflows) = overflows {
                    let fits = self.not(lanes, overflows)?;
                    self.check_lanes(lanes, fits, TrapKind::Overflow)?;
                }
                result
            }
            Opcode::AddOverflow | Opcode::SubtractOverflow | Opcode::MultiplyOverflow => {
                if lanes != 1 {
                    return Err("a vector's overflow is no one flag".to_owned());
                }
                let right = self.value(second)?;
                let (result, overflows) = self.arithmetic(opcode, class, lanes, [left, right], true)?;
                let overflows = overflows.ok_or("an overflow row computes no flag")?;
                let whole_type = self.shape_type_here(instruction.type_word)?;
                let whole = self.op_ids(Op::CompositeConstruct, whole_type, &[result, overflows]);
                return self.define_aggregate(value, instruction.type_word, whole);
            }
            Opcode::Divide | Opcode::Remainder | Opcode::DivideWrap | Opcode::RemainderWrap => {
                let mut right = self.value(second)?;
                if self.divides_plainly(function, second) {
                    let is_remainder = matches!(opcode, Opcode::Remainder | Opcode::RemainderWrap);
                    let result = self.divide(is_remainder, class, lanes, left, right)?;
                    self.define(value, result, type_id);
                    return Ok(());
                }
                let is_checked = matches!(opcode, Opcode::Divide | Opcode::Remainder);
                let one = self.words.splat(class, lanes, 1)?;
                let zero = self.words.splat(class, lanes, 0)?;
                let mut fits = vec![(self.test(Op::INotEqual, lanes, right, zero)?, TrapKind::Division)];
                if class.is_signed() {
                    let minus_one = self.words.splat(class, lanes, u128::MAX)?;
                    let minimum = self.words.splat(class, lanes, 1 << (class.bits() - 1))?;
                    let is_other = self.test(Op::INotEqual, lanes, right, minus_one)?;
                    let is_above = self.test(Op::INotEqual, lanes, left, minimum)?;
                    fits.push((self.test(Op::LogicalOr, lanes, is_other, is_above)?, TrapKind::Overflow));
                }
                for (fits, kind) in fits {
                    if is_checked {
                        self.check_lanes(lanes, fits, kind)?;
                    } else {
                        // By 1 the quotient is the first value and the remainder 0.
                        right = self.select(class, lanes, fits, right, one)?;
                    }
                }
                if is_checked {
                    right = self.operand_kept(second, (class, right), |lane| lane != 0, 1)?;
                }
                self.divide(matches!(opcode, Opcode::Remainder | Opcode::RemainderWrap), class, lanes, left, right)?
            }
            Opcode::ShiftLeft | Opcode::ShiftRight => {
                let right = self.value(second)?;
                let count_class = function.value_type(second).and_then(Type::lane).ok_or("a shift reads no count")?;
                let count = self.width_change(count_class, Class::U32, lanes, right)?;
                if self.can_trap(function, instruction) {
                    if count_class.bits() > 32 {
                        return Err("a shader's shift count has at most 32 bits".to_owned());
                    }
                    let bits = self.words.splat(Class::U32, lanes, u128::from(class.bits()))?;
                    let fits = self.test(Op::ULessThan, lanes, count, bits)?;
                    self.check_lanes(lanes, fits, TrapKind::Shift)?;
                }
                let bits = i128::from(class.bits());
                let count = self.operand_kept(second, (Class::U32, count), |lane| (0..bits).contains(&lane), 0)?;
                let operation = match (opcode, class.is_signed()) {
                    (Opcode::ShiftLeft, _) => Op::ShiftLeftLogical,
                    (_, true) => Op::ShiftRightArithmetic,
                    (_, false) => Op::ShiftRightLogical,
                };
                let shifted = self.binary_op(operation, class, lanes, left, count)?;
                self.normalized(class, lanes, shifted)?
            }
            _ => return Err(format!("a shader has no `{opcode}`")),
        };
        self.define(value, result, type_id);
        Ok(())
    }
}
