//! Constants, the scalar intrinsics as their rows, R-247, and conversions between scalars. The item "integers,
//! conversions and traps" of P1a is this file's.

use frontend::check::Shape;
use frontend::constant::bytes_align;
use frontend::lang::{Intrinsic, Operation, Scalar};

use super::{Arithmetic, Lowerer, TWO_WORDS_BYTES_MAX, class_of};
use crate::ir::opcode::Opcode;
use crate::ir::{Class, SymbolIndex, SymbolKind, Type, Value};

/// The row an intrinsic's operation names, R-247: the row of its name in the opcode table, which a unit test holds, and
/// `subtract` for `negate`, whose first operand `intrinsic` writes.
pub const fn opcode_of(operation: Operation) -> Opcode {
    match operation {
        Operation::Add => Opcode::Add,
        Operation::Subtract | Operation::Negate => Opcode::Subtract,
        Operation::Multiply => Opcode::Multiply,
        Operation::Divide => Opcode::Divide,
        Operation::Remainder => Opcode::Remainder,
        Operation::AddWrap => Opcode::AddWrap,
        Operation::SubtractWrap => Opcode::SubtractWrap,
        Operation::MultiplyWrap => Opcode::MultiplyWrap,
        Operation::BitAnd => Opcode::BitAnd,
        Operation::BitOr => Opcode::BitOr,
        Operation::BitXor => Opcode::BitXor,
        Operation::BitNot => Opcode::BitNot,
        Operation::Equal => Opcode::Equal,
        Operation::NotEqual => Opcode::NotEqual,
        Operation::CompareLess => Opcode::CompareLess,
        Operation::CompareLessEqual => Opcode::CompareLessEqual,
        Operation::CompareGreater => Opcode::CompareGreater,
        Operation::CompareGreaterEqual => Opcode::CompareGreaterEqual,
        Operation::ShiftLeft => Opcode::ShiftLeft,
        Operation::ShiftRight => Opcode::ShiftRight,
        Operation::FloatAdd => Opcode::FloatAdd,
        Operation::FloatSubtract => Opcode::FloatSubtract,
        Operation::FloatMultiply => Opcode::FloatMultiply,
        Operation::FloatDivide => Opcode::FloatDivide,
        Operation::FloatMultiplyAdd => Opcode::FloatMultiplyAdd,
        Operation::FloatNegate => Opcode::FloatNegate,
        Operation::Convert => Opcode::Convert,
        Operation::ConvertWrap => Opcode::ConvertWrap,
        Operation::ConvertRound => Opcode::ConvertRound,
        Operation::ConvertTruncate => Opcode::ConvertTruncate,
        Operation::ConvertSaturate => Opcode::ConvertSaturate,
    }
}

/// The row of `operation` where integer arithmetic wraps, `opcode_of`'s for all that has no wrapping row of its own.
const fn wrapping_opcode_of(operation: Operation) -> Opcode {
    match operation {
        Operation::Add => Opcode::AddWrap,
        Operation::Subtract | Operation::Negate => Opcode::SubtractWrap,
        Operation::Multiply => Opcode::MultiplyWrap,
        Operation::Divide => Opcode::DivideWrap,
        Operation::Remainder => Opcode::RemainderWrap,
        Operation::AddWrap
        | Operation::SubtractWrap
        | Operation::MultiplyWrap
        | Operation::BitAnd
        | Operation::BitOr
        | Operation::BitXor
        | Operation::BitNot
        | Operation::Equal
        | Operation::NotEqual
        | Operation::CompareLess
        | Operation::CompareLessEqual
        | Operation::CompareGreater
        | Operation::CompareGreaterEqual
        | Operation::ShiftLeft
        | Operation::ShiftRight
        | Operation::FloatAdd
        | Operation::FloatSubtract
        | Operation::FloatMultiply
        | Operation::FloatDivide
        | Operation::FloatMultiplyAdd
        | Operation::FloatNegate
        | Operation::Convert
        | Operation::ConvertWrap
        | Operation::ConvertRound
        | Operation::ConvertTruncate
        | Operation::ConvertSaturate => opcode_of(operation),
    }
}

/// The most operands an intrinsic takes, those of `FloatMultiplyAdd`.
const OPERANDS_MAX: usize = 3;

impl Lowerer<'_, '_> {
    /// The row an operation is lowered to under the function's arithmetic.
    pub(super) fn opcode(&self, operation: Operation) -> Opcode {
        match self.arithmetic {
            Arithmetic::Checked => opcode_of(operation),
            Arithmetic::Wrapping => wrapping_opcode_of(operation),
        }
    }

    /// A number literal of its type's class, by its bits' index, a float's its IEEE 754 encoding.
    pub(super) fn number(&mut self, shape: Shape, bits: u32) -> Value {
        let Some(class) = self.ir_type(shape).as_class() else { panic!("a number literal's type is no scalar class") };
        self.builder.integer(class, self.input.body.integers[bits as usize])
    }

