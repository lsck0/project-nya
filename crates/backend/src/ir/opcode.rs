//! The opcode table of COMPILER_SPEC, nya IR, R-347: each opcode's operands, meaning and traps, written once here, and
//! the lowering and every emitter are checked against it, never against each other. This file declares only rows of
//! that table: week 4 holds what week 4's checker reaches, `const`, `field`, `load`, `call`, `call_c`, `return`, the
//! integer arithmetic, bitwise and `compare_` rows, `convert` and `convert_wrap`; P1a and P3 add the rest.
//!
//! How each row is encoded in an `Instruction`, its type word and its two operand words, is part of the row: a value
//! operand is a `Value`, a list lives in the function's `extra` at the index the operand holds, and an unused operand
//! is `Value::NONE`.

use std::fmt;

/// A run time trap's kind, `meta.TrapKind`, R-121: the ones week 4's rows name.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TrapKind {
    Overflow,
    Division,
    Shift,
    Stack,
    Tag,
    Uninitialized,
}

impl TrapKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Overflow => "overflow",
            Self::Division => "division",
            Self::Shift => "shift",
            Self::Stack => "stack",
            Self::Tag => "tag",
            Self::Uninitialized => "uninitialized",
        }
    }
}

/// One row of the table.
pub struct OpcodeRow {
    pub opcode: Opcode,
    /// The opcode's name as COMPILER_SPEC's table writes it.
    pub name: &'static str,
    /// The type word and the two operand words.
    pub encoding: &'static str,
    pub meaning: &'static str,
    pub traps: &'static [TrapKind],
}

macro_rules! opcodes {
    ($($opcode:ident = $name:literal, $encoding:literal, $meaning:literal, [$($trap:ident),*];)*) => {
        /// An instruction's operation, two bytes.
        #[repr(u16)]
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum Opcode {
            $($opcode,)*
        }

        /// Every row, in the order of `Opcode`'s variants.
        pub const OPCODES: &[OpcodeRow] = &[
            $(OpcodeRow {
                opcode: Opcode::$opcode,
                name: $name,
                encoding: $encoding,
                meaning: $meaning,
                traps: &[$(TrapKind::$trap),*],
            },)*
        ];

        impl Opcode {
            pub const ALL: &[Opcode] = &[$(Opcode::$opcode,)*];
        }
    };
}

opcodes! {
    Const = "const", "type: the value's; first: the extra index of its byte count, relocation count, bytes packed \
        four to a word, and each relocation's byte offset and symbol",
        "a constant value of the type's layout; an aggregate's value is the address of read-only bytes holding it", [];
    Add = "add", "type: an integer class; first, second: two values of it", "the exact result", [Overflow];
    Sub = "sub", "type: an integer class; first, second: two values of it", "the exact result", [Overflow];
    Mul = "mul", "type: an integer class; first, second: two values of it", "the exact result", [Overflow];
    AddWrap = "add_wrap", "type: an integer class; first, second: two values of it",
        "the result modulo 2 to the width", [];
    SubWrap = "sub_wrap", "type: an integer class; first, second: two values of it",
        "the result modulo 2 to the width", [];
    MulWrap = "mul_wrap", "type: an integer class; first, second: two values of it",
        "the result modulo 2 to the width", [];
    AddOverflow = "add_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    SubOverflow = "sub_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    MulOverflow = "mul_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    Div = "div", "type: an integer class; first, second: two values of it", "the truncating quotient",
        [Division, Overflow];
    Rem = "rem", "type: an integer class; first, second: two values of it", "the remainder of the truncating quotient",
        [Division, Overflow];
    Shl = "shl", "type: an integer class; first: a value of it; second: a count of any integer class",
        "the bits shifted out are discarded", [Shift];
    Shr = "shr", "type: an integer class; first: a value of it; second: a count of any integer class",
        "the bits shifted out are discarded; arithmetic on signed types", [Shift];
    And = "and", "type: an integer class or b1; first, second: two values of it", "bitwise", [];
    Or = "or", "type: an integer class or b1; first, second: two values of it", "bitwise", [];
    Xor = "xor", "type: an integer class or b1; first, second: two values of it", "bitwise", [];
    Not = "not", "type: an integer class or b1; first: a value of it", "bitwise", [];
    CompareEq = "compare_eq", "type: b1; first, second: two values of one type", "b1, true when equal", [];
    CompareNe = "compare_ne", "type: b1; first, second: two values of one type", "b1, true when not equal", [];
    CompareLt = "compare_lt", "type: b1; first, second: two integers of one class", "b1, true when less", [];
    CompareLe = "compare_le", "type: b1; first, second: two integers of one class", "b1, true when less or equal",
        [];
    CompareGt = "compare_gt", "type: b1; first, second: two integers of one class", "b1, true when greater", [];
    CompareGe = "compare_ge", "type: b1; first, second: two integers of one class",
        "b1, true when greater or equal", [];
    Convert = "convert", "type: the target class; first: a value, its class the source with its signedness",
        "exact: widening, or narrowing whose value the target holds", [Overflow];
    ConvertWrap = "convert_wrap", "type: a narrower integer class; first: an integer", "the low bits", [];
    Field = "field", "type: the place's aggregate layout; first: the place; second: the field's index",
        "the place of the field, a ptr with the place's provenance", [];
    Load = "load", "type: the class read; first: a place; never `validated` and no `local` before P1a, which brings both, \
        so week 4's codegen raises neither trap",
        "the bytes read; a `validated` load checks the valid patterns of R-329: `b8`, enum, tag, `char` and a declared \
        niche", [Tag, Uninitialized];
    Call = "call", "type: the result class or void; first: the callee's symbol; second: the extra index of the \
        argument count and the arguments", "a direct call, the caller's context passed first, R-315", [Stack];
    CallC = "call_c", "type: the result class or void; first: a c_fn value; second: the extra index of the argument \
        count and the arguments", "a call by the C ABI of R-303, passing no context", [];
    Return = "return", "type: void; first: the returned value, or none from a function returning void",
        "control transfer out of the function", [];
}

