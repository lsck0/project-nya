//! The conversions and the floats of `codegen_llvm/number.rs`, as rows run natively and compared with the exact result,
//! `ir/rows.rs`.

use std::collections::BTreeSet;

use backend::ir::opcode::Opcode;
use backend::ir::{Class, Module, Symbols, Type, Value};
use harness::sim::Platform;

use super::{RowsModule, fastisel_fallbacks, generate_one, is_trap_report_atomic, opcode_module};
use crate::ir::rows::{
    COMPARES, Row, compared, edges_few, float, float_bits, float_integer, integer, integer_bits, integer_float_bits,
    mask, pair_row, pairs, rows_run, typed, unary_row,
};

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

#[test]
fn float_rows_give_the_exact_result() {
    rows_run("row_float", float_rows);
}

#[test]
fn conversion_rows_give_the_exact_result() {
    rows_run("row_conversion", conversion_rows);
}

/// A target without a fused multiply-add gets the module's own, since LLVM would call the host's libm, R-042.
#[test]
fn multiply_add_never_calls_a_libm() {
    let object = generate_one(opcode_module(Opcode::FloatMultiplyAdd)).expect("it generates");
    let named = |name: &[u8]| object.bytes.windows(name.len()).any(|window| window == name);
    assert!(!named(b"\0fma\0") && !named(b"\0fmaf\0"), "the object names libm's `fma`");
}

/// The instructions no FastISel of LLVM 23.1.7 selects out of the scalar float rows, per triple: each opcode, the types
/// it converts from and the ones it converts to, or a whole instruction where it converts nothing.
type Refused = (&'static str, &'static [&'static str], &'static [&'static str]);
const FLOATS: &[&str] = &["float", "double"];
const NARROW: &[&str] = &["i8", "i16"];
const WHOLE: &[&str] = &["i32", "i64"];
const REFUSED_NARROW: &[Refused] = &[("fptosi", FLOATS, NARROW), ("fptoui", FLOATS, NARROW)];
const REFUSED_FROM_INTEGERS: &[Refused] =
    &[("fptoui", FLOATS, WHOLE), ("sitofp", NARROW, FLOATS), ("uitofp", NARROW, FLOATS), ("uitofp", WHOLE, FLOATS)];
const REFUSED_FUSED: &[Refused] = &[("call", &["llvm.fma.f32", "llvm.fma.f64"], &[])];
const REFUSED_BETWEEN_FLOATS: &[Refused] =
    &[("fcmp one", &["double"], &[]), ("fpext", &["float"], &["double"]), ("fptrunc", &["double"], &["float"])];
const REFUSED: [(&str, &[&[Refused]]); 3] = [
    ("x86_64-unknown-linux-gnu", &[REFUSED_NARROW, REFUSED_FROM_INTEGERS]),
    ("aarch64-unknown-linux-gnu", &[REFUSED_NARROW, REFUSED_FUSED]),
    ("wasm64-unknown-unknown", &[REFUSED_NARROW, REFUSED_FROM_INTEGERS, REFUSED_BETWEEN_FLOATS]),
];

/// The instruction a FastISel remark quotes, without its values: `fptoui float to i8`, `fcmp one double`,
/// `call llvm.fma.f32`.
fn remark_instruction(remark: &str) -> String {
    let (_, quoted) = remark.split_once(" = ").expect("a remark quotes an instruction with a result");
    let (quoted, _) = quoted.split_once(" (in function: ").expect("a remark names its function");
    if let Some((_, callee)) = quoted.split_once(" @") {
        return format!("call {}", callee.split('(').next().unwrap_or_default());
    }
    let words = quoted.split_whitespace().filter(|word| !word.starts_with('%'));
    words.collect::<Vec<_>>().join(" ")
}

/// Every scalar float and conversion row of classes of 64 bits or fewer but `f16` falls back on the instructions of
/// `REFUSED` and no other, TODO.md's question on R-294, so an LLVM that selects one more is seen here. The module's own
/// fused multiply-add, which a target without the instruction calls, computes on 128 bits, whose rows fall back, and is
/// left out, as the atomics of the trap report are.
#[test]
fn scalar_float_rows_fall_back_on_the_listed_instructions_alone() {
    let platform = Platform::real();
    let is_scalar = |class: &Class| !matches!(class, Class::B1 | Class::F16) && class.bits() <= 64;
    for (triple, refused) in REFUSED {
        let mut functions = RowsModule { symbols: Symbols::default(), functions: Vec::new() };
        for row in float_rows().into_iter().chain(conversion_rows()) {
            if !row.operands.iter().chain([&row.result]).all(is_scalar) {
                continue;
            }
            let parameters: Vec<Type> = row.operands.iter().copied().map(Type::class).collect();
            functions.function(&row.name, &parameters, Type::class(row.result), |builder, _| {
                let operands: Vec<Value> =
                    (0..row.operands.len() as u32).map(|index| builder.parameter(index)).collect();
                (row.build)(builder, &operands, 1)
            });
        }
        let RowsModule { symbols, functions } = functions;
        let module = Module { name: "float_rows".to_owned(), symbols, functions, entry: None };
        let found: BTreeSet<String> = fastisel_fallbacks(&platform, triple, module)
            .iter()
            .filter(|(remark, _)| !remark.contains("(in function: __nya_float_multiply_add_"))
            .filter(|(remark, _)| !is_trap_report_atomic(remark))
            .map(|(remark, _)| remark_instruction(remark))
            .collect();
        let mut listed = BTreeSet::new();
        for (opcode, sources, targets) in refused.iter().copied().flatten() {
            for source in *sources {
                if targets.is_empty() {
                    listed.insert(format!("{opcode} {source}"));
                }
                listed.extend(targets.iter().map(|target| format!("{opcode} {source} to {target}")));
            }
        }
        assert_eq!(found, listed, "{triple}");
    }
}
