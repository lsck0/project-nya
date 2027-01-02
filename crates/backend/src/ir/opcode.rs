//! The opcode table of COMPILER_SPEC, nya IR, R-347: each opcode's operands, meaning and traps, written once here, and
//! the lowering and every emitter are checked against it, never against each other. This file declares only rows of
//! that table, and every one of them; `asm`, whose block is R-241's, reports not supported before P8.
//!
//! How each row is encoded in an `Instruction`, its type word and its two operand words, is part of the row: a value
//! operand is a `Value`, a list lives in the function's `extra` at the index the operand holds, and an unused operand
//! is `Value::NONE`. A row whose type word names a class takes a vector of it too, lane by lane, where it says so, and
//! traps when any lane does. A block operand is a block's index; the blocks and arguments of a `branch` or `switch` are
//! a record in `extra`, read through `IrFunction::edges`.

use std::fmt;

/// A run time trap's kind, `meta.TrapKind`, in the order R-121 lists them: a `check` or a `trap` names any.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum TrapKind {
    Assert,
    Bounds,
    Overflow,
    Shift,
    Division,
    Tag,
    Alias,
    Predicate,
    Limit,
    Handle,
    Hole,
    /// Control passed a call returning `noreturn`, R-060.
    Unreachable,
    Unimplemented,
    Uninitialized,
    Memory,
    OutOfMemory,
    Stack,
    Fault,
}

const _: () = assert!(size_of::<TrapKind>() == 1);

const _: () = assert!(size_of::<Opcode>() == 2);
const _: () = assert!(OPCODES.len() == Opcode::ALL.len());

impl TrapKind {
    pub const ALL: &[TrapKind] = &[
        Self::Assert,
        Self::Bounds,
        Self::Overflow,
        Self::Shift,
        Self::Division,
        Self::Tag,
        Self::Alias,
        Self::Predicate,
        Self::Limit,
        Self::Handle,
        Self::Hole,
        Self::Unreachable,
        Self::Unimplemented,
        Self::Uninitialized,
        Self::Memory,
        Self::OutOfMemory,
        Self::Stack,
        Self::Fault,
    ];

    /// The kind an operand word of `check` and `trap` holds.
    pub fn from_word(word: u32) -> Option<Self> {
        Self::ALL.get(word as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Assert => "assert",
            Self::Bounds => "bounds",
            Self::Overflow => "overflow",
            Self::Shift => "shift",
            Self::Division => "division",
            Self::Tag => "tag",
            Self::Alias => "alias",
            Self::Predicate => "predicate",
            Self::Limit => "limit",
            Self::Handle => "handle",
            Self::Hole => "hole",
            Self::Unreachable => "unreachable",
            Self::Unimplemented => "unimplemented",
            Self::Uninitialized => "uninitialized",
            Self::Memory => "memory",
            Self::OutOfMemory => "out_of_memory",
            Self::Stack => "stack",
            Self::Fault => "fault",
        }
    }
}

/// How an atomic row orders the memory around it, the five of R-202 under C++20's model, R-333.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum MemoryOrdering {
    Relaxed,
    Acquire,
    Release,
    AcquireRelease,
    Sequential,
}

impl MemoryOrdering {
    pub const ALL: &[MemoryOrdering] =
        &[Self::Relaxed, Self::Acquire, Self::Release, Self::AcquireRelease, Self::Sequential];

    pub fn from_word(word: u32) -> Option<Self> {
        Self::ALL.get(word as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Relaxed => "relaxed",
            Self::Acquire => "acquire",
            Self::Release => "release",
            Self::AcquireRelease => "acquire_release",
            Self::Sequential => "sequential",
        }
    }

    /// An ordering `atomic_load` takes, and a failed `compare_exchange`, which only reads.
    pub fn orders_load(self) -> bool {
        matches!(self, Self::Relaxed | Self::Acquire | Self::Sequential)
    }

    /// An ordering `atomic_store` takes.
    pub fn orders_store(self) -> bool {
        matches!(self, Self::Relaxed | Self::Release | Self::Sequential)
    }
}

/// What an `atomic_rmw` writes, from the value it read and its operand, R-202; the arithmetic wraps.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum AtomicOperation {
    Exchange,
    Add,
    Subtract,
    BitAnd,
    BitOr,
    BitXor,
}