    /// An intrinsic over its operands, whose check traps at the copy's byte `site`, R-121.
    pub(super) fn intrinsic(&mut self, intrinsic: Intrinsic, arguments: [u32; 2], site: u32) -> Option<Value> {
        let input = self.input;
        let items = input.body.list(arguments);
        assert!(
            items.len() <= OPERANDS_MAX,
            "the intrinsic `{}` has the wrong operand count",
            intrinsic.operation.name()
        );
        let mut operands = [Value::NONE; OPERANDS_MAX];
        for (operand, &item) in operands.iter_mut().zip(items) {
            *operand = self.expression(item)?;
        }
        let values = &operands[..items.len()];
        let opcode = self.opcode(intrinsic.operation);
        let outer = self.builder.site_set(site);
        if let Some(value) = self.lanes_intrinsic(intrinsic, arguments, values) {
            self.builder.site_set(outer);
            return Some(value);
        }
        let value = match (intrinsic.operation, values) {
            (Operation::Negate, [operand]) => {
                let zero = self.builder.integer(class_of(intrinsic.operand), 0);
                self.builder.binary(opcode, Type::class(class_of(intrinsic.operand)), zero, *operand)
            }
            (_, [operand]) => self.builder.unary(opcode, Type::class(class_of(intrinsic.target)), *operand),
            (operation, [left, right]) if operation.is_compare() => {
                let truth = self.builder.compare(opcode, *left, *right);
                self.builder.unary(Opcode::Convert, Type::class(Class::B8), truth)
            }
            (_, [left, right]) => self.builder.binary(opcode, Type::class(class_of(intrinsic.operand)), *left, *right),
            (Operation::FloatMultiplyAdd, [left, right, addend]) => {
                self.builder.float_multiply_add(Type::class(class_of(intrinsic.operand)), *left, *right, *addend)
            }
            _ => panic!("the intrinsic `{}` has the wrong operand count", intrinsic.operation.name()),
        };
        self.builder.site_set(outer);
        Some(value)
    }

    /// A value widened to a scalar that holds every value of its own, R-031.
    pub(super) fn widen(&mut self, value: Value, scalar: Scalar) -> Value {
        self.builder.unary(Opcode::Convert, Type::class(class_of(scalar)), value)
    }

    /// A string literal: its bytes' address as `*u8`, or its `String` as a constant whose start field is a
    /// relocation to the bytes and whose count field holds their length, R-106.
    pub(super) fn text(&mut self, shape: Shape, start: u32, end: u32) -> Value {
        let bytes = &self.input.body.text[start as usize..end as usize];
        let symbol = self.table.add(SymbolKind::Text, bytes);
        if shape == Shape::Pointer {
            return self.builder.address(symbol);
        }
        self.slice(shape, symbol, bytes.len() as u64)
    }

    /// `meta.values`, R-037: a slice over the values in read-only memory.
    pub(super) fn enum_values(&mut self, shape: Shape, backing: Scalar, values: [u32; 2]) -> Value {
        let bytes = self.input.body.enum_values_bytes(backing, values);
        let record = self.table.symbols.data_record(backing.bytes(), &bytes, &[]);
        let symbol = self.table.add(SymbolKind::Data, &record);
        self.slice(shape, symbol, u64::from(values[1] - values[0]))
    }

    /// A slice as a constant whose start field is a relocation to `symbol` and whose count field holds `count`.
    fn slice(&mut self, shape: Shape, symbol: SymbolIndex, count: u64) -> Value {
        let Shape::Aggregate(index) = shape else { panic!("a slice is an aggregate, not {shape:?}") };
        let layout = self.input.aggregates[index as usize];
        let &[(start_offset, Shape::Pointer), (count_offset, Shape::Scalar(count_scalar))] =
            self.input.aggregate_parts(&layout)
        else {
            panic!("a slice is its start and its count")
        };
        let count_bytes = count.to_le_bytes();
        let (written, past) = count_bytes.split_at(class_of(count_scalar).bytes() as usize);
        assert!(past.iter().all(|&byte| byte == 0), "a count of {count} fits its type `{count_scalar}`");
        let mut constant = [0u8; TWO_WORDS_BYTES_MAX];
        let count_offset = count_offset as usize;
        constant[count_offset..count_offset + written.len()].copy_from_slice(written);
        let constant = &constant[..layout.size as usize];
        self.builder.constant(self.layouts[index as usize], constant, &[(start_offset as u32, symbol)])
    }

    /// The address of a file's or a shader's bytes, a block of read-only data.
    pub(super) fn bytes_address(&mut self, start: u32, end: u32) -> Value {
        let bytes = &self.input.body.text[start as usize..end as usize];
        let record = self.table.symbols.data_record(bytes_align(bytes.len()), bytes, &[]);
        let symbol = self.table.add(SymbolKind::Data, &record);
        self.builder.address(symbol)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_has_its_row() {
        for &operation in Operation::ALL.iter().filter(|&&operation| operation != Operation::Negate) {
            assert_eq!(opcode_of(operation).row().name, operation.name());
        }
    }
}
