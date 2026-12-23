//! The opcode table of COMPILER_SPEC, nya IR, R-347: each opcode's operands, meaning and traps, written once here, and
//! the lowering and every emitter are checked against it, never against each other. This file declares only rows of
//! that table: P1a holds the integer arithmetic, bitwise and comparison rows, `convert` and `convert_wrap`, places,
//! `check` and `trap`, the calls and the terminators; P3 adds the rest.
//!
//! How each row is encoded in an `Instruction`, its type word and its two operand words, is part of the row: a value
//! operand is a `Value`, a list lives in the function's `extra` at the index the operand holds, and an unused operand
//! is `Value::NONE`. A block operand is a block's index; the blocks and arguments of a `branch` or `switch` are a
//! record in `extra`, read through `IrFunction::edges`.

use std::fmt;

/// A run time trap's kind, `meta.TrapKind`, in R-121's order: the ones the rows below name or a `check` or `trap` of
/// P1a raises. `Bounds` is a `check`'s, before an `element`.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TrapKind {
    Bounds,
    Overflow,
    Shift,
    Division,
    Tag,
    Limit,
    /// Control passed a call returning `noreturn`, R-060.
    Unreachable,
    Uninitialized,
    Stack,
}

const _: () = assert!(size_of::<TrapKind>() == 1);

impl TrapKind {
    pub const ALL: &[TrapKind] = &[
        Self::Bounds,
        Self::Overflow,
        Self::Shift,
        Self::Division,
        Self::Tag,
        Self::Limit,
        Self::Unreachable,
        Self::Uninitialized,
        Self::Stack,
    ];