const _: () = assert!(size_of::<Opcode>() == 2);
const _: () = assert!(OPCODES.len() == Opcode::ALL.len());

impl Opcode {
    pub fn row(self) -> &'static OpcodeRow {
        &OPCODES[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.row().name
    }

    /// The opcode whose two bytes are `value`.
    pub fn from_u16(value: u16) -> Option<Self> {
        Self::ALL.get(usize::from(value)).copied()
    }

    /// An opcode that ends its block.
    pub fn is_terminator(self) -> bool {
        matches!(self, Self::Return)
    }

    /// A compare, its result a `b1`.
    pub fn is_compare(self) -> bool {
        matches!(
            self,
            Self::CompareEq | Self::CompareNe | Self::CompareLt | Self::CompareLe | Self::CompareGt | Self::CompareGe
        )
    }

    pub fn is_shift(self) -> bool {
        matches!(self, Self::Shl | Self::Shr)
    }

    /// `and`, `or`, `xor` and `not`, which also take `b1`.
    pub fn is_bitwise(self) -> bool {
        matches!(self, Self::And | Self::Or | Self::Xor | Self::Not)
    }
}

impl fmt::Display for Opcode {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_follow_variant_order() {
        for (index, row) in OPCODES.iter().enumerate() {
            assert_eq!(row.opcode as usize, index, "row {}", row.name);
            assert_eq!(Opcode::from_u16(index as u16), Some(row.opcode));
        }
        assert_eq!(Opcode::from_u16(OPCODES.len() as u16), None);
    }

    #[test]
    fn names_are_unique_and_snake_case() {
        for (index, row) in OPCODES.iter().enumerate() {
            assert!(row.name.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_'), "{}", row.name);
            assert!(OPCODES[..index].iter().all(|earlier| earlier.name != row.name), "{} twice", row.name);
        }
    }

    #[test]
    fn exact_arithmetic_traps_and_wrapping_does_not() {
        assert_eq!(Opcode::Add.row().traps, &[TrapKind::Overflow]);
        assert!(Opcode::AddWrap.row().traps.is_empty());
        assert_eq!(Opcode::Div.row().traps, &[TrapKind::Division, TrapKind::Overflow]);
        assert_eq!(Opcode::Shr.row().traps, &[TrapKind::Shift]);
        assert_eq!(Opcode::Load.row().traps, &[TrapKind::Tag, TrapKind::Uninitialized]);
    }
}
