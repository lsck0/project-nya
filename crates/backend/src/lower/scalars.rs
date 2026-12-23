//! Constants, the scalar intrinsics as their rows, R-247, and conversions between scalars. The item "integers,
//! conversions and traps" of P1a is this file's.

use frontend::check::Shape;
use frontend::lang::{Intrinsic, Operation, Scalar};

use super::{Lowerer, class_of, ir_type};
use crate::ir::opcode::Opcode;
use crate::ir::{Class, SymbolKind, Type, Value};

/// The row an intrinsic's operation names, R-247: the row of its name in the opcode table, which a unit test holds.
pub const fn opcode_of(operation: Operation) -> Opcode {
    match operation {
        Operation::Add => Opcode::Add,
        Operation::Subtract => Opcode::Subtract,
        Operation::Multiply => Opcode::Multiply,
        Operation::Divide => Opcode::Divide,
        Operation::Remainder => Opcode::Remainder,
        Operation::BitAnd => Opcode::BitAnd,
        Operation::BitOr => Opcode::BitOr,
        Operation::BitXor => Opcode::BitXor,
        Operation::Equal => Opcode::Equal,
        Operation::NotEqual => Opcode::NotEqual,
        Operation::CompareLess => Opcode::CompareLess,
        Operation::CompareLessEqual => Opcode::CompareLessEqual,
        Operation::CompareGreater => Opcode::CompareGreater,
        Operation::CompareGreaterEqual => Opcode::CompareGreaterEqual,
        Operation::Convert => Opcode::Convert,
        Operation::ConvertWrap => Opcode::ConvertWrap,
    }
}

impl Lowerer<'_, '_> {
    /// An integer literal of its type's class, by its bits' index.
    pub(super) fn integer(&mut self, shape: Shape, integer: u32) -> Value {
        let Some(class) = ir_type(shape).as_class() else { panic!("an integer literal's type is no scalar class") };
        self.builder.integer(class, self.input.body.integers[integer as usize])
    }

    /// An intrinsic over its operands, whose check traps at the copy's byte `site`, R-121.
    pub(super) fn intrinsic(&mut self, intrinsic: Intrinsic, arguments: [u32; 2], site: u32) -> Option<Value> {
        let values = self.list(arguments)?;
        let opcode = opcode_of(intrinsic.operation);
        let outer = self.builder.site_set(site);
        let value = match (intrinsic.operation, values.as_slice()) {
            (operation, [operand]) if operation.is_conversion() => {
                self.builder.unary(opcode, Type::class(class_of(intrinsic.target)), *operand)
            }
            (operation, [left, right]) if operation.is_compare() => {
                let truth = self.builder.compare(opcode, *left, *right);
                self.builder.unary(Opcode::Convert, Type::class(Class::B8), truth)
            }
            (_, [left, right]) => self.builder.binary(opcode, Type::class(class_of(intrinsic.operand)), *left, *right),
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
        let Shape::Aggregate(index) = shape else { return self.builder.address(symbol) };
        let layout = self.input.aggregates[index as usize];
        let mut constant = vec![0u8; layout.size as usize];
        let (start_offset, count_offset) = match self.input.aggregate_parts(&layout) {
            [(start, _), (count, _)] => (*start as u32, *count as usize),
            _ => panic!("a string literal's type is no `String` of two fields"),
        };
        constant[count_offset..count_offset + 8].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.builder.constant(Type::layout(index), &constant, &[(start_offset, symbol)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_has_its_row() {
        for &operation in Operation::ALL {
            assert_eq!(opcode_of(operation).row().name, operation.name());
        }
    }
}
