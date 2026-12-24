//! What codegen writes on `wasm64` in place of LLVM's intrinsics, over the facade, since the target's FastISel selects
//! none, R-294: a copy as loads and stores and checked arithmetic of a scalar as plain operations.

use nya_native::{IntegerOperation, ModuleWriter, NativeError, OverflowOperation, Predicate, ValueId, ValueType};

/// The most words a copy writes one after the other; a longer one is a loop over its words.
const COPY_WORDS_MAX: u64 = 16;

/// `ModuleWriter::memory_copy` by loads and stores: its words, in a loop when they are many, then the bytes after the
/// last one.
pub(super) fn memory_copy_words(
    writer: &mut ModuleWriter<'_>,
    to: ValueId,
    from: ValueId,
    size: u64,
    align: u32,
) -> Result<(), NativeError> {
    let words = size / 8;
    let mut offset = 0;
    if words > COPY_WORDS_MAX {
        let (body, done) = (writer.block_create()?, writer.block_create()?);
        let (argument, index) = writer.block_argument(body, ValueType::Integer(64))?;
        let (zero, one) = (writer.integer_constant(64, 0)?, writer.integer_constant(64, 1)?);
        let bound = writer.integer_constant(64, u128::from(words))?;
        writer.argument_pass(argument, zero)?;
        writer.jump(body)?;
        writer.block_begin(body)?;
        let (source, target) = (writer.element_address(from, index, 8)?, writer.element_address(to, index, 8)?);
        let word = writer.load(ValueType::Integer(64), source, align.min(8))?;
        writer.store(word, target, align.min(8))?;
        let next = writer.integer_binary(IntegerOperation::Add, index, one)?;
        let more = writer.compare(Predicate::LessUnsigned, next, bound)?;
        writer.argument_pass(argument, next)?;
        writer.branch(more, body, done)?;
        writer.block_begin(done)?;
        offset = words * 8;
    }
    while offset < size {
        let bytes = [8, 4, 2, 1].into_iter().find(|bytes| *bytes <= size - offset).unwrap_or(1);
        // Every piece starts at a multiple of its own size, so it is aligned to that or to the places' own alignment.
        let align = align.min(bytes as u32);
        let (source, target) = (writer.offset_address(from, offset)?, writer.offset_address(to, offset)?);
        let piece = writer.load(ValueType::Integer(bytes as u32 * 8), source, align)?;
        writer.store(piece, target, align)?;
        offset += bytes;
    }
    Ok(())
}

/// `ModuleWriter::integer_overflow` of two integers of `bits`, without an intrinsic or a branch.
pub(super) fn integer_overflow_plain(
    writer: &mut ModuleWriter<'_>,
    operation: OverflowOperation,
    left: ValueId,
    right: ValueId,
    bits: u32,
) -> Result<(ValueId, ValueId), NativeError> {
    use IntegerOperation::{Add, And, ShiftRightArithmetic, Subtract, Xor};
    let zero = writer.integer_constant(bits, 0)?;
    let sign_shift = writer.integer_constant(bits, u128::from(bits) - 1)?;
    match operation {
        OverflowOperation::AddUnsigned => {
            let sum = writer.integer_binary(Add, left, right)?;
            Ok((sum, writer.compare(Predicate::LessUnsigned, sum, left)?))
        }
        OverflowOperation::SubtractUnsigned => {
            let difference = writer.integer_binary(Subtract, left, right)?;
            Ok((difference, writer.compare(Predicate::LessUnsigned, left, right)?))
        }
        OverflowOperation::AddSigned | OverflowOperation::SubtractSigned => {
            // The result's sign differs from the left operand's, and, of a sum, from the right one's, or, of a
            // difference, the operands' signs differ.
            let (result, other) = if operation == OverflowOperation::AddSigned {
                let sum = writer.integer_binary(Add, left, right)?;
                (sum, writer.integer_binary(Xor, sum, right)?)
            } else {
                (writer.integer_binary(Subtract, left, right)?, writer.integer_binary(Xor, left, right)?)
            };
            let changed = writer.integer_binary(Xor, result, left)?;
            let signs = writer.integer_binary(And, changed, other)?;
            Ok((result, writer.compare(Predicate::LessSigned, signs, zero)?))
        }
        OverflowOperation::MultiplyUnsigned => {
            let (product, high) = multiply_whole(writer, left, right, bits)?;
            Ok((product, writer.compare(Predicate::NotEqual, high, zero)?))
        }
        OverflowOperation::MultiplySigned => {
            // The signed high half is the unsigned one less each operand whose other is negative, and the
            // product fits when that half is only its sign.
            let (product, mut high) = multiply_whole(writer, left, right, bits)?;
            for (sign_of, operand) in [(left, right), (right, left)] {
                let sign = writer.integer_binary(ShiftRightArithmetic, sign_of, sign_shift)?;
                let correction = writer.integer_binary(And, sign, operand)?;
                high = writer.integer_binary(Subtract, high, correction)?;
            }
            let sign = writer.integer_binary(ShiftRightArithmetic, product, sign_shift)?;
            Ok((product, writer.compare(Predicate::NotEqual, high, sign)?))
        }
    }
}

