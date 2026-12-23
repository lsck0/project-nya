//! Every row that computes a value, built as a function from IR, run natively at `-O0` and `-O2` and compared with the
//! exact result computed here, over the edges of each class: least, greatest, zero, minus one, the width, NaN,
//! infinities and subnormals. A row over lanes runs as a scalar, as three lanes and as the most lanes its classes have.
//!
//! The rows are the functions of one module, `fn(operands: ptr, result: ptr)`, and a second module calls each over its
//! table of cases through its address, so no optimizer sees an operand. A case that traps runs in a forked child whose
//! handler of the trap's signal is C's `_exit`, which ends it with the signal's number and no core dump.

use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, module_generate};
use backend::ir::opcode::{AtomicOperation, MemoryOrdering, Opcode, TrapKind};
use backend::ir::{
    Class, FunctionBuilder, IrFunction, Module, SymbolKind, Symbols, Type, VECTOR_BYTES_MAX, Value, YIELD_SYMBOL,
};
use harness::sim::{Platform, ProcessOutput};

use crate::{executable_build, executable_run, exit_module};

/// The bytes of an operand's and of the result's place, the widest vector's.
const PLACE_BYTES: usize = VECTOR_BYTES_MAX as usize;
/// The places of a case's record: whether it traps, then its operands.
const RECORD_PLACES: usize = 4;
const PLACE: Type = Type::vector(Class::U8, PLACE_BYTES as u32);
const POINTER: Type = Type::class(Class::Pointer);
/// The signals `llvm.trap` raises: SIGILL on x86_64 and riscv64, SIGTRAP on aarch64.
const TRAP_SIGNALS: [u32; 2] = [4, 5];

type Build = Box<dyn Fn(&mut FunctionBuilder, &[Value], u32) -> Value>;
type Evaluate = Box<dyn Fn(&[u128]) -> Option<u128>>;

/// One row at its classes: how it is built, its exact result, `None` for a trap, and its cases.
struct Row {
    name: String,
    operands: Vec<Class>,
    result: Class,
    build: Build,
    evaluate: Evaluate,
    cases: Vec<Vec<u128>>,
    /// The result's NaN is one bit pattern, not any.
    exact_nan: bool,
    /// Takes vectors, lane by lane.
    lanes: bool,
}

fn typed(class: Class, lanes: u32) -> Type {
    if lanes == 1 { Type::class(class) } else { Type::vector(class, lanes) }
}

fn mask(class: Class) -> u128 {
    u128::MAX >> (128 - class.bits())
}

fn sign_extend(class: Class, bits: u128) -> i128 {
    let shift = 128 - class.bits();
    ((bits << shift) as i128) >> shift
}

/// An integer's value as its sign and magnitude, so every class compares in one domain.
fn integer(class: Class, bits: u128) -> (bool, u128) {
    let value = sign_extend(class, bits);
    if class.is_signed() && value < 0 { (true, value.unsigned_abs()) } else { (false, bits) }
}

/// The bits of a signed magnitude as `class`, `None` when it does not hold it.
fn integer_bits(class: Class, (negative, magnitude): (bool, u128)) -> Option<u128> {
    let greatest = if class.is_signed() { mask(class) >> 1 } else { mask(class) };
    if !negative || magnitude == 0 {
        return (magnitude <= greatest).then_some(magnitude);
    }
    (class.is_signed() && magnitude <= greatest + 1).then(|| magnitude.wrapping_neg() & mask(class))
}

/// `$body` with `$type` the Rust integer of a class.
macro_rules! with_integer {
    ($class:expr, $type:ident => $body:expr) => {
        match $class {
            Class::U8 => {
                type $type = u8;
                $body
            }
            Class::U16 => {
                type $type = u16;
                $body
            }
            Class::U32 => {
                type $type = u32;
                $body
            }
            Class::U64 => {
                type $type = u64;
                $body
            }
            Class::U128 => {
                type $type = u128;
                $body
            }
            Class::S8 => {
                type $type = i8;
                $body
            }
            Class::S16 => {
                type $type = i16;
                $body
            }
            Class::S32 => {
                type $type = i32;
                $body
            }
            Class::S64 => {
                type $type = i64;
                $body
            }
            Class::S128 => {
                type $type = i128;
                $body
            }
            other => panic!("{} is no integer", other.name()),
        }
    };
}

#[expect(clippy::unnecessary_cast, reason = "one of the types the macro names is `u128` itself")]
fn integer_binary(class: Class, opcode: Opcode, left: u128, right: u128) -> Option<u128> {
    let result = with_integer!(class, T => {
        let (left, right) = (left as T, right as T);
        match opcode {
            Opcode::Add => left.checked_add(right).map(|value| value as u128),
            Opcode::Subtract => left.checked_sub(right).map(|value| value as u128),
            Opcode::Multiply => left.checked_mul(right).map(|value| value as u128),
            Opcode::AddWrap => Some(left.wrapping_add(right) as u128),
            Opcode::SubtractWrap => Some(left.wrapping_sub(right) as u128),
            Opcode::MultiplyWrap => Some(left.wrapping_mul(right) as u128),
            Opcode::Divide => left.checked_div(right).map(|value| value as u128),
            Opcode::Remainder => left.checked_rem(right).map(|value| value as u128),
            Opcode::BitAnd => Some((left & right) as u128),
            Opcode::BitOr => Some((left | right) as u128),
            Opcode::BitXor => Some((left ^ right) as u128),
            other => panic!("{} is no integer row", other.name()),
        }
    });
    result.map(|bits| bits & mask(class))
}

fn compared(opcode: Opcode, order: Option<std::cmp::Ordering>) -> u128 {
    u128::from(match opcode {
        Opcode::Equal => order.is_some_and(std::cmp::Ordering::is_eq),
        Opcode::NotEqual => !order.is_some_and(std::cmp::Ordering::is_eq),
        Opcode::CompareLess => order.is_some_and(std::cmp::Ordering::is_lt),
        Opcode::CompareLessEqual => order.is_some_and(std::cmp::Ordering::is_le),
        Opcode::CompareGreater => order.is_some_and(std::cmp::Ordering::is_gt),
        _ => order.is_some_and(std::cmp::Ordering::is_ge),
    })
}

/// A float's value, exact in an `f64` for each class.
fn float(class: Class, bits: u128) -> f64 {
    match class {
        Class::F16 => {
            let bits = bits as u16;
            let (exponent, fraction) = (i32::from(bits >> 10 & 0x1f), f64::from(bits & 0x3ff));
            let magnitude = match exponent {
                0 => fraction * 2f64.powi(-24),
                0x1f if fraction == 0.0 => f64::INFINITY,
                0x1f => f64::NAN,
                _ => (fraction + 1024.0) * 2f64.powi(exponent - 25),
            };
            if bits >> 15 == 1 { -magnitude } else { magnitude }
        }
        Class::F32 => f64::from(f32::from_bits(bits as u32)),
        _ => f64::from_bits(bits as u64),
    }
}