impl AtomicOperation {
    pub const ALL: &[AtomicOperation] =
        &[Self::Exchange, Self::Add, Self::Subtract, Self::BitAnd, Self::BitOr, Self::BitXor];

    pub fn from_word(word: u32) -> Option<Self> {
        Self::ALL.get(word as usize).copied()
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Exchange => "exchange",
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::BitAnd => "bit_and",
            Self::BitOr => "bit_or",
            Self::BitXor => "bit_xor",
        }
    }
}

const _: () = assert!(size_of::<MemoryOrdering>() == 1);
const _: () = assert!(size_of::<AtomicOperation>() == 1);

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
    Add = "add", "type: an integer class or a vector; first, second: two values of it", "the exact result", [Overflow];
    Subtract = "subtract", "type: an integer class or a vector; first, second: two values of it", "the exact result",
        [Overflow];
    Multiply = "multiply", "type: an integer class or a vector; first, second: two values of it", "the exact result",
        [Overflow];
    AddWrap = "add_wrap", "type: an integer class or a vector; first, second: two values of it",
        "the result modulo 2 to the width", [];
    SubtractWrap = "subtract_wrap", "type: an integer class or a vector; first, second: two values of it",
        "the result modulo 2 to the width", [];
    MultiplyWrap = "multiply_wrap", "type: an integer class or a vector; first, second: two values of it",
        "the result modulo 2 to the width", [];
    AddOverflow = "add_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    SubtractOverflow = "subtract_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    MultiplyOverflow = "multiply_overflow", "type: the layout of the tuple (T, b1); first, second: two values of T",
        "the wrapped result and a b1, true when the exact result does not fit", [];
    Divide = "divide", "type: an integer class or a vector; first, second: two values of it", "the truncating quotient",
        [Division, Overflow];
    Remainder = "remainder", "type: an integer class or a vector; first, second: two values of it",
        "the remainder of the truncating quotient", [Division, Overflow];
    DivideWrap = "divide_wrap", "type: an integer class or a vector; first, second: two values of it",
        "the truncating quotient; the first value over zero and for the minimum over -1", [];
    RemainderWrap = "remainder_wrap", "type: an integer class or a vector; first, second: two values of it",
        "the remainder of `divide_wrap`, 0 where it gives the first value for want of a quotient", [];
    ShiftLeft = "shift_left", "type: an integer class or a vector; first: a value of it; second: a count of any \
        integer class, or a vector of as many",
        "the bits shifted out are discarded", [Shift];
    ShiftRight = "shift_right", "type: an integer class or a vector; first: a value of it; second: a count of any \
        integer class, or a vector of as many",
        "the bits shifted out are discarded; arithmetic on signed types", [Shift];
    BitAnd = "bit_and", "type: an integer class, b1 or a vector; first, second: two values of it", "bitwise", [];
    BitOr = "bit_or", "type: an integer class, b1 or a vector; first, second: two values of it", "bitwise", [];
    BitXor = "bit_xor", "type: an integer class, b1 or a vector; first, second: two values of it", "bitwise", [];
    BitNot = "bit_not", "type: an integer class, b1 or a vector; first: a value of it", "bitwise", [];
    Equal = "equal", "type: b1, or its vector of as many lanes; first, second: two values of one type",
        "true when equal; floats compare as IEEE 754, NaN unordered", [];
    NotEqual = "not_equal", "type: b1, or its vector of as many lanes; first, second: two values of one type",
        "true when not equal; a NaN is unequal to every value", [];
    CompareLess = "compare_less", "type: b1, or its vector of as many lanes; first, second: two integers or floats of \
        one type", "true when less", [];
    CompareLessEqual = "compare_less_equal",
        "type: b1, or its vector of as many lanes; first, second: two integers or floats of one type",
        "true when less or equal", [];
    CompareGreater = "compare_greater",
        "type: b1, or its vector of as many lanes; first, second: two integers or floats of one type",
        "true when greater", [];
    CompareGreaterEqual = "compare_greater_equal",
        "type: b1, or its vector of as many lanes; first, second: two integers or floats of one type",
        "true when greater or equal", [];
    ReduceAnd = "reduce_and", "type: b1; first: a b1 vector", "true when every lane is", [];
    ReduceOr = "reduce_or", "type: b1; first: a b1 vector", "true when any lane is", [];
    FloatAdd = "float_add", "type: f32, f64 or a vector; first, second: two values of it",
        "IEEE 754, round to nearest even, subnormals kept", [];
    FloatSubtract = "float_subtract", "type: f32, f64 or a vector; first, second: two values of it",
        "IEEE 754, round to nearest even, subnormals kept", [];
    FloatMultiply = "float_multiply", "type: f32, f64 or a vector; first, second: two values of it",
        "IEEE 754, round to nearest even, subnormals kept", [];
    FloatDivide = "float_divide", "type: f32, f64 or a vector; first, second: two values of it",
        "IEEE 754, round to nearest even, subnormals kept", [];
    FloatMultiplyAdd = "float_multiply_add", "type: f32, f64 or a vector; first: a value of it; second: the extra \
        index of the value it is multiplied by and the value added", "the exact sum, rounded once", [];
    FloatNegate = "float_negate", "type: f32, f64 or a vector; first: a value of it",
        "the sign bit flipped, NaN included", [];
    Convert = "convert", "type: the target class or a vector; first: a value of as many lanes, its class the source \
        with its signedness",
        "exact: widening, or narrowing, float to integer and integer to float whose value the target holds",
        [Overflow];
    ConvertWrap = "convert_wrap", "type: an integer class no wider, or a vector; first: an integer of as many lanes",
        "the low bits", [];
    ConvertRound = "convert_round", "type: a float class or a vector; first: an integer or float of as many lanes; or \
        an integer class and a float", "to nearest, ties to even; NaN, an infinity or a value past an integer target \
        traps", [Overflow];
    ConvertTruncate = "convert_truncate", "type: an integer class or a vector; first: a float of as many lanes",
        "toward zero; NaN, an infinity or a value past the target traps", [Overflow];
    ConvertSaturate = "convert_saturate", "type: an integer class or a vector; first: an integer or float of as many \
        lanes", "clamped to the target's range, NaN to zero", [];
    Bitcast = "bitcast", "type: a class or vector; first: a value of as many bits; a ptr only from and to u64 and s64",
        "the same bits", [];
    Field = "field", "type: the place's aggregate layout; first: the place; second: the field's index",
        "the place of the field, a ptr with the place's provenance", [];
    Local = "local", "type: the class or layout the slot holds",
        "a stack slot, allocated once at function entry, its own provenance, uninitialized; a ptr to it", [Stack];
    Context = "context", "type: ptr; no operands", "the function's own context pointer", [];
    Element = "element", "type: the element's class or layout; first: a ptr to the elements; second: a u64 index",
        "the place `index` whole elements on, a ptr with the place's provenance", [];
    Store = "store", "type: the class or vector written; first: the place; second: the value", "bytes written", [];
    Copy = "copy", "type: the layout copied, its size; first: the place written; second: the place read",
        "bytes written; the two places are one or do not overlap", [];
    Load = "load", "type: the class, vector or layout read; first: a place; second: `Value::NONE`, or for a \
        `validated` load of a class the extra index of its range count and each range's lowest and highest valid \
        value, four words each, low first", "the bytes read, an aggregate's a value no later write reaches; a \
        `validated` load traps `tag` on a value outside the valid patterns of R-329: `b8`, enum, tag, `char` and a \
        declared niche; `uninitialized` is raised from P6", [Tag, Uninitialized];
    AtomicLoad = "atomic_load", "type: an integer class or ptr; first: a place; second: the ordering",
        "the value read, atomically", [];
    AtomicStore = "atomic_store", "type: an integer class or ptr; first: a place; second: the extra index of the value \
        and the ordering", "the value written, atomically", [];
    AtomicRmw = "atomic_rmw", "type: an integer class or ptr; first: a place; second: the extra index of the \
        operation, the value and the ordering", "the value the place held, replaced in one step; a ptr only exchanges",
        [];
    CompareExchange = "compare_exchange", "type: the layout of the tuple (T, b1); first: a place; second: the extra \
        index of the expected value, the desired one, the ordering of success and the ordering of failure",
        "the value the place held, and true when it was the expected one and the desired one is stored", [];
    CompareExchangeWeak = "compare_exchange_weak", "as `compare_exchange`'s",
        "`compare_exchange`, which may fail though the value is the expected one", [];
    Fence = "fence", "type: void; first: the ordering", "orders the thread's other atomics; relaxed orders nothing", [];
    Call = "call", "type: the result class, layout or void; first: the callee's symbol; second: the extra index of \
        the argument count and the arguments", "a direct call, the caller's context passed first, R-315", [Stack];
    CallValue = "call_value", "type: the result class, layout or void; first: a ptr to a nya function, a function \
        value's code; second: the extra index of the argument count and the arguments, its environment the first",
        "a call through a function value, the caller's context passed first, R-315, and the environment where only a \
        closure's code reads it, R-053", [Stack];
    CallC = "call_c", "type: the result class, vector, layout or void; first: a c_fn value; second: the extra index \
        of the argument count and the arguments", "a call by the C ABI of R-303, passing no context", [];
    CallCVariadic = "call_c_variadic", "type: as `call_c`'s; first: a c_fn value of a variadic C function; second: the \
        extra index of the number of its own parameters, then the argument count and the arguments, those after its \
        own promoted", "a call by the C ABI of R-303, passing no context", [];
    TailCall = "tail_call", "type: the function's result; first: the callee's symbol; second: the extra index of the \
        argument count and the arguments", "a call that replaces the frame and gives the function its result, R-390",
        [];
    Yield = "yield", "type: void; first: the source site's number", "a schedule point of R-314, an opaque call, R-350",
        [];
    Asm = "asm", "the block of R-241, P8", "what the block declares", [];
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