/// The low and the high half of the unsigned product of two integers of `bits`, from the products of their
/// halves, none of which leaves `bits`, nor does either sum.
fn multiply_whole(
    writer: &mut ModuleWriter<'_>,
    left: ValueId,
    right: ValueId,
    bits: u32,
) -> Result<(ValueId, ValueId), NativeError> {
    use IntegerOperation::{Add, And, Multiply, ShiftRightLogical};
    let half = writer.integer_constant(bits, u128::from(bits / 2))?;
    let mask = writer.integer_constant(bits, (1 << (bits / 2)) - 1)?;
    let (left_low, right_low) = (writer.integer_binary(And, left, mask)?, writer.integer_binary(And, right, mask)?);
    let left_high = writer.integer_binary(ShiftRightLogical, left, half)?;
    let right_high = writer.integer_binary(ShiftRightLogical, right, half)?;
    let low = writer.integer_binary(Multiply, left_low, right_low)?;
    let carry = writer.integer_binary(ShiftRightLogical, low, half)?;
    let cross = writer.integer_binary(Multiply, left_high, right_low)?;
    let first = writer.integer_binary(Add, cross, carry)?;
    let first_low = writer.integer_binary(And, first, mask)?;
    let first_high = writer.integer_binary(ShiftRightLogical, first, half)?;
    let cross = writer.integer_binary(Multiply, left_low, right_high)?;
    let second = writer.integer_binary(Add, cross, first_low)?;
    let second_high = writer.integer_binary(ShiftRightLogical, second, half)?;
    let high = writer.integer_binary(Multiply, left_high, right_high)?;
    let high = writer.integer_binary(Add, high, first_high)?;
    let high = writer.integer_binary(Add, high, second_high)?;
    Ok((writer.integer_binary(Multiply, left, right)?, high))
}

#[cfg(test)]
mod tests {
    use nya_native::{EmitOptions, Fallbacks, TargetOptions, object_emit};

    use super::*;

    fn wasm64() -> TargetOptions {
        TargetOptions { triple: "wasm64-unknown-unknown".to_owned() }
    }

    /// Copies on both sides of the longest one written without a loop, each with bytes after its last word.
    #[test]
    fn copies_on_wasm64_select_without_a_fallback() {
        let options = EmitOptions { verify: true, text: true, ..EmitOptions::default() };
        let emitted = object_emit("wasm_test", &wasm64(), options, |writer| {
            let copy = writer.function_declare("copy", &[ValueType::Pointer, ValueType::Pointer], None)?;
            writer.function_body_begin(copy)?;
            let (to, from) = (writer.parameter(0)?, writer.parameter(1)?);
            for size in [0, 1, 15, COPY_WORDS_MAX * 8 + 7, COPY_WORDS_MAX * 8 + 15] {
                memory_copy_words(writer, to, from, size, 4)?;
            }
            writer.return_value(None)
        })
        .expect("the module emits");
        let text = emitted.text.expect("text was asked");
        assert_eq!(emitted.fallbacks, Fallbacks::default(), "{text}");
        assert_eq!(text.matches(" phi ").count(), 1, "one copy loops: {text}");
        // 0, 1 and 4 pieces, 16 words and 3 pieces, and the loop's word and 3 pieces.
        assert_eq!(text.matches(" store ").count(), 1 + 4 + 19 + 4, "{text}");
        // The loop ends after word 17, and the pieces after the last word of the two long copies start where it
        // ends.
        assert!(text.lines().any(|line| line.contains(" = icmp ult i64 %") && line.ends_with(", 17")), "{text}");
        for offset in [128, 132, 134, 136, 140, 142] {
            let piece = format!(", i64 {offset}\n");
            assert_eq!(text.matches(&piece).count(), 2, "a load and a store at {offset}: {text}");
        }
    }