/// The bits of `value` rounded once to `class`.
fn float_bits(class: Class, value: f64) -> u128 {
    match class {
        Class::F16 => {
            let sign = if value.is_sign_negative() { 0x8000 } else { 0 };
            let magnitude = value.abs();
            if value.is_nan() {
                return 0x7e00;
            }
            // The unit of the last place, a subnormal's the least normal one's.
            let exponent = ((magnitude.to_bits() >> 52) as i32 - 1023).max(-14);
            let units = (magnitude * 2f64.powi(10 - exponent.min(20))).round_ties_even() as u128;
            let bits = if exponent > 15 { 0x7c00 } else { ((exponent + 14) as u128 * 0x400 + units).min(0x7c00) };
            sign | bits
        }
        Class::F32 => u128::from((value as f32).to_bits()),
        _ => u128::from(value.to_bits()),
    }
}

/// An integer rounded once to a float class; an `f16` through an `f64` rounded to odd is not needed, since every
/// integer past 2^53 is an infinity to it.
fn integer_float_bits(source: Class, bits: u128, target: Class) -> u128 {
    with_integer!(source, T => {
        let value = bits as T;
        match target {
            Class::F32 => u128::from((value as f32).to_bits()),
            target => float_bits(target, value as f64),
        }
    })
}

/// An integral float as a signed magnitude.
fn float_integer(value: f64) -> Option<(bool, u128)> {
    (value.abs() < 2f64.powi(128) && value.trunc() == value).then_some((value < 0.0, value.abs() as u128))
}

/// The exact result of a conversion row, `None` for its trap.
fn converted(opcode: Opcode, source: Class, target: Class, bits: u128) -> Option<u128> {
    match (source.is_float(), target.is_float()) {
        (false, false) => {
            let value = if source.is_integer() { integer(source, bits) } else { (false, bits) };
            match opcode {
                Opcode::ConvertWrap => Some(bits & mask(target)),
                Opcode::ConvertSaturate => Some(integer_bits(target, value).unwrap_or(match (value.0, target) {
                    (true, target) if !target.is_signed() => 0,
                    (true, target) => 1 << (target.bits() - 1),
                    (false, target) => mask(target) >> u32::from(target.is_signed()),
                })),
                _ if target.is_boolean() => (value.1 <= 1 && !value.0).then_some(value.1),
                _ => integer_bits(target, value),
            }
        }
        (false, true) => {
            let result = integer_float_bits(source, bits, target);
            let exact = float_integer(float(target, result)) == Some(integer(source, bits));
            (opcode == Opcode::ConvertRound || exact).then_some(result)
        }
        (true, true) => {
            let value = float(source, bits);
            let result = float_bits(target, value);
            let exact = value.is_nan() || float(target, result) == value;
            (opcode == Opcode::ConvertRound || exact).then_some(result)
        }
        (true, false) => {
            let value = float(source, bits);
            let integral = match opcode {
                Opcode::ConvertRound => value.round_ties_even(),
                Opcode::Convert => value,
                _ => value.trunc(),
            };
            let exact = float_integer(integral).and_then(|value| integer_bits(target, value));
            if opcode != Opcode::ConvertSaturate || exact.is_some() {
                return exact;
            }
            let greatest = mask(target) >> u32::from(target.is_signed());
            let least = if target.is_signed() { 1 << (target.bits() - 1) } else { 0 };
            Some(if value.is_nan() {
                0
            } else if value > 0.0 {
                greatest
            } else {
                least
            })
        }
    }
}

fn integer_edges(class: Class) -> Vec<u128> {
    let width = u128::from(class.bits());
    let least = if class.is_signed() { 1 << (width - 1) } else { 0 };
    let greatest = mask(class) >> u32::from(class.is_signed());
    let mut edges = vec![0, 1, 3, mask(class), greatest, least, least + 1, width - 1, width & mask(class)];
    edges.sort_unstable();
    edges.dedup();
    edges
}

/// Both zeros, one, the least and greatest subnormal and normal, infinities, NaNs of either kind, halves for ties and
/// the edges of every integer class.
fn float_edges(class: Class) -> Vec<u128> {
    let fraction = match class {
        Class::F16 => 10,
        Class::F32 => 23,
        _ => 52,
    };
    let infinity = (mask(class) >> 1) & !((1u128 << fraction) - 1);
    let mut magnitudes = vec![
        0,
        1,
        (1 << fraction) - 1,
        1 << fraction,
        infinity - 1,
        infinity,
        infinity | 1 << (fraction - 1),
        infinity | 1,
    ];
    let mut numbers = vec![0.5, 1.0, 1.5, 2.5, 3.0, 0.1, 254.5, 255.5, 1025.0, 65504.0, 16777217.0];
    for bits in [7, 8, 15, 16, 31, 32, 63, 64, 127, 128] {
        numbers.extend([2f64.powi(bits), 2f64.powi(bits) - 1.0, 2f64.powi(bits) + 1.0]);
    }
    magnitudes.extend(numbers.into_iter().map(|number| float_bits(class, number)));
    let sign = 1u128 << (class.bits() - 1);
    let mut edges: Vec<u128> = magnitudes.iter().flat_map(|magnitude| [*magnitude, *magnitude | sign]).collect();
    edges.sort_unstable();
    edges.dedup();
    edges
}

fn edges(class: Class) -> Vec<u128> {
    match class {
        class if class.is_float() => float_edges(class),
        class if class.is_boolean() => vec![0, 1],
        class => integer_edges(class),
    }
}

/// Few enough of a class's edges that every pair and triple of them is a case.
fn edges_few(class: Class) -> Vec<u128> {
    if !class.is_float() {
        return edges(class);
    }
    let sign = 1u128 << (class.bits() - 1);
    let infinity = float_bits(class, f64::INFINITY);
    let least_normal = if class == Class::F32 { 1 << 23 } else { 1 << 52 };
    let mut few = vec![infinity, infinity | sign, infinity + 1, float_bits(class, 1.5), float_bits(class, -3.0)];
    few.extend([0, sign, 1, sign | 1, least_normal, infinity - 1, sign | (infinity - 1), float_bits(class, 0.1)]);
    few
}

fn pairs(left: &[u128], right: &[u128]) -> Vec<Vec<u128>> {
    left.iter().flat_map(|left| right.iter().map(|right| vec![*left, *right])).collect()
}

/// A row whose every operand and result is one class, over every pair of its edges.
fn pair_row(opcode: Opcode, class: Class, result: Class, evaluate: Evaluate) -> Row {
    Row {
        name: format!("{}_{}", opcode.name(), class.name()),
        operands: vec![class; 2],
        result,
        build: Box::new(move |builder, operands, lanes| match opcode.is_compare() {
            true => builder.compare(opcode, operands[0], operands[1]),
            false => builder.binary(opcode, typed(class, lanes), operands[0], operands[1]),
        }),
        evaluate,
        cases: pairs(&edges_few(class), &edges_few(class)),
        exact_nan: false,
        lanes: class != Class::Pointer,
    }
}

