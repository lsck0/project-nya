//! `crates/frontend/src/interpret/scalar.rs`, through the bytecode of one intrinsic: floats whose bits are the same on
//! every host, R-042, the fused multiply-add, and the conversions of COMPILER_SPEC's opcode table.

use std::sync::Arc;

use frontend::database::{Database, Instance};
use frontend::interpret::{Bytecode, Cause, Code, Functions, Limits, Value, arguments_join, evaluate};
use frontend::lang::{Intrinsic, Operation, Scalar, TrapKind};
use fuzz::generate_body::{database_of, declared};
use harness::sim::{Random, Seed, SeededTest, seeded_run};

/// A program whose every function is one intrinsic.
struct Alone(Arc<Bytecode>);

impl Functions for Alone {
    fn code(&self, _: Instance) -> Code {
        Code::Bytecode(Arc::clone(&self.0))
    }
}

/// Runs intrinsics over scalars' bits.
struct Bench {
    database: Database,
}

impl Bench {
    fn new() -> Self {
        Self { database: database_of("scope main;\n\nconst f := fn() -> u32 {\n    return 0;\n};\n") }
    }

    fn run(&self, operation: Operation, operand: Scalar, target: Scalar, operands: &[u128]) -> Result<u128, TrapKind> {
        let bytecode = Bytecode::of_intrinsic(Intrinsic { operation, operand, target });
        let bytes: Vec<Vec<Option<u8>>> = operands
            .iter()
            .zip(&bytecode.parameters)
            .map(|(bits, class)| bits.to_le_bytes()[..class.size() as usize].iter().map(|&byte| Some(byte)).collect())
            .collect();
        let arguments = arguments_join(&bytecode, &bytes).expect("the operands are the intrinsic's");
        let f = declared(&self.database, "f");
        let evaluation = evaluate(&self.database, &Alone(Arc::new(bytecode)), f, &arguments, Limits::BUILD);
        match evaluation.outcome.as_ref().map(Value::bytes) {
            Ok(bytes) => {
                let mut bits = [0; 16];
                bits[..bytes.len()].copy_from_slice(bytes);
                Ok(u128::from_le_bytes(bits))
            }
            Err(failure) => match failure.cause {
                Cause::Trap(kind) => Err(kind),
                cause => panic!("{cause:?}"),
            },
        }
    }

    fn double(&self, operation: Operation, operands: &[f64]) -> u64 {
        let operands: Vec<u128> = operands.iter().map(|value| u128::from(value.to_bits())).collect();
        self.run(operation, Scalar::F64, Scalar::F64, &operands).expect("no float operation traps") as u64
    }
}

const NAN: u64 = 0x7ff8_0000_0000_0000;

#[test]
fn a_float_operation_rounds_once_and_gives_the_one_nan() {
    let bench = Bench::new();
    let tiny = f64::from_bits(1);
    for (operation, operands, expected) in [
        (Operation::FloatAdd, [0.1, 0.2], (0.1f64 + 0.2).to_bits()),
        (Operation::FloatSubtract, [f64::MIN_POSITIVE, tiny], f64::MIN_POSITIVE.to_bits() - 1),
        (Operation::FloatMultiply, [tiny, 0.5], 0),
        (Operation::FloatMultiply, [f64::MAX, 2.0], f64::INFINITY.to_bits()),
        (Operation::FloatDivide, [1.0, -0.0], f64::NEG_INFINITY.to_bits()),
        (Operation::FloatDivide, [0.0, 0.0], NAN),
        (Operation::FloatSubtract, [f64::INFINITY, f64::INFINITY], NAN),
        (Operation::FloatAdd, [f64::from_bits(0xfff0_0000_0000_0123), 1.0], NAN),
    ] {
        assert_eq!(bench.double(operation, &operands), expected, "{operation:?} {operands:?}");
    }
    assert_eq!(bench.double(Operation::FloatNegate, &[0.0]), (-0.0f64).to_bits());
    assert_eq!(bench.double(Operation::FloatNegate, &[f64::NAN]), NAN);
    let compared = |operation, left: f64, right: f64| {
        let operands = [u128::from(left.to_bits()), u128::from(right.to_bits())];
        bench.run(operation, Scalar::F64, Scalar::F64, &operands)
    };
    assert_eq!(compared(Operation::Equal, 0.0, -0.0), Ok(1));
    assert_eq!(compared(Operation::Equal, f64::NAN, f64::NAN), Ok(0));
    assert_eq!(compared(Operation::NotEqual, f64::NAN, f64::NAN), Ok(1));
    assert_eq!(compared(Operation::CompareGreaterEqual, f64::NAN, 0.0), Ok(0));
}

/// The exact result's low bits, whichever the sign, and never a trap but for the smallest value negated, R-116.
#[test]
fn a_wrapping_operation_and_bit_not_keep_the_low_bits_at_every_edge() {
    let bench = Bench::new();
    for scalar in Scalar::INTEGERS.iter().copied() {
        let mask = u128::MAX >> (128 - scalar.bits());
        let top = 1 << (scalar.bits() - 1);
        let edges = [0, 1, 2, top - 1, top, top + 1, mask - 1, mask];
        for left in edges {
            assert_eq!(bench.run(Operation::BitNot, scalar, scalar, &[left]), Ok(mask - left), "~{left} in {scalar}");
            if scalar.is_signed() {
                let negated = if left == top { Err(TrapKind::Overflow) } else { Ok(left.wrapping_neg() & mask) };
                assert_eq!(bench.run(Operation::Negate, scalar, scalar, &[left]), negated, "-{left} in {scalar}");
            }
            for right in edges {
                for (operation, exact) in [
                    (Operation::AddWrap, left.wrapping_add(right)),
                    (Operation::SubtractWrap, left.wrapping_sub(right)),
                    (Operation::MultiplyWrap, left.wrapping_mul(right)),
                ] {
                    let found = bench.run(operation, scalar, scalar, &[left, right]);
                    assert_eq!(found, Ok(exact & mask), "{scalar}.{} of {left} and {right}", operation.name());
                }
            }
        }
    }
}