    /// `wasm64`'s forms against exact arithmetic over every pair of `s8` and `u8` and the edges of 32 and 64 bits; the
    /// builder folds each operation on constants, so the function returns the number of the last case that failed.
    #[test]
    fn plain_overflow_forms_match_exact_arithmetic() {
        use OverflowOperation::{
            AddSigned, AddUnsigned, MultiplySigned, MultiplyUnsigned, SubtractSigned, SubtractUnsigned,
        };
        // Case 0 stands for none failed.
        let mut cases = vec![String::new()];
        let options = EmitOptions { text: true, verify: true, ..EmitOptions::default() };
        let emitted = object_emit("wasm_test", &wasm64(), options, |writer| {
            let function = writer.function_declare("forms", &[], Some(ValueType::Integer(64)))?;
            writer.function_body_begin(function)?;
            let mut failed = writer.integer_constant(64, 0)?;
            for bits in [8u32, 32, 64] {
                let (sign, half) = (1u64 << (bits - 1), 1u64 << (bits / 2));
                let mask = u64::MAX >> (64 - bits);
                let edges =
                    [0, 1, 2, 3, half - 1, half, half + 1, sign - 1, sign, sign + 1, mask - half, mask - 1, mask];
                let operands: Vec<u64> = if bits == 8 { (0..=mask).collect() } else { edges.to_vec() };
                for left in operands.iter().copied() {
                    for right in operands.iter().copied() {
                        for operation in
                            [AddUnsigned, AddSigned, SubtractUnsigned, SubtractSigned, MultiplyUnsigned, MultiplySigned]
                        {
                            let signed = matches!(operation, AddSigned | SubtractSigned | MultiplySigned);
                            let read = |value: u64| match signed && value & sign != 0 {
                                true => i128::from(value) - (1i128 << bits),
                                false => i128::from(value),
                            };
                            let (a, b) = (read(left), read(right));
                            let exact = match operation {
                                AddUnsigned | AddSigned => Some(a + b),
                                SubtractUnsigned | SubtractSigned => Some(a - b),
                                MultiplyUnsigned | MultiplySigned => a.checked_mul(b),
                            };
                            let wrapped = exact.unwrap_or_else(|| a.wrapping_mul(b)) as u64 & mask;
                            let overflows = exact != Some(read(wrapped));
                            let x = writer.integer_constant(bits, u128::from(left))?;
                            let y = writer.integer_constant(bits, u128::from(right))?;
                            let (result, flag) = integer_overflow_plain(writer, operation, x, y, bits)?;
                            let expected_result = writer.integer_constant(bits, u128::from(wrapped))?;
                            let expected_flag = writer.integer_constant(1, u128::from(overflows))?;
                            let result_holds = writer.compare(Predicate::Equal, result, expected_result)?;
                            let flag_holds = writer.compare(Predicate::Equal, flag, expected_flag)?;
                            let holds = writer.integer_binary(IntegerOperation::And, result_holds, flag_holds)?;
                            let case = writer.integer_constant(64, cases.len() as u128)?;
                            failed = writer.select(holds, failed, case)?;
                            cases.push(format!("{operation:?} {left} {right} at {bits} bits"));
                        }
                    }
                }
            }
            writer.return_value(Some(failed))
        });
        let text = emitted.expect("the module emits").text.expect("text was asked");
        let returned =
            text.lines().find_map(|line| line.trim().strip_prefix("ret i64 ")).expect("the function returns");
        let failed: usize = returned.parse().expect("every operation folds to a constant");
        assert_eq!(failed, 0, "{}", cases[failed]);
    }
}