const COMPARES: [Opcode; 6] = [
    Opcode::Equal,
    Opcode::NotEqual,
    Opcode::CompareLess,
    Opcode::CompareLessEqual,
    Opcode::CompareGreater,
    Opcode::CompareGreaterEqual,
];

fn integer_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for class in Class::INTEGERS.iter().copied() {
        for opcode in [
            Opcode::Add,
            Opcode::Subtract,
            Opcode::Multiply,
            Opcode::AddWrap,
            Opcode::SubtractWrap,
            Opcode::MultiplyWrap,
            Opcode::Divide,
            Opcode::Remainder,
            Opcode::BitAnd,
            Opcode::BitOr,
            Opcode::BitXor,
        ] {
            let evaluate = move |operands: &[u128]| integer_binary(class, opcode, operands[0], operands[1]);
            rows.push(pair_row(opcode, class, class, Box::new(evaluate)));
        }
        for opcode in COMPARES {
            let evaluate = move |operands: &[u128]| {
                let order = if class.is_signed() {
                    sign_extend(class, operands[0]).cmp(&sign_extend(class, operands[1]))
                } else {
                    operands[0].cmp(&operands[1])
                };
                Some(compared(opcode, Some(order)))
            };
            rows.push(pair_row(opcode, class, Class::B1, Box::new(evaluate)));
        }
        for (opcode, wrapping, checked) in [
            (Opcode::AddOverflow, Opcode::AddWrap, Opcode::Add),
            (Opcode::SubtractOverflow, Opcode::SubtractWrap, Opcode::Subtract),
            (Opcode::MultiplyOverflow, Opcode::MultiplyWrap, Opcode::Multiply),
        ] {
            for field in 0..2 {
                let result = if field == 0 { class } else { Class::B1 };
                let evaluate: Evaluate = Box::new(move |operands| match field {
                    0 => integer_binary(class, wrapping, operands[0], operands[1]),
                    _ => Some(u128::from(integer_binary(class, checked, operands[0], operands[1]).is_none())),
                });
                let mut row = pair_row(opcode, class, result, evaluate);
                row.name = format!("{}_{field}", row.name);
                row.lanes = false;
                row.build = Box::new(move |builder, operands, _| {
                    let tuple = tuple_layout(builder, class);
                    let pair = builder.binary(opcode, tuple, operands[0], operands[1]);
                    let place = builder.field(tuple, pair, field);
                    builder.load(Type::class(result), place)
                });
                rows.push(row);
            }
        }
        for opcode in [Opcode::ShiftLeft, Opcode::ShiftRight] {
            for count in [class, Class::U8, Class::S32] {
                let evaluate = move |operands: &[u128]| {
                    let (value, count) = (operands[0], operands[1]);
                    (count < u128::from(class.bits())).then(|| match opcode {
                        Opcode::ShiftLeft => value << count & mask(class),
                        _ if class.is_signed() => (sign_extend(class, value) >> count) as u128 & mask(class),
                        _ => value >> count,
                    })
                };
                rows.push(Row {
                    name: format!("{}_{}_{}", opcode.name(), class.name(), count.name()),
                    operands: vec![class, count],
                    result: class,
                    build: Box::new(move |builder, operands, lanes| {
                        builder.binary(opcode, typed(class, lanes), operands[0], operands[1])
                    }),
                    evaluate: Box::new(evaluate),
                    cases: pairs(&edges(class), &edges(count)),
                    exact_nan: false,
                    lanes: true,
                });
            }
        }
    }
    rows
}

/// The layout of the tuple `(T, b1)`.
fn tuple_layout(builder: &mut FunctionBuilder, class: Class) -> Type {
    let size = class.bytes();
    let fields = [(0, Type::class(class)), (u64::from(size), Type::class(Class::B1))];
    builder.layout_add(u64::from(size * 2), size, &fields)
}

fn unary_row(opcode: Opcode, source: Class, target: Class, evaluate: Evaluate) -> Row {
    Row {
        name: format!("{}_{}_{}", opcode.name(), source.name(), target.name()),
        operands: vec![source],
        result: target,
        build: Box::new(move |builder, operands, lanes| builder.unary(opcode, typed(target, lanes), operands[0])),
        evaluate,
        cases: edges(source).into_iter().map(|value| vec![value]).collect(),
        exact_nan: false,
        lanes: source != Class::Pointer && target != Class::Pointer,
    }
}

fn boolean_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for opcode in [Opcode::BitAnd, Opcode::BitOr, Opcode::BitXor] {
        let evaluate = move |operands: &[u128]| {
            Some(match opcode {
                Opcode::BitAnd => operands[0] & operands[1],
                Opcode::BitOr => operands[0] | operands[1],
                _ => operands[0] ^ operands[1],
            })
        };
        rows.push(pair_row(opcode, Class::B1, Class::B1, Box::new(evaluate)));
    }
    for class in [Class::B1, Class::B8] {
        for opcode in [Opcode::Equal, Opcode::NotEqual] {
            let evaluate = move |operands: &[u128]| Some(compared(opcode, operands[0].partial_cmp(&operands[1])));
            rows.push(pair_row(opcode, class, Class::B1, Box::new(evaluate)));
        }
    }
    for class in Class::INTEGERS.iter().copied().chain([Class::B1]) {
        rows.push(unary_row(Opcode::BitNot, class, class, Box::new(move |operands| Some(!operands[0] & mask(class)))));
    }
    let mut check =
        unary_row(Opcode::Check, Class::B1, Class::B1, Box::new(|operands| (operands[0] == 1).then_some(1)));
    check.lanes = false;
    check.build = Box::new(|builder, operands, _| {
        builder.check(operands[0], TrapKind::Bounds, None);
        operands[0]
    });
    rows.push(check);
    rows
}

fn float_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    for class in [Class::F32, Class::F64] {
        for opcode in [Opcode::FloatAdd, Opcode::FloatSubtract, Opcode::FloatMultiply, Opcode::FloatDivide] {
            let evaluate = move |operands: &[u128]| {
                macro_rules! compute {
                    ($type:ident, $bits:ident) => {{
                        let (left, right) =
                            ($type::from_bits(operands[0] as $bits), $type::from_bits(operands[1] as $bits));
                        u128::from(
                            match opcode {
                                Opcode::FloatAdd => left + right,
                                Opcode::FloatSubtract => left - right,
                                Opcode::FloatMultiply => left * right,
                                _ => left / right,
                            }
                            .to_bits(),
                        )
                    }};
                }
                Some(if class == Class::F32 { compute!(f32, u32) } else { compute!(f64, u64) })
            };
            rows.push(pair_row(opcode, class, class, Box::new(evaluate)));
        }
        for opcode in COMPARES {
            let evaluate = move |operands: &[u128]| {
                Some(compared(opcode, float(class, operands[0]).partial_cmp(&float(class, operands[1]))))
            };
            rows.push(pair_row(opcode, class, Class::B1, Box::new(evaluate)));
        }
        let sign = 1u128 << (class.bits() - 1);
        let mut negate =
            unary_row(Opcode::FloatNegate, class, class, Box::new(move |operands| Some(operands[0] ^ sign)));
        negate.exact_nan = true;
        rows.push(negate);
        rows.push(multiply_add_row(class));
    }
    rows
}