impl Opcode {
    pub fn row(self) -> &'static OpcodeRow {
        &OPCODES[self as usize]
    }

    pub fn name(self) -> &'static str {
        self.row().name
    }

    /// The opcodes the compiler builds, verifies and generates today: every row but those of a later phase.
    pub fn landed() -> impl Iterator<Item = Self> {
        Self::ALL.iter().copied().filter(|opcode| opcode.phase().is_none())
    }

    /// The phase that brings what a row does when it lands after the row, at which every use of the row stops.
    pub fn phase(self) -> Option<&'static str> {
        (self == Self::Asm).then_some("P8")
    }

    /// Stops at a row whose phase has not landed.
    #[track_caller]
    pub fn not_supported(self) -> ! {
        let phase = self.phase().unwrap_or_else(|| panic!("`{self}` is a landed row"));
        harness::not_supported(phase)
    }

    /// The opcode whose two bytes are `value`.
    pub fn from_u16(value: u16) -> Option<Self> {
        Self::ALL.get(usize::from(value)).copied()
    }

    /// An opcode that ends its block.
    pub fn is_terminator(self) -> bool {
        matches!(self, Self::Return | Self::Jump | Self::Branch | Self::Switch | Self::Trap | Self::TailCall)
    }

    /// An opcode that gives no value.
    pub fn is_valueless(self) -> bool {
        self.is_terminator()
            || matches!(self, Self::Store | Self::Copy | Self::Check | Self::AtomicStore | Self::Fence | Self::Yield)
    }

    /// An opcode whose failure is a check of the program's own operation, so its instruction carries the site of
    /// R-121: every row that traps on its operands. `stack` is a guard page's, and a `load` has one in its
    /// `validated` form alone, `Instruction::has_site`.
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
                | Self::ConvertRound
                | Self::ConvertTruncate
                | Self::Check
                | Self::Trap
        )
    }

    /// `float_add`, `float_subtract`, `float_multiply` and `float_divide`.
    pub fn is_float_binary(self) -> bool {
        matches!(self, Self::FloatAdd | Self::FloatSubtract | Self::FloatMultiply | Self::FloatDivide)
    }

    pub fn is_conversion(self) -> bool {
        matches!(
            self,
            Self::Convert | Self::ConvertWrap | Self::ConvertRound | Self::ConvertTruncate | Self::ConvertSaturate
        )
    }

    /// A compare, its result a `b1` per lane.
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

    /// An instruction whose aggregate, a passed one too, or whose place for a `local`, codegen keeps in a stack slot of
    /// its own.
    pub fn has_slot(self) -> bool {
        matches!(
            self,
            Self::Local
                | Self::Load
                | Self::Call
                | Self::CallValue
                | Self::CallC
                | Self::CallCVariadic
                | Self::TailCall
                | Self::AddOverflow
                | Self::SubtractOverflow
                | Self::MultiplyOverflow
                | Self::CompareExchange
                | Self::CompareExchangeWeak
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