/// A float near the edges the multiply-add meets: any bits, a small one, or one whose exponent is close to 1's.
fn bits_random(random: &mut Random, scalar: Scalar) -> u128 {
    let (stored, bias) = if scalar == Scalar::F32 { (23, 127) } else { (52, 1023) };
    let sign = u128::from(random.below(2)) << (scalar.bits() - 1);
    let fraction = match random.below(3) {
        0 => 0,
        1 => u128::from(random.below(4)),
        _ => u128::from(random.next_u64()) & ((1 << stored) - 1),
    };
    let exponent = match random.below(4) {
        0 => u128::from(random.below(2 * bias + 2)),
        1 => u128::from(random.below(3)),
        2 => u128::from(bias / 2 + random.below(4)),
        _ => u128::from(bias - 60 + random.below(120)),
    };
    sign | exponent << stored | fraction
}

/// The fused multiply-add is the interpreter's own, so it is held to the host's correctly rounded one here.
#[test]
fn a_multiply_add_rounds_once() {
    let bench = Bench::new();
    let test = SeededTest::new("frontend", "interpret::scalar::a_multiply_add_rounds_once", 50_000);
    seeded_run(&test, |seed: Seed| {
        let mut random = Random::from_seed(seed);
        for scalar in [Scalar::F32, Scalar::F64] {
            let operands = [0; 3].map(|_: u128| bits_random(&mut random, scalar));
            let found = bench.run(Operation::FloatMultiplyAdd, scalar, scalar, &operands);
            let expected = if scalar == Scalar::F32 {
                let [left, right, added] = operands.map(|bits| f32::from_bits(bits as u32));
                let value = left.mul_add(right, added);
                if value.is_nan() { 0x7fc0_0000 } else { u128::from(value.to_bits()) }
            } else {
                let [left, right, added] = operands.map(|bits| f64::from_bits(bits as u64));
                let value = left.mul_add(right, added);
                if value.is_nan() { u128::from(NAN) } else { u128::from(value.to_bits()) }
            };
            if found != Ok(expected) {
                return Err(format!("{scalar} {operands:x?}: {found:x?}, not {expected:x}"));
            }
        }
        Ok(())
    });
}

#[test]
fn a_conversion_is_exact_rounded_truncated_or_saturated() {
    use Operation::{Convert, ConvertRound, ConvertSaturate, ConvertTruncate};
    use Scalar::{F32, F64, S8, S32, U8, U64, U128};
    let bench = Bench::new();
    let of = |value: f64| u128::from(value.to_bits());
    let single = |value: f32| u128::from(value.to_bits());
    let overflow = Err(TrapKind::Overflow);
    for (operation, from, to, bits, expected) in [
        (Convert, U64, F64, 1 << 60, Ok(of(2f64.powi(60)))),
        (Convert, U64, F64, (1 << 53) + 1, overflow),
        (Convert, S32, F32, 0xffff_ffff, Ok(single(-1.0))),
        (Convert, F64, U8, of(255.0), Ok(255)),
        (Convert, F64, U8, of(256.0), overflow),
        (Convert, F64, U8, of(1.5), overflow),
        (Convert, F64, U8, of(-0.0), Ok(0)),
        (Convert, F64, S8, of(-128.0), Ok(0x80)),
        (Convert, F64, U128, of(f64::INFINITY), overflow),
        (Convert, F64, U128, of(f64::NAN), overflow),
        (Convert, F64, F32, of(0.5), Ok(single(0.5))),
        (Convert, F64, F32, of(0.1), overflow),
        (Convert, F64, F32, of(f64::NEG_INFINITY), Ok(single(f32::NEG_INFINITY))),
        (Convert, F64, F32, of(-f64::NAN), Ok(0x7fc0_0000)),
        (Convert, F32, F64, single(0.1), Ok(of(f64::from(0.1f32)))),
        (ConvertRound, F64, S32, of(2.5), Ok(2)),
        (ConvertRound, F64, S32, of(-3.5), Ok(0xffff_fffc)),
        (ConvertRound, F64, U8, of(255.5), overflow),
        (ConvertRound, F64, U8, of(-0.5), Ok(0)),
        (ConvertRound, F64, F32, of(0.1), Ok(single(0.1))),
        (ConvertRound, U64, F32, (1 << 24) + 1, Ok(single(16_777_216.0))),
        (ConvertRound, U128, F32, u128::MAX, Ok(single(f32::INFINITY))),
        (ConvertTruncate, F64, U8, of(255.9), Ok(255)),
        (ConvertTruncate, F64, U8, of(-0.9), Ok(0)),
        (ConvertTruncate, F64, U8, of(-1.0), overflow),
        (ConvertSaturate, F64, U8, of(1e300), Ok(255)),
        (ConvertSaturate, F64, S8, of(f64::NEG_INFINITY), Ok(0x80)),
        (ConvertSaturate, F64, S8, of(f64::NAN), Ok(0)),
        (ConvertSaturate, F64, U8, of(-3.0), Ok(0)),
    ] {
        assert_eq!(bench.run(operation, from, to, &[bits]), expected, "{operation:?} {from} {to} {bits:x}");
    }
}