/// `float_multiply_add` over every triple of its edges and over random ones whose product and addend are near each
/// other, where cancellation and ties are, and near the least and greatest exponents.
fn multiply_add_row(class: Class) -> Row {
    let few = edges_few(class);
    let mut cases: Vec<Vec<u128>> = Vec::new();
    for pair in pairs(&few, &few) {
        cases.extend(few.iter().map(|addend| [pair.as_slice(), &[*addend]].concat()));
    }
    let (fraction, bias) = if class == Class::F32 { (23, 127) } else { (52, 1023) };
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for round in 0..3000u32 {
        let mut value = |exponent: i64| {
            // Few significant bits make ties, and all of them the general case.
            let keep = [0, fraction / 2, fraction - 1, fraction][next() as usize % 4];
            let significand = u128::from(next()) & ((1 << fraction) - 1) & !((1u128 << (fraction - keep)) - 1);
            let exponent = exponent.clamp(0, 2 * bias) as u128;
            u128::from(next() & 1) << (class.bits() - 1) | exponent << fraction | significand
        };
        let spread = i64::from(round % 7) - 3;
        let center = [bias, bias / 2, bias / 2 + spread, 3 * bias / 2 + spread][round as usize % 4];
        let far = [0, 1, -1, fraction, -fraction, 2 * fraction + spread, -2 * fraction + spread][round as usize % 7];
        cases.push(vec![value(center), value(center + spread), value(2 * center - bias + far)]);
    }
    Row {
        name: format!("float_multiply_add_{}", class.name()),
        operands: vec![class; 3],
        result: class,
        build: Box::new(move |builder, operands, lanes| {
            builder.float_multiply_add(typed(class, lanes), operands[0], operands[1], operands[2])
        }),
        evaluate: Box::new(move |operands| {
            Some(if class == Class::F32 {
                let [left, right, addend] = [0, 1, 2].map(|index| f32::from_bits(operands[index] as u32));
                u128::from(left.mul_add(right, addend).to_bits())
            } else {
                let [left, right, addend] = [0, 1, 2].map(|index| f64::from_bits(operands[index] as u64));
                u128::from(left.mul_add(right, addend).to_bits())
            })
        }),
        cases,
        exact_nan: false,
        lanes: true,
    }
}

fn conversion_rows() -> Vec<Row> {
    let numbers: Vec<Class> = Class::INTEGERS.iter().chain(Class::FLOATS).copied().collect();
    let mut rows = Vec::new();
    for source in numbers.iter().copied() {
        for target in numbers.iter().copied() {
            let mut opcodes = vec![Opcode::Convert];
            match (source.is_float(), target.is_float()) {
                (false, false) if target.bits() < source.bits() => {
                    opcodes.extend([Opcode::ConvertWrap, Opcode::ConvertSaturate]);
                }
                (false, false) => opcodes.push(Opcode::ConvertSaturate),
                (_, true) => opcodes.push(Opcode::ConvertRound),
                (true, false) => {
                    opcodes.extend([Opcode::ConvertRound, Opcode::ConvertTruncate, Opcode::ConvertSaturate]);
                }
            }
            for opcode in opcodes {
                let evaluate = move |operands: &[u128]| converted(opcode, source, target, operands[0]);
                rows.push(unary_row(opcode, source, target, Box::new(evaluate)));
            }
        }
    }
    for (source, target) in [
        (Class::B1, Class::B8),
        (Class::B8, Class::B1),
        (Class::B8, Class::U64),
        (Class::U8, Class::B8),
        (Class::S32, Class::B8),
        (Class::U16, Class::B1),
    ] {
        let evaluate = move |operands: &[u128]| converted(Opcode::Convert, source, target, operands[0]);
        rows.push(unary_row(Opcode::Convert, source, target, Box::new(evaluate)));
    }
    let same_bits = [
        (Class::F16, Class::U16),
        (Class::U16, Class::F16),
        (Class::F32, Class::S32),
        (Class::U32, Class::F32),
        (Class::F64, Class::U64),
        (Class::S64, Class::F64),
        (Class::U128, Class::S128),
        (Class::Pointer, Class::U64),
        (Class::U64, Class::Pointer),
    ];
    for (source, target) in same_bits {
        let mut row = unary_row(Opcode::Bitcast, source, target, Box::new(|operands| Some(operands[0])));
        row.exact_nan = true;
        rows.push(row);
    }
    rows
}

/// Places, constants, validated loads and atomics: each writes its operand to memory of its own and reads it back.
fn memory_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    let scalars: Vec<Class> = Class::ALL.iter().copied().filter(|class| *class != Class::Void).collect();
    for class in scalars {
        // Through a field of a local, a copy of it, and the second element of an array.
        let mut row = unary_row(Opcode::Copy, class, class, Box::new(|operands| Some(operands[0])));
        row.exact_nan = true;
        row.build = Box::new(move |builder, operands, lanes| {
            let value_type = typed(class, lanes);
            let align = class.bytes() * lanes.next_power_of_two();
            let size = u64::from(align);
            let layout = builder.layout_add(size * 2, align, &[(0, Type::class(Class::B8)), (size, value_type)]);
            let pair = builder.layout_add(size * 4, align, &[(0, layout), (size * 2, layout)]);
            let (from, array) = (builder.local(layout), builder.local(pair));
            let boolean = builder.integer(Class::B8, 1);
            builder.store(Type::class(Class::B8), from, boolean);
            let field = builder.field(layout, from, 1);
            builder.store(value_type, field, operands[0]);
            let one = builder.integer(Class::U64, 1);
            let element = builder.element(layout, array, one);
            builder.copy(layout, element, from);
            let field = builder.field(layout, element, 1);
            builder.load(value_type, field)
        });
        rows.push(row);
        for value in edges(class).into_iter().filter(|value| class != Class::Pointer || *value == 0) {
            let mut row = unary_row(Opcode::Const, class, class, Box::new(move |_| Some(value)));
            row.name = format!("const_{}_{value:x}", class.name());
            row.operands.clear();
            row.cases = vec![Vec::new()];
            row.exact_nan = true;
            row.build = Box::new(move |builder, _, lanes| match lanes {
                1 => builder.integer(class, value),
                lanes => builder.vector(class, &vec![value; lanes as usize]),
            });
            rows.push(row);
        }
    }
    for (class, ranges) in [
        (Class::B8, vec![(0, 1)]),
        (Class::U8, vec![(0, 2), (7, 7), (200, 255)]),
        (Class::U32, vec![(0, 0xd7ff), (0xe000, 0x10_ffff)]),
        (Class::S64, vec![(0, 5)]),
        (Class::Pointer, vec![(1, u128::from(u64::MAX))]),
    ] {
        let valid = ranges.clone();
        let evaluate = move |operands: &[u128]| {
            valid.iter().any(|(low, high)| (low..=high).contains(&&operands[0])).then_some(operands[0])
        };
        let mut row = unary_row(Opcode::Load, class, class, Box::new(evaluate));
        row.name = format!("load_validated_{}", class.name());
        let bytes = if class == Class::B8 { vec![0, 1, 2, 255] } else { edges(class) };
        let bounds = ranges.iter().flat_map(|(low, high)| [*low, high.wrapping_add(1) & mask(class), *high]);
        row.cases = bytes.into_iter().chain(bounds.filter(|_| class != Class::B8)).map(|value| vec![value]).collect();
        // The operand crosses as raw bytes, which only the load under test may give their class.
        let raw = if class == Class::B8 { Class::U8 } else { class };
        row.operands = vec![raw];
        row.build = Box::new(move |builder, operands, lanes| {
            let place = builder.local(typed(raw, lanes));
            builder.store(typed(raw, lanes), place, operands[0]);
            builder.load_validated(typed(class, lanes), place, &ranges)
        });
        rows.push(row);
    }
    rows.extend(atomic_rows());
    rows
}