    /// The kind an operand word of `check` and `trap` holds.
    pub fn from_word(word: u32) -> Option<Self> {
        Self::ALL.get(word as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Bounds => "bounds",
            Self::Overflow => "overflow",
            Self::Shift => "shift",
            Self::Division => "division",
            Self::Tag => "tag",
            Self::Limit => "limit",
            Self::Unreachable => "unreachable",
            Self::Uninitialized => "uninitialized",
            Self::Stack => "stack",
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
    Subtract = "subtract", "type: an integer class; first, second: two values of it", "the exact result", [Overflow];
    Multiply = "multiply", "type: an integer class; first, second: two values of it", "the exact result", [Overflow];
    AddWrap = "add_wrap", "type: an integer class; first, second: two values of it",
        "the result modulo 2 to the width", [];
    SubtractWrap = "subtract_wrap", "type: an integer class; first, second: two values of it",
        "the result modulo 2 to the width", [];
    MultiplyWrap = "multiply_wrap", "type: an integer class; first, second: two values of it",
        "the result modulo 2 to the width", [];
    AddOverflow = "add_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    SubtractOverflow = "subtract_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    MultiplyOverflow = "multiply_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    Divide = "divide", "type: an integer class; first, second: two values of it", "the truncating quotient",
        [Division, Overflow];
    Remainder = "remainder", "type: an integer class; first, second: two values of it",
        "the remainder of the truncating quotient", [Division, Overflow];
    ShiftLeft = "shift_left", "type: an integer class; first: a value of it; second: a count of any integer class",
        "the bits shifted out are discarded", [Shift];
    ShiftRight = "shift_right", "type: an integer class; first: a value of it; second: a count of any integer class",
        "the bits shifted out are discarded; arithmetic on signed types", [Shift];
    BitAnd = "bit_and", "type: an integer class or b1; first, second: two values of it", "bitwise", [];
    BitOr = "bit_or", "type: an integer class or b1; first, second: two values of it", "bitwise", [];
    BitXor = "bit_xor", "type: an integer class or b1; first, second: two values of it", "bitwise", [];
    BitNot = "bit_not", "type: an integer class or b1; first: a value of it", "bitwise", [];
    Equal = "equal", "type: b1; first, second: two values of one type", "b1, true when equal", [];
    NotEqual = "not_equal", "type: b1; first, second: two values of one type", "b1, true when not equal", [];
    CompareLess = "compare_less", "type: b1; first, second: two integers of one class", "b1, true when less", [];
    CompareLessEqual = "compare_less_equal", "type: b1; first, second: two integers of one class",
        "b1, true when less or equal", [];
    CompareGreater = "compare_greater", "type: b1; first, second: two integers of one class",
        "b1, true when greater", [];
    CompareGreaterEqual = "compare_greater_equal", "type: b1; first, second: two integers of one class",
        "b1, true when greater or equal", [];
    Convert = "convert", "type: the target class; first: a value, its class the source with its signedness",
        "exact: widening, or narrowing whose value the target holds", [Overflow];
    ConvertWrap = "convert_wrap", "type: a narrower integer class; first: an integer", "the low bits", [];
    Field = "field", "type: the place's aggregate layout; first: the place; second: the field's index",
        "the place of the field, a ptr with the place's provenance", [];
    Local = "local", "type: the class or layout the slot holds",
        "a stack slot, allocated once at function entry, its own provenance, uninitialized; a ptr to it", [Stack];
    Element = "element", "type: the element's class or layout; first: a ptr to the elements; second: a u64 index",
        "the place `index` whole elements on, a ptr with the place's provenance", [];
    Store = "store", "type: the class written; first: the place; second: the value", "bytes written", [];
    Copy = "copy", "type: the layout copied, its size; first: the place written; second: the place read",
        "bytes written; the two places are one or do not overlap", [];
    Load = "load", "type: the class or layout read; first: a place; never `validated` before the phase of R-329, so \
        codegen raises neither trap yet",
        "the bytes read, an aggregate's a value no later write reaches; a `validated` load checks the valid patterns \
        of R-329: `b8`, enum, tag, `char` and a declared niche", [Tag, Uninitialized];
    Call = "call", "type: the result class, layout or void; first: the callee's symbol; second: the extra index of \
        the argument count and the arguments", "a direct call, the caller's context passed first, R-315", [Stack];
    CallValue = "call_value", "type: the result class, layout or void; first: a ptr to a nya function; second: the \
        extra index of the argument count and the arguments",
        "a call of the nya function a function value holds, the caller's context passed first, R-315", [Stack];
    CallC = "call_c", "type: the result class or void; first: a c_fn value; second: the extra index of the argument \
        count and the arguments", "a call by the C ABI of R-303, passing no context", [];
    Check = "check", "type: void; first: a b1; second: the extra index of the trap kind and the message's text symbol, \
        `Value::NONE` without one", "traps when false; never an assumption, R-348; its trap is the kind it names", [];
    Trap = "trap", "type: void; second: the extra index of the trap kind and the message, as `check`'s",
        "ends the thread's run at the crash handler, R-242; its trap is the kind it names", [];
    Jump = "jump", "type: void; first: the block; second: the extra index of the argument count and the arguments",
        "control transfer to the block, its arguments bound, scalars and pointers", [];
    Branch = "branch", "type: void; first: a b1; second: the extra index of the block taken when true, its argument \
        list's extra index, the block taken when false and its list's", "control transfer to one of two blocks", [];
    Switch = "switch", "type: void; first: an integer or b8; second: the extra index of the case count, the default \
        block and its argument list's extra index, then per case its value's four words, low first, its block and its \
        list's extra index", "control transfer to the case whose value the operand has, else to the default", [];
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
        matches!(self, Self::Return | Self::Jump | Self::Branch | Self::Switch | Self::Trap)
    }

    /// An opcode that gives no value.
    pub fn is_valueless(self) -> bool {
        self.is_terminator() || matches!(self, Self::Store | Self::Copy | Self::Check)
    }

    /// An opcode whose failure is a check of the program's own operation, so its instruction carries the site of
    /// R-121: every row that traps on its operands. `stack` is a guard page's and a `load`'s kinds come with its
    /// `validated` form.
    pub fn has_site(self) -> bool {
        matches!(
            self,
            Self::Add
                | Self::Subtract
                | Self::Multiply
                | Self::Divide
                | Self::Remainder
                | Self::ShiftLeft
                | Self::ShiftRight
                | Self::Convert
                | Self::Check
                | Self::Trap
        )
    }

    /// A compare, its result a `b1`.
    pub fn is_compare(self) -> bool {
        matches!(
            self,
            Self::Equal
                | Self::NotEqual
                | Self::CompareLess
                | Self::CompareLessEqual
                | Self::CompareGreater
                | Self::CompareGreaterEqual
        )
    }

    /// An instruction whose aggregate, or whose place for a `local`, codegen keeps in a stack slot of its own.
    pub fn has_slot(self) -> bool {
        matches!(
            self,
            Self::Local
                | Self::Load
                | Self::Call
                | Self::CallValue
                | Self::AddOverflow
                | Self::SubtractOverflow
                | Self::MultiplyOverflow
        )
    }

    pub fn is_shift(self) -> bool {
        matches!(self, Self::ShiftLeft | Self::ShiftRight)
    }

    /// `bit_and`, `bit_or`, `bit_xor` and `bit_not`, which also take `b1`.
    pub fn is_bitwise(self) -> bool {
        matches!(self, Self::BitAnd | Self::BitOr | Self::BitXor | Self::BitNot)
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
    fn trap_kinds_read_back_from_their_words() {
        for &kind in TrapKind::ALL {
            assert_eq!(TrapKind::from_word(kind as u32), Some(kind), "{}", kind.name());
        }
        assert_eq!(TrapKind::from_word(TrapKind::ALL.len() as u32), None);
    }

    #[test]
    fn every_row_trapping_on_its_operands_has_a_site() {
        for &opcode in Opcode::ALL {
            let checked = [TrapKind::Overflow, TrapKind::Division, TrapKind::Shift];
            let traps = opcode.row().traps.iter().any(|kind| checked.contains(kind));
            let named = matches!(opcode, Opcode::Check | Opcode::Trap);
            assert_eq!(opcode.has_site(), traps || named, "{opcode}");
        }
    }

    #[test]
    fn exact_arithmetic_traps_and_wrapping_does_not() {
        assert_eq!(Opcode::Add.row().traps, &[TrapKind::Overflow]);
        assert!(Opcode::AddWrap.row().traps.is_empty());
        assert_eq!(Opcode::Divide.row().traps, &[TrapKind::Division, TrapKind::Overflow]);
        assert_eq!(Opcode::ShiftRight.row().traps, &[TrapKind::Shift]);
        assert_eq!(Opcode::Load.row().traps, &[TrapKind::Tag, TrapKind::Uninitialized]);
    }
}