fn atomic_rows() -> Vec<Row> {
    let mut rows = Vec::new();
    let orderings = MemoryOrdering::ALL;
    // The widest atomic every host has without a lock is 64 bits.
    for class in Class::INTEGERS.iter().copied().chain([Class::Pointer]).filter(|class| class.bits() <= 64) {
        for ordering in orderings.iter().copied() {
            for operation in AtomicOperation::ALL.iter().copied() {
                if class == Class::Pointer && operation != AtomicOperation::Exchange {
                    continue;
                }
                let updated = move |operands: &[u128]| {
                    let opcode = match operation {
                        AtomicOperation::Exchange => return Some(operands[1]),
                        AtomicOperation::Add => Opcode::AddWrap,
                        AtomicOperation::Subtract => Opcode::SubtractWrap,
                        AtomicOperation::BitAnd => Opcode::BitAnd,
                        AtomicOperation::BitOr => Opcode::BitOr,
                        AtomicOperation::BitXor => Opcode::BitXor,
                    };
                    integer_binary(class, opcode, operands[0], operands[1])
                };
                for held in [true, false] {
                    let evaluate: Evaluate =
                        if held { Box::new(|operands| Some(operands[0])) } else { Box::new(updated) };
                    let mut row = pair_row(Opcode::AtomicRmw, class, class, evaluate);
                    row.name = format!("{}_{}_{}_{held}", row.name, operation.name(), ordering.name());
                    row.lanes = false;
                    row.build = Box::new(move |builder, operands, _| {
                        let place = builder.local(Type::class(class));
                        let store = if ordering.orders_store() { ordering } else { MemoryOrdering::Release };
                        let load = if ordering.orders_load() { ordering } else { MemoryOrdering::Acquire };
                        builder.atomic_store(class, place, operands[0], store);
                        let before = builder.atomic_rmw(operation, class, place, operands[1], ordering);
                        builder.fence(ordering);
                        let after = builder.atomic_load(class, place, load);
                        if held { before } else { after }
                    });
                    rows.push(row);
                }
            }
            for part in ["held", "stored", "after"] {
                let failure = if ordering.orders_load() { ordering } else { MemoryOrdering::Sequential };
                let evaluate = move |operands: &[u128]| {
                    let equal = operands[0] == operands[1];
                    Some(match part {
                        "held" => operands[0],
                        "stored" => u128::from(equal),
                        _ if equal => operands[2],
                        _ => operands[0],
                    })
                };
                let result = if part == "stored" { Class::B1 } else { class };
                let mut row = pair_row(Opcode::CompareExchange, class, result, Box::new(evaluate));
                row.name = format!("{}_{part}_{}", row.name, ordering.name());
                row.operands.push(class);
                for case in &mut row.cases {
                    case.push(!case[0] & mask(class));
                }
                row.lanes = false;
                row.build = Box::new(move |builder, operands, _| {
                    let place = builder.local(Type::class(class));
                    builder.store(Type::class(class), place, operands[0]);
                    let tuple = tuple_layout(builder, class);
                    let values = [operands[1], operands[2]];
                    let pair =
                        builder.compare_exchange(Opcode::CompareExchange, tuple, place, values, [ordering, failure]);
                    if part == "after" {
                        return builder.load(Type::class(class), place);
                    }
                    let field = builder.field(tuple, pair, u32::from(part == "stored"));
                    builder.load(Type::class(result), field)
                });
                rows.push(row);
            }
        }
    }
    rows
}

/// One function of the rows' module, a row at a lane count, with its cases as operand places and expected lanes.
struct RowFunction {
    row: Row,
    lanes: u32,
    /// Each lane's operands, by case.
    cases: Vec<Vec<Vec<u128>>>,
}

impl RowFunction {
    fn expected(&self, case: &[Vec<u128>]) -> Option<Vec<u128>> {
        case.iter().map(|lane| (self.row.evaluate)(lane)).collect()
    }
}

/// The lane counts a row runs at: one, three, and the most every one of its classes has.
fn lane_counts(row: &Row) -> Vec<u32> {
    if !row.lanes {
        return vec![1];
    }
    let widest = row.operands.iter().chain([&row.result]).map(|class| class.bytes()).max().unwrap_or(1);
    let mut counts = vec![1, 3, VECTOR_BYTES_MAX / widest];
    counts.dedup();
    counts
}

/// A row's scalar cases dealt to vectors: those that hold in order, then a trapping one in the first and in the last
/// lane of vectors whose others hold.
fn vector_cases(row: &Row, lanes: u32) -> Vec<Vec<Vec<u128>>> {
    if lanes == 1 {
        return row.cases.iter().map(|case| vec![case.clone()]).collect();
    }
    let (holding, trapping): (Vec<_>, Vec<_>) =
        row.cases.iter().cloned().partition(|case| (row.evaluate)(case).is_some());
    let lanes = lanes as usize;
    let mut cases: Vec<Vec<Vec<u128>>> = Vec::new();
    for start in (0..holding.len()).step_by(lanes).take(200) {
        cases.push((0..lanes).map(|lane| holding[(start + lane) % holding.len()].clone()).collect());
    }
    if let (Some(first), Some(vector)) = (trapping.first(), cases.first().cloned()) {
        for (lane, trapped) in [(0, first), (lanes - 1, &trapping[trapping.len() - 1])] {
            let mut vector = vector.clone();
            vector[lane] = trapped.clone();
            cases.push(vector);
        }
    }
    cases
}

/// `fn(operands: ptr, result: ptr)`: loads the operands, applies the row and stores its result.
fn row_function(function: &RowFunction, builder: &mut FunctionBuilder) {
    let (operands_place, result_place) = (builder.parameter(0), builder.parameter(1));
    let mut operands = Vec::new();
    for (index, class) in function.row.operands.iter().enumerate() {
        let index = builder.integer(Class::U64, index as u128);
        let place = builder.element(PLACE, operands_place, index);
        operands.push(builder.load(typed(*class, function.lanes), place));
    }
    let value = (function.row.build)(builder, &operands, function.lanes);
    builder.store(typed(function.row.result, function.lanes), result_place, value);
    builder.return_value(None);
}

/// `fn(records: ptr, count: u64, row: ptr)`: runs each record and writes its result's place, for one that traps the
/// status its child ended with.
fn cases_function(symbols: &mut Symbols) -> IrFunction {
    let symbol = symbols.add(SymbolKind::Function, b"cases.run");
    let mut c_symbol = |name: &str| symbols.add(SymbolKind::CFunction, name.as_bytes());
    let [fork, waitpid, signal, leave, write] = ["fork", "waitpid", "signal", "_exit", "write"].map(&mut c_symbol);
    let (word, signed) = (Type::class(Class::U64), Type::class(Class::S32));
    let mut builder = FunctionBuilder::new(symbol, &[POINTER, word, POINTER], Type::VOID);
    let (records, count, row) = (builder.parameter(0), builder.parameter(1), builder.parameter(2));
    let result = builder.local(PLACE);
    let record_layout = record_layout(&mut builder, 1);
    let zero = builder.integer(Class::U64, 0);
    let one = builder.integer(Class::U64, 1);
    let [head, body, forked, direct, child, parent, print, done] = std::array::from_fn(|_| builder.label());
    builder.jump(head.block(), &[zero]);

    builder.label_begin(head, &[word]);
    let index = builder.argument(0);
    let more = builder.compare(Opcode::CompareLess, index, count);
    builder.branch(more, (body.block(), &[]), (done.block(), &[]));

    builder.label_begin(body, &[]);
    let record = builder.element(record_layout, records, index);
    let operands = builder.element(PLACE, record, one);
    let blank = builder.vector(Class::U8, &[0; PLACE_BYTES]);
    builder.store(PLACE, result, blank);
    let traps = builder.load(word, record);
    let traps = builder.compare(Opcode::NotEqual, traps, zero);
    builder.branch(traps, (forked.block(), &[]), (direct.block(), &[]));

    builder.label_begin(direct, &[]);
    builder.call_value(row, Type::VOID, &[operands, result]);
    builder.jump(print.block(), &[]);

    builder.label_begin(forked, &[]);
    let callee = builder.address(fork);
    let process = builder.call_c(callee, signed, &[]);
    let none = builder.integer(Class::S32, 0);
    let is_child = builder.compare(Opcode::Equal, process, none);
    builder.branch(is_child, (child.block(), &[]), (parent.block(), &[]));

    builder.label_begin(child, &[]);
    let leave = builder.address(leave);
    for number in TRAP_SIGNALS {
        let callee = builder.address(signal);
        let number = builder.integer(Class::S32, u128::from(number));
        builder.call_c(callee, POINTER, &[number, leave]);
    }
    builder.call_value(row, Type::VOID, &[operands, result]);
    builder.call_c(leave, Type::VOID, &[none]);
    builder.jump(print.block(), &[]);

    builder.label_begin(parent, &[]);
    let callee = builder.address(waitpid);
    builder.call_c(callee, signed, &[process, result, none]);
    builder.jump(print.block(), &[]);

    builder.label_begin(print, &[]);
    let callee = builder.address(write);
    let output = builder.integer(Class::S32, 1);
    let size = builder.integer(Class::U64, PLACE_BYTES as u128);
    builder.call_c(callee, Type::class(Class::S64), &[output, result, size]);
    let next = builder.binary(Opcode::Add, word, index, one);
    builder.jump(head.block(), &[next]);

    builder.label_begin(done, &[]);
    builder.return_value(None);
    builder.finish()
}

/// The layout of `count` case records.
fn record_layout(builder: &mut FunctionBuilder, count: usize) -> Type {
    let fields: Vec<(u64, Type)> =
        (0..count * RECORD_PLACES).map(|index| ((index * PLACE_BYTES) as u64, PLACE)).collect();
    builder.layout_add((count * RECORD_PLACES * PLACE_BYTES) as u64, PLACE_BYTES as u32, &fields)
}

fn lanes_bytes(class: Class, lanes: impl Iterator<Item = u128>) -> Vec<u8> {
    let mut bytes: Vec<u8> =
        lanes.flat_map(|value| value.to_le_bytes().into_iter().take(class.bytes() as usize)).collect();
    bytes.resize(PLACE_BYTES, 0);
    bytes
}

fn case_record(function: &RowFunction, case: &[Vec<u128>]) -> Vec<u8> {
    let traps = u128::from(function.expected(case).is_none());
    let mut record = lanes_bytes(Class::U64, [traps].into_iter());
    for (index, class) in function.row.operands.iter().enumerate() {
        record.extend(lanes_bytes(*class, case.iter().map(|lane| lane[index])));
    }
    record.resize(RECORD_PLACES * PLACE_BYTES, 0);
    record
}

/// The module of the rows and the module whose entry runs them all.
fn modules(name: &str, functions: &[RowFunction]) -> [Module; 2] {
    let row_name = |index: usize| format!("{name}_rows.f{index}");
    let mut symbols = Symbols::default();
    let rows = functions
        .iter()
        .enumerate()
        .map(|(index, function)| {
            let symbol = symbols.add(SymbolKind::Function, row_name(index).as_bytes());
            let mut builder = FunctionBuilder::new(symbol, &[POINTER; 2], Type::VOID);
            row_function(function, &mut builder);
            builder.finish()
        })
        .collect();
    let rows = Module { name: format!("{name}_rows"), symbols, functions: rows, entry: None };

    let mut symbols = Symbols::default();
    let cases = cases_function(&mut symbols);
    let main = symbols.add(SymbolKind::Function, format!("{name}.main").as_bytes());
    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    for (index, function) in functions.iter().enumerate() {
        let records: Vec<u8> = function.cases.iter().flat_map(|case| case_record(function, case)).collect();
        let layout = record_layout(&mut builder, function.cases.len());
        let records = builder.constant(layout, &records, &[]);
        // An aggregate's value is its address, which a field at offset zero gives as a `ptr`.
        let records = builder.field(layout, records, 0);
        let count = builder.integer(Class::U64, function.cases.len() as u128);
        let row = symbols.add(SymbolKind::Function, row_name(index).as_bytes());
        let row = builder.address(row);
        builder.call(cases.symbol, Type::VOID, &[records, count, row]);
    }
    builder.return_value(None);
    let driver = Module { name: name.to_owned(), symbols, functions: vec![cases, builder.finish()], entry: Some(1) };
    [rows, driver]
}

/// Why a case's place is not its expected result, `None` when it is.
fn mismatch(function: &RowFunction, case: &[Vec<u128>], place: &[u8]) -> Option<String> {
    let Some(expected) = function.expected(case) else {
        let status = u32::from_le_bytes([place[0], place[1], place[2], place[3]]);
        let trapped = TRAP_SIGNALS.iter().any(|signal| status == signal << 8);
        return (!trapped).then(|| format!("traps, not status {status:#x}"));
    };
    let class = function.row.result;
    let width = class.bytes() as usize;
    let mut found: Vec<u128> = place
        .chunks(width)
        .map(|bytes| bytes.iter().rev().fold(0, |value, byte| value << 8 | u128::from(*byte)))
        .collect();
    for (found, expected) in found.iter_mut().zip(&expected) {
        let any_nan = class.is_float() && !function.row.exact_nan && float(class, *expected).is_nan();
        if any_nan && float(class, *found).is_nan() {
            *found = *expected;
        }
    }
    let beyond_is_zero = found[expected.len()..].iter().all(|lane| *lane == 0);
    (found[..expected.len()] != expected[..] || !beyond_is_zero).then(|| format!("{expected:x?}, not {found:x?}"))
}

/// The options of `-O0` and of `-O2`, by name.
fn levels() -> [(&'static str, CodegenOptions); 2] {
    [("debug", CodegenOptions::host()), ("release", CodegenOptions::release())]
}

/// Builds `rows` at every lane count they take, runs them at both levels and compares each case.
fn rows_run(name: &str, rows: fn() -> Vec<Row>) {
    let functions: Vec<RowFunction> = [1, 3, VECTOR_BYTES_MAX]
        .iter()
        .enumerate()
        .flat_map(|(position, _)| {
            rows().into_iter().filter_map(move |row| {
                let lanes = *lane_counts(&row).get(position)?;
                let cases = vector_cases(&row, lanes);
                (!cases.is_empty()).then_some(RowFunction { row, lanes, cases })
            })
        })
        .collect();
    let modules = modules(name, &functions).map(Arc::new);
    for (level, options) in levels() {
        let objects = modules
            .each_ref()
            .map(|module| module_generate(module, &options).unwrap_or_else(|error| panic!("{level}: {error}")));
        let executable = executable_build(&Platform::real(), &format!("{name}_{level}"), &objects);
        let output = executable_run(&executable, None);
        let places: Vec<&[u8]> = output.stdout.chunks(PLACE_BYTES).collect();
        let count: usize = functions.iter().map(|function| function.cases.len()).sum();
        let mut failures = Vec::new();
        let mut position = 0;
        for function in &functions {
            for case in &function.cases {
                let Some(place) = places.get(position) else { break };
                if let Some(message) = mismatch(function, case, place) {
                    failures.push(format!("{} x{} of {case:x?} gives {message}", function.row.name, function.lanes));
                }
                position += 1;
            }
        }
        let shown = failures.iter().take(40).cloned().collect::<Vec<_>>().join("\n");
        assert!(failures.is_empty(), "{level}: {} of {count} cases\n{shown}", failures.len());
        assert_eq!(places.len(), count, "{level}: every case wrote its result, exit {:?}", output.code);
    }
}

#[test]
fn integer_rows_give_the_exact_result() {
    rows_run("row_integer", integer_rows);
}

#[test]
fn boolean_rows_give_the_exact_result() {
    rows_run("row_boolean", boolean_rows);
}

#[test]
fn float_rows_give_the_exact_result() {
    rows_run("row_float", float_rows);
}

#[test]
fn conversion_rows_give_the_exact_result() {
    rows_run("row_conversion", conversion_rows);
}

#[test]
fn memory_rows_give_the_exact_result() {
    rows_run("row_memory", memory_rows);
}

// ------------------------------------------------------------------------------------- control flow

/// What `module` does at each level.
fn module_levels_run(module: Module) -> Vec<(&'static str, ProcessOutput)> {
    let module = Arc::new(module);
    let run = |(level, options): (&'static str, CodegenOptions)| {
        let object = module_generate(&module, &options).unwrap_or_else(|error| panic!("{level}: {error}"));
        let executable = executable_build(&Platform::real(), &format!("{}_{level}", module.name), &[object]);
        (level, executable_run(&executable, Some(256)))
    };
    levels().into_iter().map(run).collect()
}

/// `fn(index: u32)` calls `putchar` with it, so a run's output is the order it went through.
fn mark_function(symbols: &mut Symbols, name: &str) -> IrFunction {
    let symbol = symbols.add(SymbolKind::Function, name.as_bytes());
    let putchar = symbols.add(SymbolKind::CFunction, b"putchar");
    let mut builder = FunctionBuilder::new(symbol, &[Type::class(Class::U32)], Type::VOID);
    let index = builder.unary(Opcode::Convert, Type::class(Class::S32), builder.parameter(0));
    let callee = builder.address(putchar);
    builder.call_c(callee, Type::class(Class::S32), &[index]);
    builder.return_value(None);
    builder.finish()
}

#[test]
fn yields_reach_the_scheduler_with_their_sites_in_order() {
    let mut scheduler = None;
    let mut module = exit_module("control_yield", |builder, symbols| {
        scheduler = Some(mark_function(symbols, YIELD_SYMBOL));
        for site in b"abc" {
            builder.yield_point(u32::from(*site));
        }
        builder.integer(Class::S32, 0)
    });
    module.functions.extend(scheduler);
    for (level, output) in module_levels_run(module) {
        assert_eq!(output.stdout, b"abc", "{level}");
    }
}

#[test]
fn yield_of_an_empty_scheduler_stays() {
    let mut scheduler = None;
    let mut module = exit_module("control_yield_empty", |builder, symbols| {
        let symbol = symbols.add(SymbolKind::Function, YIELD_SYMBOL.as_bytes());
        let mut empty = FunctionBuilder::new(symbol, &[Type::class(Class::U32)], Type::VOID);
        empty.return_value(None);
        scheduler = Some(empty.finish());
        builder.yield_point(1);
        builder.integer(Class::S32, 0)
    });
    module.functions.extend(scheduler);
    let options = CodegenOptions { text: true, ..CodegenOptions::release() };
    let text = module_generate(&Arc::new(module), &options).expect("it generates").text.expect("text was asked");
    assert_eq!(text.matches("call void @__nya_yield(").count(), 1, "{text}");
}

/// Ten million tail calls run on 256 KiB of stack, an aggregate parameter passed on and the aggregate result written
/// where the first caller wants it.
#[test]
fn tail_calls_keep_one_frame() {
    let word = Type::class(Class::U64);
    let mut countdown = None;
    let mut module = exit_module("control_tail", |builder, symbols| {
        let symbol = symbols.add(SymbolKind::Function, b"control_tail.countdown");
        let layout = |builder: &mut FunctionBuilder| builder.layout_add(16, 8, &[(0, word), (8, word)]);
        let mut callee = FunctionBuilder::new(symbol, &[Type::layout(0), word], Type::layout(0));
        let pair = layout(&mut callee);
        let (step, count) = (callee.parameter(0), callee.parameter(1));
        let (zero, one) = (callee.integer(Class::U64, 0), callee.integer(Class::U64, 1));
        let (done, more) = (callee.label(), callee.label());
        let finished = callee.compare(Opcode::Equal, count, zero);
        callee.branch(finished, (done.block(), &[]), (more.block(), &[]));
        callee.label_begin(done, &[]);
        callee.return_value(Some(step));
        callee.label_begin(more, &[]);
        let rest = callee.binary(Opcode::Subtract, word, count, one);
        callee.tail_call(symbol, &[step, rest]);
        countdown = Some(callee.finish());

        let own = layout(builder);
        assert_eq!(own, pair);
        let step: Vec<u8> = [7u64, 35].iter().flat_map(|value| value.to_le_bytes()).collect();
        let step = builder.constant(own, &step, &[]);
        let count = builder.integer(Class::U64, 10_000_000);
        let result = builder.call(symbol, own, &[step, count]);
        let fields = [0, 1].map(|index| {
            let place = builder.field(own, result, index);
            builder.load(word, place)
        });
        let sum = builder.binary(Opcode::Add, word, fields[0], fields[1]);
        builder.unary(Opcode::Convert, Type::class(Class::S32), sum)
    });
    module.functions.extend(countdown);
    for (level, output) in module_levels_run(module) {
        assert_eq!(output.code, Some(42), "{level}");
    }
}

/// Two nested `defer`s run innermost first on the exit that falls out of the scope and on the early one, each exit its
/// own expansion.
#[test]
fn cleanup_edges_run_each_defer_on_every_exit() {
    let mut mark = None;
    let mut run = None;
    let mut module = exit_module("control_cleanup", |builder, symbols| {
        let marker = mark_function(symbols, "control_cleanup.mark");
        let mark_symbol = marker.symbol;
        mark = Some(marker);
        let symbol = symbols.add(SymbolKind::Function, b"control_cleanup.run");
        let mut callee = FunctionBuilder::new(symbol, &[Type::class(Class::B8)], Type::VOID);
        let put = |builder: &mut FunctionBuilder, text: u8| {
            let text = builder.integer(Class::U32, u128::from(text));
            builder.call(mark_symbol, Type::VOID, &[text]);
        };
        let labels: [_; 7] = std::array::from_fn(|_| callee.label());
        let [outer_body, inner_body, early, late, early_outer, late_outer, done] = labels;
        let outer = callee.cleanup_scope_begin();
        callee.jump(outer_body.block(), &[]);
        callee.label_begin(outer_body, &[]);
        let inner = callee.cleanup_scope_begin();
        callee.jump(inner_body.block(), &[]);
        callee.label_begin(inner_body, &[]);
        let leaves = callee.unary(Opcode::Convert, Type::class(Class::B1), callee.parameter(0));
        callee.branch(leaves, (early.block(), &[]), (late.block(), &[]));
        for (block, next, text) in [(early, early_outer, b'e'), (late, late_outer, b'l')] {
            callee.cleanup_begin(inner, block, &[]);
            put(&mut callee, text);
            callee.jump(next.block(), &[]);
            callee.cleanup_begin(outer, next, &[]);
            put(&mut callee, b'o');
            callee.jump(done.block(), &[]);
        }
        callee.label_begin(done, &[]);
        put(&mut callee, b'.');
        callee.return_value(None);
        run = Some(callee.finish());
        for early in [1, 0] {
            let early = builder.integer(Class::B8, early);
            builder.call(symbol, Type::VOID, &[early]);
        }
        builder.integer(Class::S32, 0)
    });
    module.functions.extend([mark, run].into_iter().flatten());
    for (level, output) in module_levels_run(module) {
        assert_eq!(output.stdout, b"eo.lo.", "{level}");
    }
}

/// A union's variants lie over each other, one of three lanes and one without a payload among them, so a result is
/// the bytes returned and no variant's own copy of them; a vector result comes back through a call too.
#[test]
fn results_come_back_whole() {
    let (wide, narrow) = (Type::vector(Class::U32, 4), Type::vector(Class::U32, 3));
    let mut made = Vec::new();
    let mut module = exit_module("control_results", |builder, symbols| {
        let fields = [(0, wide), (0, narrow), (0, Type::VOID)];
        let union = symbols.add(SymbolKind::Function, b"control_results.union");
        let mut callee = FunctionBuilder::new(union, &[wide], Type::layout(0));
        let layout = callee.layout_add(16, 16, &fields);
        let same = symbols.add(SymbolKind::Function, b"control_results.same");
        let passed = callee.call(same, layout, &[callee.parameter(0)]);
        callee.return_value(Some(passed));
        made.push(callee.finish());

        let mut callee = FunctionBuilder::new(same, &[wide], Type::layout(0));
        let layout = callee.layout_add(16, 16, &fields);
        let bytes: Vec<u8> = [1u32, 2, 3, 36].iter().flat_map(|value| value.to_le_bytes()).collect();
        let constant = callee.constant(layout, &bytes, &[]);
        callee.return_value(Some(constant));
        made.push(callee.finish());

        let own = builder.layout_add(16, 16, &fields);
        let lanes = builder.vector(Class::U32, &[1, 2, 3, 36]);
        let result = builder.call(union, own, &[lanes]);
        let place = builder.field(own, result, 0);
        let result = builder.load(wide, place);

        let doubled = symbols.add(SymbolKind::Function, b"control_results.doubled");
        let mut callee = FunctionBuilder::new(doubled, &[wide], wide);
        let sum = callee.binary(Opcode::Add, wide, callee.parameter(0), callee.parameter(0));
        callee.return_value(Some(sum));
        made.push(callee.finish());
        let result = builder.call(doubled, wide, &[result]);
        let expected = builder.vector(Class::U32, &[2, 4, 6, 72]);
        let equal = builder.compare(Opcode::Equal, result, expected);
        let equal = builder.unary(Opcode::ReduceAnd, Type::class(Class::B1), equal);
        builder.unary(Opcode::Convert, Type::class(Class::S32), equal)
    });
    module.functions.extend(made);
    for (level, output) in module_levels_run(module) {
        assert_eq!(output.code, Some(1), "{level}: every lane came back");
    }
}
