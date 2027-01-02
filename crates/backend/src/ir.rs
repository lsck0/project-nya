//! nya IR, COMPILER_SPEC, nya IR: per function a typed SSA CFG with block arguments in flat arrays, blocks,
//! 16-byte instructions, `extra` for every variable-length operand and `layouts`, the function's own aggregate
//! layouts, and per module the symbols its functions name. An instruction's type is a machine class or a layout
//! index, never a `TypeId`, and no hash reads an id value: a symbol hashes as its kind and bytes, a layout as its
//! contents, R-017.
//!
//! A value is an instruction's index, or a block argument tagged by `Value::ARGUMENT`, the index in `extra` where the
//! argument's type sits. An aggregate's value is the address of its bytes, R-294: a `const` of a layout is read-only
//! data, `field` steps into it, and `load` reads a scalar out of a place or, over a layout, the whole aggregate, a
//! value no later write to the place reaches. The entry block's arguments are the function's parameters; the context
//! pointer, R-315, is not among them, since every nya function takes it first and codegen passes it, so the IR names it
//! nowhere until P5 reads its fields.
//!
//! A block ends in its one terminator, `jump`, `branch`, `switch`, `return`, `tail_call` or `trap`, and its edges name
//! blocks by index and pass each block's arguments, so no value crosses a join any other way. A block's instructions
//! follow the earlier blocks', so every value has a lower index than its uses.
//!
//! An instruction that checks its operands has a site, R-121: the byte offset of the token whose check fails, in the
//! copy of the function's declaration, so moving the declaration leaves its IR and hash equal. `sites_place` gives
//! each its line and column in the file, which the hash never reads.
//!
//! `module_verify`, R-347, checks a module and stops at the first broken rule:
//!
//! 1. `module_name_verify`, `pointer_sizes_verify`, `symbol_verify` and `symbol_kinds_verify`: the module's name, the
//!    one size of its functions' pointers, and its symbols.
//! 2. `functions_by_name`, `entry_verify` and `c_symbols_verify`: each function is defined once, the entry is one of
//!    them, and each function C calls has a C symbol of its own.
//! 3. `function_verify`, once per function: its layouts, signature, blocks, frame, sites and cleanup scopes.
//! 4. `instruction_verify`, once per instruction: its types, and each operand defined at a lower index in a block that
//!    dominates its use; for a terminator its edges, block arguments and cleanup edges, for a call one signature.
//!
//! A `defer` begins a cleanup scope, R-056: the blocks begun while it is live lie in it, and the only edges that leave
//! it, its cleanup edges, enter a block that runs its deferred code, one expansion per exit, in the scope around it. A
//! `return` and a `tail_call` stand in no cleanup scope, so a function's last cleanup edge is taken before either; a
//! `trap` runs no `defer`.
//!
//! The size of a `ptr` is the target's, R-012. Each function holds it, `IrFunction::pointer_bytes`, since its sizes,
//! its frame and its hash are read without its module. The functions of a module agree, and `Module::pointer_bytes` is
//! the size they share.

pub mod frame;
pub mod opcode;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use frame::FrameScratch;
use frontend::lang;
use frontend::layout::FRAME_BYTES_MAX;
use harness::log::Level;
use nya_native::target::{POINTER_BYTES_MAX, TARGETS};
use opcode::{AtomicOperation, MemoryOrdering, Opcode, TrapKind};
use xxhash_rust::xxh3::Xxh3;

// ------------------------------------------------------------------------------------------------------------ types

/// The size of a pointer in a function whose builder is told no other. The dump and the hash's bytes say the size only
/// where it is another.
const POINTER_BYTES_USUAL: u32 = POINTER_BYTES_MAX;

fn pointer_bytes_held(pointer_bytes: u32) -> u8 {
    u8::try_from(pointer_bytes).expect("a pointer has fewer than 256 bytes")
}

/// A machine class, R-347: `b1` and `b8`, the integers, the floats and `ptr`. A vector is a `Type` over one. `f16`
/// only moves and converts, R-199: no arithmetic and no compare takes it.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum Class {
    Void,
    B1,
    B8,
    U8,
    U16,
    U32,
    U64,
    U128,
    S8,
    S16,
    S32,
    S64,
    S128,
    F16,
    F32,
    F64,
    Pointer,
}

impl Class {
    pub const ALL: &[Class] = &[
        Self::Void,
        Self::B1,
        Self::B8,
        Self::U8,
        Self::U16,
        Self::U32,
        Self::U64,
        Self::U128,
        Self::S8,
        Self::S16,
        Self::S32,
        Self::S64,
        Self::S128,
        Self::F16,
        Self::F32,
        Self::F64,
        Self::Pointer,
    ];
    pub const INTEGERS: &[Class] =
        &[Self::U8, Self::U16, Self::U32, Self::U64, Self::U128, Self::S8, Self::S16, Self::S32, Self::S64, Self::S128];
    pub const FLOATS: &[Class] = &[Self::F16, Self::F32, Self::F64];

    pub fn name(self) -> &'static str {
        match self {
            Self::Void => "void",
            Self::B1 => "b1",
            Self::B8 => "b8",
            Self::U8 => "u8",
            Self::U16 => "u16",
            Self::U32 => "u32",
            Self::U64 => "u64",
            Self::U128 => "u128",
            Self::S8 => "s8",
            Self::S16 => "s16",
            Self::S32 => "s32",
            Self::S64 => "s64",
            Self::S128 => "s128",
            Self::F16 => "f16",
            Self::F32 => "f32",
            Self::F64 => "f64",
            Self::Pointer => "ptr",
        }
    }

    /// The value's width in bits: `b1` is one bit, `void` none, and a `ptr` as wide as the widest target's. Whoever
    /// needs a `ptr`'s own width asks `bits_in`.
    pub fn bits(self) -> u32 {
        self.bits_in(POINTER_BYTES_USUAL)
    }

    /// `bits` where a pointer takes `pointer_bytes`.
    pub fn bits_in(self, pointer_bytes: u32) -> u32 {
        match self {
            Self::Void => 0,
            Self::B1 => 1,
            Self::B8 | Self::U8 | Self::S8 => 8,
            Self::U16 | Self::S16 | Self::F16 => 16,
            Self::U32 | Self::S32 | Self::F32 => 32,
            Self::U64 | Self::S64 | Self::F64 => 64,
            Self::U128 | Self::S128 => 128,
            Self::Pointer => 8 * pointer_bytes,
        }
    }

    /// Bytes in memory, which is also the alignment: a `b1` takes a byte, R-294, and a `ptr` what `bits` says.
    pub fn bytes(self) -> u32 {
        self.bits().div_ceil(8)
    }

    /// `bytes` where a pointer takes `pointer_bytes`.
    pub fn bytes_in(self, pointer_bytes: u32) -> u32 {
        self.bits_in(pointer_bytes).div_ceil(8)
    }

    pub fn is_integer(self) -> bool {
        matches!(
            self,
            Self::U8
                | Self::U16
                | Self::U32
                | Self::U64
                | Self::U128
                | Self::S8
                | Self::S16
                | Self::S32
                | Self::S64
                | Self::S128
        )
    }

    pub fn is_float(self) -> bool {
        matches!(self, Self::F16 | Self::F32 | Self::F64)
    }

    /// A float with arithmetic, R-199.
    pub fn is_arithmetic_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Self::S8 | Self::S16 | Self::S32 | Self::S64 | Self::S128)
    }

    pub fn is_boolean(self) -> bool {
        matches!(self, Self::B1 | Self::B8)
    }

    /// An integer, `b1` or `b8`: what `convert` takes beside the floats, the booleans as unsigned.
    pub fn is_bit_pattern(self) -> bool {
        self.is_integer() || self.is_boolean()
    }

    pub fn from_index(index: u32) -> Option<Self> {
        Self::ALL.get(index as usize).copied()
    }
}

/// The lane counts of a vector, R-045.
pub const VECTOR_LANES: &[u32] = &[2, 3, 4, 8, 16, 32, 64];
/// The widest vector, R-045, a `b1` lane counted as the byte it takes in memory.
pub const VECTOR_BYTES_MAX: u32 = 64;

/// An instruction's type word: a `Class`, a vector as its lane's class with its lane count above `LANES_SHIFT`, or with
/// `Type::LAYOUT` set, an index into the function's layouts.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Type(pub u32);

impl Type {
    pub const LAYOUT: u32 = 1 << 31;
    pub const LANES_SHIFT: u32 = 8;
    pub const VOID: Self = Self::class(Class::Void);

    pub const fn class(class: Class) -> Self {
        Self(class as u32)
    }

    pub const fn vector(lane: Class, lanes: u32) -> Self {
        Self(lane as u32 | lanes << Self::LANES_SHIFT)
    }

    pub const fn layout(index: u32) -> Self {
        Self(index | Self::LAYOUT)
    }

    pub fn as_class(self) -> Option<Class> {
        if self.0 & Self::LAYOUT == 0 { Class::from_index(self.0) } else { None }
    }

    pub fn as_layout(self) -> Option<u32> {
        (self.0 & Self::LAYOUT != 0).then_some(self.0 & !Self::LAYOUT)
    }

    /// A vector's lane class and lane count, `None` for one R-045 does not have.
    pub fn as_vector(self) -> Option<(Class, u32)> {
        let lanes = self.0 >> Self::LANES_SHIFT;
        let lane = Class::from_index(self.0 & ((1 << Self::LANES_SHIFT) - 1))?;
        let valid = VECTOR_LANES.contains(&lanes)
            && !matches!(lane, Class::Void | Class::Pointer)
            && lanes.next_power_of_two() * lane.bytes() <= VECTOR_BYTES_MAX;
        valid.then_some((lane, lanes))
    }

    /// The class each lane has and the lanes, a scalar's one; `None` for an aggregate.
    pub fn as_lanes(self) -> Option<(Class, u32)> {
        self.as_class().map(|class| (class, 1)).or_else(|| self.as_vector())
    }

    /// The class each lane has, a scalar its own.
    pub fn lane(self) -> Option<Class> {
        self.as_lanes().map(|(lane, _)| lane)
    }

    /// This type with lanes of `lane`, as many as it has.
    pub fn with_lane(self, lane: Class) -> Self {
        self.as_vector().map_or(Self::class(lane), |(_, lanes)| Self::vector(lane, lanes))
    }

    pub fn is_void(self) -> bool {
        self == Self::VOID
    }
}

/// An aggregate's layout: its size, alignment and fields, each field four words of `extra`, its offset's low and high
/// halves, its type and its own alignment. An array is one field at 0, repeated to the layout's size. A layout of some
/// size without fields is C's `long double`, R-304, whose bytes only C reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Layout {
    pub size: u64,
    pub align: u32,
    pub fields_start: u32,
    pub field_count: u32,
    /// A C union, every field at 0, which C passes unlike a struct of the same bytes, R-303. A nya union is none: its
    /// layout is a tag and its payloads.
    pub is_union: bool,
}

/// The words of `extra` one field takes.
pub const FIELD_WORDS: u32 = 4;

/// A field of a layout, read out of `extra`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    pub offset: u64,
    pub field_type: Type,
    /// The alignment the field was given by itself, 0 where it has its type's: a C call may pass the two apart, R-303.
    pub align: u32,
}

/// An SSA value: an instruction's index, or with `Value::ARGUMENT` set, the `extra` index of a block argument's type.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct Value(pub u32);

impl Value {
    pub const ARGUMENT: u32 = 1 << 31;
    /// An operand word left unused.
    pub const NONE: Self = Self(u32::MAX);

    pub fn argument(extra_index: u32) -> Self {
        Self(extra_index | Self::ARGUMENT)
    }

    pub fn as_argument(self) -> Option<u32> {
        (self != Self::NONE && self.0 & Self::ARGUMENT != 0).then_some(self.0 & !Self::ARGUMENT)
    }

    pub fn as_instruction(self) -> Option<u32> {
        (self.0 & Self::ARGUMENT == 0).then_some(self.0)
    }
}

/// No cleanup scope: of a block outside any `defer`, of one that runs no deferred code and of an outermost scope.
pub const CLEANUP_NONE: u32 = u32::MAX;

/// A block: its arguments, a range of `extra` holding their types, its range of instructions, the last its terminator,
/// the innermost cleanup scope live in it, and the one whose deferred code it begins, which its edges leave.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Block {
    pub arguments_start: u32,
    pub argument_count: u32,
    pub instructions_start: u32,
    pub instruction_count: u32,
    pub cleanup_scope: u32,
    pub cleanup_of: u32,
}

/// One instruction, 16 bytes: its opcode, its type word and two operand words, read as its row in `opcode.rs` says.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Instruction {
    pub opcode: Opcode,
    pub type_word: Type,
    pub operands: [u32; 2],
}

impl Instruction {
    /// An instruction whose failed check is reported at a site, R-121: a row that checks its operands, and a
    /// `validated` load.
    pub fn has_site(&self) -> bool {
        self.opcode.has_site() || (self.opcode == Opcode::Load && self.operands[1] != Value::NONE.0)
    }
}

/// The offset of an instruction without a site.
pub const SITE_NONE: u32 = u32::MAX;

/// Where a trap of an instruction is reported, R-121: the byte offset, in the copy of the function's declaration, of
/// the token whose check failed, and its line and byte column in the file, both from 1, 0 until `sites_place`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TrapSite {
    pub instruction: u32,
    pub offset: u32,
    pub line: u32,
    pub column: u32,
}

/// An edge of a terminator: the block it enters and the values it passes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Edge<'function> {
    pub block: u32,
    pub arguments: &'function [u32],
}

/// The words of `extra` a `switch` writes per case: its value's four, its block and its argument list.
const CASE_WORDS: usize = 6;
/// The words of `extra` a `validated` load writes per range: its lowest and its highest value's four.
const RANGE_WORDS: usize = 8;

/// The function an instrumented build's `yield` calls, by nya's convention with the site's number as its one argument,
/// R-350; the build's scheduler defines it, R-314.
pub const YIELD_SYMBOL: &str = "__nya_yield";
/// The prefix of the symbols codegen names itself, so no other function defines one.
pub const NYA_RESERVED_PREFIX: &[u8] = lang::NYA_RESERVED_PREFIX.as_bytes();

/// A symbol's index in its module's table.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct SymbolIndex(pub u32);

/// What a symbol names. A `Constant` is one that a single module of the program defines, `Symbols::constants`, by its
/// stable symbol, R-225.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum SymbolKind {
    /// A nya function by its stable symbol, R-025, defined in this module or another.
    Function,
    /// A C function a `@c_import` names, R-057.
    CFunction,
    /// A string literal's bytes, R-106: read-only data with a zero byte after them.
    Text,
    /// A block of a constant's read-only data, R-070, its symbol's bytes a `Data` record.
    Data,
    Constant,
}

impl SymbolKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::CFunction => "c_function",
            Self::Text => "text",
            Self::Data => "data",
            Self::Constant => "constant",
        }
    }
}

/// A symbol: its kind and its bytes, a range of the table's byte array.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Symbol {
    pub kind: SymbolKind,
    pub bytes_start: u32,
    pub bytes_end: u32,
}

/// The word of a data record's relocation that names the record itself.
const DATA_ITSELF: u32 = u32::MAX;

/// An address in a block of data: the zero bytes at `offset` that hold it, as many as a pointer has, and `addend` bytes
/// past the start of what it names, an earlier block, a constant or a function, or the block itself where `symbol` is `None`. The
/// address may lie outside its block, R-327.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DataRelocation {
    pub offset: u32,
    pub addend: i64,
    pub symbol: Option<SymbolIndex>,
}

impl DataRelocation {
    const RECORD_BYTES: usize = 16;

    /// Its offset, its symbol and its addend, little endian.
    fn to_record(self) -> [u8; Self::RECORD_BYTES] {
        let symbol = self.symbol.map_or(DATA_ITSELF, |symbol| symbol.0);
        let words = u128::from(self.offset) | u128::from(symbol) << 32 | u128::from(self.addend as u64) << 64;
        words.to_le_bytes()
    }

    fn of_record(record: [u8; Self::RECORD_BYTES]) -> Self {
        let words = u128::from_le_bytes(record);
        let symbol = Some((words >> 32) as u32).filter(|&symbol| symbol != DATA_ITSELF);
        Self { offset: words as u32, addend: (words >> 64) as i64, symbol: symbol.map(SymbolIndex) }
    }
}

/// A data symbol's record, borrowed: the hash of what it holds, equal in every module for equal data since it reads no
/// symbol's index, its alignment, its relocations and its bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Data<'symbols> {
    pub hash: [u8; 16],
    pub align: u32,
    pub bytes: &'symbols [u8],
    relocations: &'symbols [[u8; DataRelocation::RECORD_BYTES]],
}

impl<'symbols> Data<'symbols> {
    /// Its hash, alignment and relocation count.
    const HEAD_BYTES: usize = 16 + 4 + 4;

    fn read(record: &'symbols [u8]) -> Option<Self> {
        let (hash, rest) = record.split_first_chunk::<16>()?;
        let (align, rest) = rest.split_first_chunk::<4>()?;
        let (count, rest) = rest.split_first_chunk::<4>()?;
        let relocations_bytes = u32::from_le_bytes(*count) as usize * DataRelocation::RECORD_BYTES;
        let (relocations, bytes) = rest.split_at_checked(relocations_bytes)?;
        let (relocations, _) = relocations.as_chunks();
        Some(Self { hash: *hash, align: u32::from_le_bytes(*align), bytes, relocations })
    }

    pub fn relocations(&self) -> impl Iterator<Item = DataRelocation> + use<'symbols> {
        self.relocations.iter().map(|&record| DataRelocation::of_record(record))
    }

    /// The hash as the name one copy of the data has across a program's modules.
    pub fn symbol_name(&self) -> String {
        format!("__nya_data_{:032x}", u128::from_be_bytes(self.hash))
    }
}

/// A constant that the module defines for the whole program: its `Constant` symbol and the block of its own bytes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ConstantDefinition {
    pub name: SymbolIndex,
    pub data: SymbolIndex,
}

const _: () = assert!(size_of::<ConstantDefinition>() == 8);

/// The symbols a module's functions name, their bytes in one array, and the constants it defines. `context` is the data
/// that the program's context starts as, R-200, in a module that C enters, if the program names `context`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Symbols {
    pub entries: Vec<Symbol>,
    pub bytes: Vec<u8>,
    pub constants: Vec<ConstantDefinition>,
    pub context: Option<SymbolIndex>,
}

impl Symbols {
    pub fn add(&mut self, kind: SymbolKind, bytes: &[u8]) -> SymbolIndex {
        let bytes_start = self.bytes.len() as u32;
        self.bytes.extend_from_slice(bytes);
        self.entries.push(Symbol { kind, bytes_start, bytes_end: self.bytes.len() as u32 });
        SymbolIndex(self.entries.len() as u32 - 1)
    }

    /// The record of a block of data, the bytes of its `SymbolKind::Data` symbol; its relocations name symbols of this
    /// table, in the order of their offsets.
    pub fn data_record(&self, align: u32, bytes: &[u8], relocations: &[DataRelocation]) -> Vec<u8> {
        let relocations_bytes = relocations.len() * DataRelocation::RECORD_BYTES;
        let mut record = Vec::with_capacity(Data::HEAD_BYTES + relocations_bytes + bytes.len());
        record.extend_from_slice(&self.data_hash(align, bytes, relocations.iter().copied()));
        record.extend_from_slice(&align.to_le_bytes());
        record.extend_from_slice(&(relocations.len() as u32).to_le_bytes());
        for relocation in relocations {
            record.extend_from_slice(&relocation.to_record());
        }
        record.extend_from_slice(bytes);
        record
    }

    /// The hash of a block of data, what its relocations name by their own contents.
    fn data_hash(&self, align: u32, bytes: &[u8], relocations: impl Iterator<Item = DataRelocation>) -> [u8; 16] {
        let mut state = Xxh3::new();
        state.update(&align.to_le_bytes());
        state.update(&(bytes.len() as u64).to_le_bytes());
        state.update(bytes);
        for relocation in relocations {
            state.update(&relocation.offset.to_le_bytes());
            state.update(&relocation.addend.to_le_bytes());
            match relocation.symbol {
                Some(symbol) => self.symbol_hash(symbol, &mut state),
                None => state.update(&DATA_ITSELF.to_le_bytes()),
            }
        }
        state.digest128().to_be_bytes()
    }

    /// What tells a symbol in every module: its kind and its bytes, of a block of data the hash of its record alone,
    /// whose relocations are indexes of this table.
    fn symbol_identity(&self, index: SymbolIndex) -> Option<(SymbolKind, &[u8])> {
        let symbol = self.get(index)?;
        let bytes = self.symbol_bytes(symbol);
        Some((symbol.kind, self.data(index).map_or(bytes, |_| &bytes[..16])))
    }

    /// Adds what a symbol is to a hash.
    fn symbol_hash(&self, index: SymbolIndex, state: &mut Xxh3) {
        let Some((kind, identity)) = self.symbol_identity(index) else {
            return state.update(&u32::MAX.to_le_bytes());
        };
        state.update(&[kind as u8]);
        state.update(&(identity.len() as u32).to_le_bytes());
        state.update(identity);
    }

    /// A data symbol's record, `None` for a symbol of another kind.
    pub fn data(&self, index: SymbolIndex) -> Option<Data<'_>> {
        let symbol = self.get(index).filter(|symbol| symbol.kind == SymbolKind::Data)?;
        Data::read(self.symbol_bytes(symbol))
    }

    /// Calls `found` with the symbol, or with those a block of data names, through every block it points into. `met`
    /// holds the blocks followed before, which are not followed again.
    pub fn names_through_data(
        &self,
        symbol: SymbolIndex,
        met: &mut BTreeSet<SymbolIndex>,
        mut found: impl FnMut(SymbolIndex),
    ) {
        if self.data(symbol).is_none() {
            return found(symbol);
        }
        let mut waiting = vec![symbol];
        while let Some(symbol) = waiting.pop() {
            match self.data(symbol) {
                Some(data) if met.insert(symbol) => {
                    waiting.extend(data.relocations().filter_map(|relocation| relocation.symbol));
                }
                Some(_) => {}
                None => found(symbol),
            }
        }
    }

    /// Whether a data symbol's record is one `data_record` writes: its relocations fill zeroed pointers of its bytes,
    /// of `pointer_bytes` each, in order, each naming the start of a function, or any distance from this block, an
    /// earlier one or a constant.
    fn data_is_valid(&self, index: SymbolIndex, pointer_bytes: u32) -> bool {
        let Some(data) = self.data(index) else { return false };
        let mut end = 0;
        let relocations_valid = data.relocations().all(|relocation| {
            let start = u64::from(relocation.offset);
            let slot = data.bytes.get(start as usize..start as usize + pointer_bytes as usize);
            let follows = start >= end && slot.is_some_and(|slot| slot.iter().all(|&byte| byte == 0));
            end = start + u64::from(pointer_bytes);
            let Some(symbol) = relocation.symbol else { return follows };
            if symbol >= index {
                return false;
            }
            let names_target = match self.get(symbol).map(|symbol| symbol.kind) {
                Some(SymbolKind::Data) => self.data(symbol).is_some(),
                Some(SymbolKind::Function) => relocation.addend == 0,
                Some(SymbolKind::Constant) => true,
                _ => false,
            };
            follows && names_target
        });
        relocations_valid
            && data.align.is_power_of_two()
            && data.hash == self.data_hash(data.align, data.bytes, data.relocations())
    }

    pub fn get(&self, index: SymbolIndex) -> Option<Symbol> {
        self.entries.get(index.0 as usize).copied()
    }

    pub fn symbol_bytes(&self, symbol: Symbol) -> &[u8] {
        self.bytes.get(symbol.bytes_start as usize..symbol.bytes_end as usize).unwrap_or_default()
    }

    /// Whether the symbol is one of `kind` and `bytes`.
    pub(crate) fn holds(&self, index: SymbolIndex, kind: SymbolKind, bytes: &[u8]) -> bool {
        self.get(index).is_some_and(|symbol| symbol.kind == kind && self.symbol_bytes(symbol) == bytes)
    }

    /// The symbol's bytes as text, lossy where they are not UTF-8; a block of data as its alignment, its bytes and what
    /// its relocations name, another block by its hash.
    pub fn text(&self, index: SymbolIndex) -> String {
        if let Some(data) = self.data(index) {
            let bytes: String = data.bytes.iter().map(|byte| format!("{byte:02x}")).collect();
            let relocations = data.relocations().map(|DataRelocation { offset, addend, symbol }| {
                let name = symbol.map_or("itself".to_owned(), |symbol| match self.data(symbol) {
                    Some(target) => target.symbol_name(),
                    None => self.text(symbol),
                });
                format!(" @{offset}={name}{addend:+}")
            });
            return format!("align {} 0x{bytes}{}", data.align, relocations.collect::<String>());
        }
        self.get(index)
            .map(|symbol| String::from_utf8_lossy(self.symbol_bytes(symbol)).into_owned())
            .unwrap_or_default()
    }
}

/// One function's IR. Its lifetimes say where the lifetime of each value in a stack slot ends, R-327, in instruction
/// order; one not named lives as long as the call. They lie in `extra` from `lifetimes_start`, a count and then each
/// lifetime's instruction and end, so that a function has no list of them to make; `u32::MAX` for none.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IrFunction {
    pub symbol: SymbolIndex,
    pub result: Type,
    pub blocks: Vec<Block>,
    pub instructions: Vec<Instruction>,
    pub extra: Vec<u32>,
    pub layouts: Vec<Layout>,
    /// Each cleanup scope's parent, the scope live around its `defer`, R-056.
    pub cleanup_scopes: Vec<u32>,
    /// The site of each instruction that has one, `Instruction::has_site`, in instruction order.
    pub sites: Vec<TrapSite>,
    /// The file the sites lie in, as its diagnostics name it, R-121: a text symbol, `None` until `sites_place`.
    pub path: Option<SymbolIndex>,
    /// The C function C calls this one as, R-058, by C's convention.
    pub c_symbol: Option<SymbolIndex>,
    /// Whether it is a closure's code, R-053: its first parameter is the address of the environment, which a
    /// `call_value` alone passes, and which code generation reads before anything else the function does.
    pub takes_environment: bool,
    pub pointer_bytes: u8,
    pub lifetimes_start: u32,
}

/// No lifetimes in `extra`.
const LIFETIMES_NONE: u32 = u32::MAX;

/// The lists a builder keeps of the lifetimes while it builds: `live` the instructions whose slot lives, `ended` the
/// lifetimes that ended. A thread builds one function after another and keeps them from one to the next, so that the
/// allocator is called when a function needs more than any before it, never once for each function.
#[derive(Default)]
struct LifetimeScratch {
    live: Vec<u32>,
    ended: Vec<Lifetime>,
}

thread_local! {
    /// The scratch the thread's last finished builder gave back.
    static LIFETIME_SCRATCH: std::cell::Cell<LifetimeScratch> = std::cell::Cell::new(LifetimeScratch::default());
}

impl LifetimeScratch {
    fn take() -> Self {
        let mut scratch = LIFETIME_SCRATCH.take();
        scratch.live.clear();
        scratch.ended.clear();
        scratch
    }

    fn give_back(self) {
        LIFETIME_SCRATCH.set(self);
    }
}

impl IrFunction {
    /// The words of the lifetimes in `extra`, an instruction and an end for each; none where `lifetimes_start` names none
    /// or lies outside `extra`.
    fn lifetime_words(&self) -> &[u32] {
        let count_at = self.lifetimes_start as usize;
        let Some(&count) = self.extra.get(count_at) else { return &[] };
        let first_word = count_at + 1;
        self.extra.get(first_word..first_word + 2 * count as usize).unwrap_or(&[])
    }

    /// The lifetimes, by the instruction whose slot they are.
    pub fn lifetimes(&self) -> impl ExactSizeIterator<Item = Lifetime> + '_ {
        self.lifetime_words().as_chunks::<2>().0.iter().map(|&[instruction, end]| Lifetime { instruction, end })
    }

    /// The instruction before which a pointer to what `instruction` holds is used, `None` where its lifetime is not
    /// stated.
    pub fn lifetime_end(&self, instruction: u32) -> Option<u32> {
        let (pairs, _) = self.lifetime_words().as_chunks::<2>();
        let place = pairs.partition_point(|pair| pair[0] < instruction);
        pairs.get(place).filter(|pair| pair[0] == instruction).map(|pair| pair[1])
    }

    /// Writes the lifetimes, in the order of their instructions, to the end of `extra`.
    pub fn lifetimes_set(&mut self, lifetimes: &[Lifetime]) {
        if lifetimes.is_empty() {
            self.lifetimes_start = LIFETIMES_NONE;
            return;
        }
        self.lifetimes_start = u32::try_from(self.extra.len()).expect("a function has fewer than 2^32 words");
        self.extra.push(u32::try_from(lifetimes.len()).expect("a function has fewer than 2^32 lifetimes"));
        for lifetime in lifetimes {
            self.extra.extend([lifetime.instruction, lifetime.end]);
        }
    }
}

/// The lifetime of what an instruction with a stack slot holds: a pointer to it is used before instruction `end`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Lifetime {
    pub instruction: u32,
    pub end: u32,
}

/// One file's functions, the unit of one LLVM module: its name orders its objects for the link.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Module {
    pub name: String,
    pub symbols: Symbols,
    pub functions: Vec<IrFunction>,
    /// The root file's `main`, which the emitted C `main` calls, in the root file's module only.
    pub entry: Option<u32>,
}

const _: () = assert!(size_of::<Class>() == 1);
const _: () = assert!(size_of::<Type>() == 4);
const _: () = assert!(size_of::<Value>() == 4);
const _: () = assert!(size_of::<Layout>() == 24);
const _: () = assert!(size_of::<Block>() == 24);
const _: () = assert!(size_of::<Instruction>() == 16);
const _: () = assert!(size_of::<Symbol>() == 12);
// Six arrays of 24 bytes, three words, `path` and `c_symbol` of 8 each, and `takes_environment` and `pointer_bytes` of
// one each, padded to 8.
const _: () = assert!(size_of::<IrFunction>() == 176);
const _: () = assert!(size_of::<Lifetime>() == 8);
const _: () = assert!(size_of::<TrapSite>() == 16);
const _: () = assert!(size_of::<Edge<'_>>() == 24);

const _: () = assert!(size_of::<CallType>() == 32);

const _: () = assert!(size_of::<SiteItem>() == 32);
const _: () = assert!(size_of::<InstructionItem>() == 128);

impl Module {
    /// The bytes of the symbol function `index` defines, empty for an index out of range.
    pub fn function_name(&self, index: u32) -> &[u8] {
        let symbol = self.functions.get(index as usize).and_then(|function| self.symbols.get(function.symbol));
        symbol.map(|symbol| self.symbols.symbol_bytes(symbol)).unwrap_or_default()
    }

    /// The size of a pointer in the module, which all its functions share.
    pub fn pointer_bytes(&self) -> u32 {
        self.functions.first().map_or(POINTER_BYTES_USUAL, |function| function.pointer_bytes.into())
    }
}

/// A constant's record in `extra`, borrowed: its byte count, the words its bytes are packed in, four to a word, and
/// each relocation as its slot's byte offset and the symbol whose address fills it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Constant<'function> {
    pub byte_count: u32,
    pub words: &'function [u32],
    pub relocations: &'function [[u32; 2]],
}

impl Constant<'_> {
    /// Each word's bytes and how many of them the constant holds, four but in the last word.
    pub fn chunks(&self) -> impl Iterator<Item = ([u8; 4], usize)> + '_ {
        let byte_count = self.byte_count as usize;
        self.words
            .iter()
            .enumerate()
            .map(move |(index, word)| (word.to_le_bytes(), byte_count.saturating_sub(index * 4).min(4)))
    }

    pub fn bytes(&self) -> impl Iterator<Item = u8> + '_ {
        self.chunks().flat_map(|(bytes, used)| bytes.into_iter().take(used))
    }

    pub fn byte(&self, index: u32) -> Option<u8> {
        if index >= self.byte_count {
            return None;
        }
        self.words.get(index as usize / 4).map(|word| word.to_le_bytes()[index as usize % 4])
    }

    /// Each relocation's offset and symbol.
    pub fn relocation_pairs(&self) -> impl Iterator<Item = (u32, SymbolIndex)> + '_ {
        self.relocations.iter().map(|[offset, symbol]| (*offset, SymbolIndex(*symbol)))
    }
}

impl IrFunction {
    pub fn entry(&self) -> Option<&Block> {
        self.blocks.first()
    }

    /// The function's parameter types: its entry block's arguments.
    pub fn parameters(&self) -> &[u32] {
        self.entry()
            .and_then(|entry| {
                let start = entry.arguments_start as usize;
                self.extra.get(start..start + entry.argument_count as usize)
            })
            .unwrap_or_default()
    }

    pub fn instruction(&self, index: u32) -> Option<&Instruction> {
        self.instructions.get(index as usize)
    }

    pub fn layout(&self, layout_type: Type) -> Option<&Layout> {
        layout_type.as_layout().and_then(|index| self.layouts.get(index as usize))
    }

    pub fn field(&self, layout: &Layout, index: u32) -> Option<Field> {
        if index >= layout.field_count {
            return None;
        }
        let start = index.checked_mul(FIELD_WORDS).and_then(|offset| layout.fields_start.checked_add(offset))? as usize;
        let words = self.extra.get(start..start + FIELD_WORDS as usize)?;
        let offset = u64::from(words[0]) | (u64::from(words[1]) << 32);
        Some(Field { offset, field_type: Type(words[2]), align: words[3] })
    }

    /// Whether `place` is a field of three lanes with another field where a fourth would lie, which only a
    /// `@gpu.layout` packs, R-092.
    pub fn shares_tail(&self, place: Value) -> bool {
        let field_of = |place: Value| {
            let instruction = self.instruction(place.as_instruction()?)?;
            let layout = self.layout(instruction.type_word).filter(|_| instruction.opcode == Opcode::Field)?;
            Some((layout, self.field(layout, instruction.operands[1])?))
        };
        let Some((layout, field)) = field_of(place) else { return false };
        let Some((class, 3)) = field.field_type.as_lanes() else { return false };
        let lane = u64::from(class.bytes());
        let tail = field.offset + 3 * lane..field.offset + 4 * lane;
        (0..layout.field_count).filter_map(|index| self.field(layout, index)).any(|other| tail.contains(&other.offset))
    }

    /// The type of a value, `None` for an instruction that gives none or an operand out of range.
    pub fn value_type(&self, value: Value) -> Option<Type> {
        if let Some(extra_index) = value.as_argument() {
            return self.extra.get(extra_index as usize).map(|word| Type(*word));
        }
        let instruction = self.instruction(value.as_instruction()?)?;
        let produced = match instruction.opcode {
            opcode if opcode.is_valueless() => return None,
            Opcode::Local | Opcode::Field | Opcode::Element => Type::class(Class::Pointer),
            _ => instruction.type_word,
        };
        (!produced.is_void()).then_some(produced)
    }

    /// A list in `extra` written as its count then its words.
    pub fn list(&self, extra_index: u32) -> Option<&[u32]> {
        let count = *self.extra.get(extra_index as usize)? as usize;
        let start = extra_index as usize + 1;
        self.extra.get(start..start + count)
    }

    fn words(&self, extra_index: u32, count: usize) -> Option<&[u32]> {
        let start = extra_index as usize;
        self.extra.get(start..start.checked_add(count)?)
    }

    /// The fixed words an instruction holds in `extra` beside its operands: an atomic's values, operation and
    /// orderings, or the two last operands of a `float_multiply_add`; none for any other row.
    pub fn record(&self, instruction: &Instruction) -> Option<&[u32]> {
        let count = match instruction.opcode {
            Opcode::AtomicStore | Opcode::FloatMultiplyAdd => 2,
            Opcode::AtomicRmw => 3,
            Opcode::CompareExchange | Opcode::CompareExchangeWeak => 4,
            _ => return Some(&[]),
        };
        self.words(instruction.operands[1], count)
    }

    /// The lowest and highest value of each range a `validated` load takes, none for a plain one; `None` for a record
    /// outside `extra`.
    pub fn valid_ranges(&self, instruction: &Instruction) -> Option<Vec<(u128, u128)>> {
        let record = instruction.operands[1];
        if instruction.opcode != Opcode::Load || record == Value::NONE.0 {
            return Some(Vec::new());
        }
        let count = *self.extra.get(record as usize)? as usize;
        let words = self.words(record.checked_add(1)?, count.checked_mul(RANGE_WORDS)?)?;
        let ranges = words.as_chunks::<RANGE_WORDS>().0;
        Some(ranges.iter().map(|range| (value_of_words(&range[..4]), value_of_words(&range[4..]))).collect())
    }

    fn edge(&self, block: u32, list: u32) -> Option<Edge<'_>> {
        self.list(list).map(|arguments| Edge { block, arguments })
    }

    /// The edges of a terminator in its record's order, a `branch`'s taken-when-true edge first and a `switch`'s
    /// default first; none for a `return`, a `trap` or an instruction that ends no block. `None` when a record lies
    /// outside `extra`.
    pub fn edges(&self, instruction: &Instruction) -> Option<Vec<Edge<'_>>> {
        let mut edges = Vec::new();
        self.edges_walk(instruction, |edge| edges.push(edge))?;
        Some(edges)
    }

    /// Gives `visit` each edge `edges` holds; `None` at the first record that lies outside `extra`.
    fn edges_walk<'function>(
        &'function self,
        instruction: &Instruction,
        mut visit: impl FnMut(Edge<'function>),
    ) -> Option<()> {
        let [first, second] = instruction.operands;
        match instruction.opcode {
            Opcode::Jump => visit(self.edge(first, second)?),
            Opcode::Branch => {
                for record in self.words(second, 4)?.as_chunks::<2>().0 {
                    visit(self.edge(record[0], record[1])?);
                }
            }
            Opcode::Switch => {
                let head = self.words(second, 3)?;
                visit(self.edge(head[1], head[2])?);
                for case in self.switch_cases(second)? {
                    visit(self.edge(case[4], case[5])?);
                }
            }
            _ => {}
        }
        Some(())
    }

    /// How many edges `edges` holds; `None` when a record lies outside `extra`.
    fn edge_count(&self, instruction: &Instruction) -> Option<u32> {
        let mut count = 0;
        self.edges_walk(instruction, |_| count += 1)?;
        Some(count)
    }

    /// The edge at `index` of those `edges` holds.
    fn edge_at(&self, instruction: &Instruction, index: u32) -> Option<Edge<'_>> {
        let [first, second] = instruction.operands;
        let [block, list] = match (instruction.opcode, index) {
            (Opcode::Jump, 0) => [first, second],
            (Opcode::Branch, _) => *self.words(second, 4)?.as_chunks::<2>().0.get(index as usize)?,
            (Opcode::Switch, 0) => *self.words(second, 3)?.last_chunk()?,
            (Opcode::Switch, _) => *self.switch_cases(second)?.get(index as usize - 1)?.last_chunk()?,
            _ => return None,
        };
        self.edge(block, list)
    }

    fn switch_cases(&self, record: u32) -> Option<&[[u32; CASE_WORDS]]> {
        let count = *self.extra.get(record as usize)? as usize;
        let words = self.words(record.checked_add(3)?, count.checked_mul(CASE_WORDS)?)?;
        Some(words.as_chunks::<CASE_WORDS>().0)
    }

    /// The value of each case of a `switch`, in the order of its edges after the default's.
    pub fn switch_values(&self, instruction: &Instruction) -> Option<Vec<u128>> {
        let cases = self.switch_cases(instruction.operands[1])?;
        Some(cases.iter().map(|case| value_of_words(&case[..4])).collect())
    }

    /// The kind and the message's symbol of a `check` or `trap`, `None` for a record that names no kind.
    pub fn trap(&self, instruction: &Instruction) -> Option<(TrapKind, Option<SymbolIndex>)> {
        let record = self.words(instruction.operands[1], 2)?;
        let message = (record[1] != Value::NONE.0).then_some(SymbolIndex(record[1]));
        TrapKind::from_word(record[0]).map(|kind| (kind, message))
    }

    /// The site of the instruction at `index`.
    pub fn site(&self, index: u32) -> Option<&TrapSite> {
        self.sites.binary_search_by_key(&index, |site| site.instruction).ok().map(|position| &self.sites[position])
    }

    /// Gives every site its line and byte column, from 1, which `place` reads from its offset, in the file whose path
    /// is the text symbol `path`.
    pub fn sites_place(&mut self, path: SymbolIndex, place: impl Fn(u32) -> (u32, u32)) {
        self.path = Some(path);
        for site in &mut self.sites {
            (site.line, site.column) = place(site.offset);
        }
    }

    /// The block whose arguments hold the `extra` index `argument`; the verifier holds each block's arguments after
    /// the earlier block's.
    pub fn argument_block(&self, argument: u32) -> Option<u32> {
        let after = self.blocks.partition_point(|block| block.arguments_start <= argument);
        let index = after.checked_sub(1)?;
        let block = &self.blocks[index];
        (argument - block.arguments_start < block.argument_count).then_some(index as u32)
    }

    /// The constant record at `extra_index`.
    pub fn constant(&self, extra_index: u32) -> Option<Constant<'_>> {
        let start = extra_index as usize;
        let byte_count = *self.extra.get(start)?;
        let relocation_count = *self.extra.get(start + 1)? as usize;
        let words_start = start + 2;
        let words_end = words_start + (byte_count as usize).div_ceil(4);
        let words = self.extra.get(words_start..words_end)?;
        let relocations = self.extra.get(words_end..words_end + relocation_count * 2)?.as_chunks::<2>().0;
        Some(Constant { byte_count, words, relocations })
    }

    /// The width in bits of a value of a class in this function.
    pub fn class_bits(&self, class: Class) -> u32 {
        class.bits_in(self.pointer_bytes.into())
    }

    /// The bytes in memory of a value of a class in this function, which are also its alignment.
    pub fn class_bytes(&self, class: Class) -> u32 {
        class.bytes_in(self.pointer_bytes.into())
    }

    /// A type's size and alignment in bytes, a vector's both the size of its lanes, three counted as four, R-045.
    pub fn size_align(&self, value_type: Type) -> Option<(u64, u32)> {
        if let Some(layout) = self.layout(value_type) {
            return Some((layout.size, layout.align));
        }
        let (lane, lanes) = value_type.as_lanes()?;
        let bytes = self.class_bytes(lane) * lanes.next_power_of_two();
        (lane != Class::Void).then_some((u64::from(bytes), bytes))
    }

    /// The parts of a `call_c` or a `call_c_variadic`, `None` for a record outside `extra`.
    pub fn c_call(&self, instruction: &Instruction) -> Option<CCall<'_>> {
        let [callee, record] = instruction.operands;
        match instruction.opcode {
            Opcode::CallC => Some(CCall { callee, fixed: None, arguments: self.list(record)? }),
            Opcode::CallCVariadic => {
                let fixed = *self.words(record, 1)?.first()?;
                Some(CCall { callee, fixed: Some(fixed), arguments: self.list(record.checked_add(1)?)? })
            }
            _ => None,
        }
    }

    /// The size and alignment of the slot a C argument or result may take: an aggregate's, a vector's and a
    /// 128-bit integer's, none for another scalar, which crosses as itself on every target.
    pub fn c_slot(&self, c_type: Type) -> Option<CSlot> {
        if c_type.as_class().is_some_and(|class| class.bits() <= 64) {
            return None;
        }
        let (size, align) = self.size_align(c_type)?;
        let size = size.checked_next_multiple_of(C_SLOT_ALIGN.into()).unwrap_or(u64::MAX);
        Some(CSlot { size, align: align.max(C_SLOT_ALIGN) })
    }

    /// The slots of a C call's arguments and result, the most any target takes.
    fn c_call_slots(&self, call: CCall<'_>, result: Type) -> impl Iterator<Item = CSlot> {
        let arguments = call.arguments.iter().filter_map(|argument| self.value_type(Value(*argument)));
        arguments.chain([result]).filter_map(|c_type| self.c_slot(c_type))
    }

    /// The values a `call`, a `call_value` or a `tail_call` passes, the environment of a `call_value` first; none for
    /// any other row.
    pub fn passed_arguments(&self, instruction: &Instruction) -> &[u32] {
        if !matches!(instruction.opcode, Opcode::Call | Opcode::CallValue | Opcode::TailCall) {
            return &[];
        }
        self.list(instruction.operands[1]).unwrap_or_default()
    }

    /// The bytes of the stack slots codegen gives the function: each `local`, the aggregate a `load`, a call or a
    /// flagged row gives, a call's vector and the copy of each aggregate a call copies to pass it, each in a slot of its
    /// own; `u64::MAX` for more than a `u64` counts. A `tail_call` may take fewer. The wrapper C calls the function
    /// through has a frame of its own, which is not counted here. Where those pass `FRAME_BYTES_MAX` the values never
    /// needed at once share a slot, `frame.rs`, and the bytes are those of the shared slots.
    pub fn frame_bytes(&self) -> u64 {
        let passed_without_copy = self.aggregates_passed_without_copy();
        let separate = self.frame_bytes_separate(&passed_without_copy);
        if separate <= FRAME_BYTES_MAX { separate } else { FrameScratch::shared_bytes(self, &passed_without_copy) }
    }

    /// The bytes of the stack slots, each value in a slot of its own; `passed_without_copy` is
    /// `aggregates_passed_without_copy`.
    fn frame_bytes_separate(&self, passed_without_copy: &[u32]) -> u64 {
        let is_copied = |argument: Value| {
            argument.as_instruction().is_none_or(|index| passed_without_copy.binary_search(&index).is_err())
        };
        let mut end = 0u64;
        let mut slot_add = |size: u64, align: u32| {
            let start = end.checked_next_multiple_of(u64::from(align));
            end = start.and_then(|start| start.checked_add(size)).unwrap_or(u64::MAX);
        };
        for instruction in self.instructions.iter().filter(|instruction| instruction.opcode.has_slot()) {
            if let Some(call) = self.c_call(instruction) {
                for slot in self.c_call_slots(call, instruction.type_word) {
                    slot_add(slot.size, slot.align);
                }
                continue;
            }
            let Instruction { opcode, type_word, operands: [_, list] } = *instruction;
            let is_call = matches!(opcode, Opcode::Call | Opcode::CallValue | Opcode::TailCall);
            // A `tail_call`'s result is written where its caller's is.
            let is_result = opcode != Opcode::TailCall
                && (type_word.as_layout().is_some() || (is_call && type_word.as_vector().is_some()));
            let mut slot = |slot_type: Type| {
                if let Some((size, align)) = self.size_align(slot_type) {
                    slot_add(size, align);
                }
            };
            if opcode == Opcode::Local || is_result {
                slot(type_word);
            }
            let arguments = self.list(list).filter(|_| is_call).unwrap_or_default();
            for argument in arguments.iter().filter(|argument| is_copied(Value(**argument))) {
                if let Some(passed) = self.value_type(Value(*argument)).filter(|passed| passed.as_layout().is_some()) {
                    slot(passed);
                }
            }
        }
        end
    }
}

/// The alignment of the slot a value crosses to or from C in, and what its size is rounded to: a register read whole
/// may reach past the value's last bytes, and none is wider.
pub const C_SLOT_ALIGN: u32 = 16;

/// The size and alignment of a slot a value crosses to or from C in.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CSlot {
    pub size: u64,
    pub align: u32,
}

/// The operands of a C call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CCall<'function> {
    pub callee: u32,
    /// Of a variadic function's call, how many arguments its own parameters take.
    pub fixed: Option<u32>,
    pub arguments: &'function [u32],
}

/// The value four words of `extra` hold, low first.
fn value_of_words(words: &[u32]) -> u128 {
    words.iter().rev().fold(0, |bits, word| bits << 32 | u128::from(*word))
}

fn words_of_value(value: u128) -> [u32; 4] {
    std::array::from_fn(|word| (value >> (32 * word)) as u32)
}

// ---------------------------------------------------------------------------------------------------------- builder

/// A block named before it begins, for an edge that goes forward: `label_begin` begins its block, and `finish` writes
/// the block's index wherever the label stands.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Label(u32);

impl Label {
    /// Set in an edge's block word that names a label; a function has fewer blocks.
    const TAG: u32 = 1 << 31;

    /// The block word an edge to this label's block takes.
    pub fn block(self) -> u32 {
        self.0 | Self::TAG
    }
}

/// Builds one function block by block, each instruction appended to the block begun last. `scratch` holds the
/// instructions with a stack slot whose lifetime has not ended, those of an outer scope first, and the lifetimes ended.
pub struct FunctionBuilder {
    function: IrFunction,
    /// Each label's block, `u32::MAX` until it begins.
    labels: Vec<u32>,
    /// The site the instructions appended next have, `SITE_NONE` for none.
    site: u32,
    /// The cleanup scope the blocks begun next lie in.
    cleanup_scope: u32,
    scratch: LifetimeScratch,
}

/// A cleanup scope of the function being built, begun by a `defer`.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CleanupScope(u32);

impl FunctionBuilder {
    /// A function whose entry block takes `parameters`.
    pub fn new(symbol: SymbolIndex, parameters: &[Type], result: Type) -> Self {
        let mut builder = Self {
            function: IrFunction {
                symbol,
                result,
                blocks: Vec::new(),
                instructions: Vec::new(),
                extra: Vec::new(),
                layouts: Vec::new(),
                cleanup_scopes: Vec::new(),
                sites: Vec::new(),
                path: None,
                c_symbol: None,
                takes_environment: false,
                pointer_bytes: pointer_bytes_held(POINTER_BYTES_USUAL),
                lifetimes_start: LIFETIMES_NONE,
            },
            labels: Vec::new(),
            site: SITE_NONE,
            cleanup_scope: CLEANUP_NONE,
            scratch: LifetimeScratch::take(),
        };
        builder.block_begin(parameters);
        builder
    }

    /// Makes room for about `instructions` more, so that they are not moved as they come.
    pub fn reserve(&mut self, instructions: usize) {
        self.function.instructions.reserve(instructions);
        self.function.extra.reserve(2 * instructions);
        self.scratch.live.reserve(instructions);
        self.scratch.ended.reserve(instructions);
    }

    /// Makes the function a closure's code, its first parameter the environment's address.
    pub fn environment_take(&mut self) {
        self.function.takes_environment = true;
    }

    /// Says the size of the target's pointers, before the first constant that holds one.
    pub fn pointer_bytes_set(&mut self, pointer_bytes: u32) {
        self.function.pointer_bytes = pointer_bytes_held(pointer_bytes);
    }

    /// Begins a block taking `arguments`; the instructions appended after it are its own.
    pub fn block_begin(&mut self, arguments: &[Type]) -> u32 {
        let arguments_start = self.function.extra.len() as u32;
        self.function.extra.extend(arguments.iter().map(|argument| argument.0));
        self.function.blocks.push(Block {
            arguments_start,
            argument_count: arguments.len() as u32,
            instructions_start: self.function.instructions.len() as u32,
            instruction_count: 0,
            cleanup_scope: self.cleanup_scope,
            cleanup_of: CLEANUP_NONE,
        });
        self.function.blocks.len() as u32 - 1
    }

    /// The index of the block being written, where a region starts, `codegen_spirv::Region`.
    pub fn block_index(&self) -> u32 {
        self.function.blocks.len() as u32 - 1
    }

    /// A label for a block begun later.
    pub fn label(&mut self) -> Label {
        self.labels.push(u32::MAX);
        Label(self.labels.len() as u32 - 1)
    }

    /// Begins the label's block, once, taking `arguments`.
    pub fn label_begin(&mut self, label: Label, arguments: &[Type]) -> u32 {
        let block = self.block_begin(arguments);
        match self.labels.get_mut(label.0 as usize) {
            Some(slot) if *slot == u32::MAX => *slot = block,
            _ => panic!("a label begins one block of its own builder"),
        }
        block
    }

    /// Begins a cleanup scope at a `defer`, inside the one live now: the blocks begun next lie in it, the first
    /// entered by a `jump` from the block the `defer` stands in.
    pub fn cleanup_scope_begin(&mut self) -> CleanupScope {
        self.function.cleanup_scopes.push(self.cleanup_scope);
        self.cleanup_scope = self.function.cleanup_scopes.len() as u32 - 1;
        CleanupScope(self.cleanup_scope)
    }

    /// Makes `scope` the one the blocks begun next lie in, `None` for none: where the lowering turns to a block of
    /// another scope.
    pub fn cleanup_scope_set(&mut self, scope: Option<CleanupScope>) {
        self.cleanup_scope = scope.map_or(CLEANUP_NONE, |scope| scope.0);
    }

    /// Begins the label's block as one expansion of the deferred code of `scope`, entered by cleanup edges alone; it
    /// and the blocks begun next lie in the scope around `scope`.
    pub fn cleanup_begin(&mut self, scope: CleanupScope, label: Label, arguments: &[Type]) -> u32 {
        self.cleanup_scope = self.function.cleanup_scopes[scope.0 as usize];
        let block = self.label_begin(label, arguments);
        self.function.blocks[block as usize].cleanup_of = scope.0;
        block
    }

    /// The instructions appended so far.
    pub fn instruction_count(&self) -> u32 {
        u32::try_from(self.function.instructions.len()).expect("a function has fewer than 2^32 instructions")
    }

    /// Whether the block begun last has its terminator, so nothing more is appended to it.
    pub fn is_terminated(&self) -> bool {
        let ends = |block: &Block| block.instruction_count > 0;
        self.function.blocks.last().is_some_and(ends)
            && self.function.instructions.last().is_some_and(|instruction| instruction.opcode.is_terminator())
    }

    /// The offset of the token at which the instructions appended next trap, `SITE_NONE` for none; the site before it.
    pub fn site_set(&mut self, offset: u32) -> u32 {
        std::mem::replace(&mut self.site, offset)
    }

    /// The argument at `index` of the block begun last.
    pub fn argument(&self, index: u32) -> Value {
        let start = self.function.blocks.last().map_or(0, |block| block.arguments_start);
        Value::argument(start + index)
    }

    /// The function's parameter at `index`, its entry block's argument.
    pub fn parameter(&self, index: u32) -> Value {
        let start = self.function.blocks.first().map_or(0, |block| block.arguments_start);
        Value::argument(start + index)
    }

    /// Adds an aggregate layout of `fields`, each its offset and type, aligned as its type is.
    pub fn layout_add(&mut self, size: u64, align: u32, fields: &[(u64, Type)]) -> Type {
        let layout = Layout { size, align, fields_start: 0, field_count: 0, is_union: false };
        let fields =
            fields.iter().map(|(offset, field_type)| Field { offset: *offset, field_type: *field_type, align: 0 });
        self.layout_push(layout, fields)
    }

    /// Adds a layout with what only a C declaration says: whether it is a union and each field's own alignment.
    pub fn layout_add_c(&mut self, size: u64, align: u32, is_union: bool, fields: &[Field]) -> Type {
        let layout = Layout { size, align, fields_start: 0, field_count: 0, is_union };
        self.layout_push(layout, fields.iter().copied())
    }

    /// Adds `layout`, its fields those given, which get their place here.
    fn layout_push(&mut self, layout: Layout, fields: impl ExactSizeIterator<Item = Field>) -> Type {
        let fields_start = self.function.extra.len() as u32;
        let field_count = fields.len() as u32;
        for Field { offset, field_type, align } in fields {
            self.function.extra.extend([offset as u32, (offset >> 32) as u32, field_type.0, align]);
        }
        self.function.layouts.push(Layout { fields_start, field_count, ..layout });
        Type::layout(self.function.layouts.len() as u32 - 1)
    }

    /// Makes the function one C calls by `symbol`, a C function's, R-058: code generation defines it by C's convention
    /// around this one.
    pub fn c_symbol_set(&mut self, symbol: SymbolIndex) {
        self.function.c_symbol = Some(symbol);
    }

    /// The `b1` a `b8` was widened from, where the function says so: a branch on a compare needs no second one.
    pub fn widened_from(&self, value: Value) -> Option<Value> {
        let widening = self.function.instruction(value.as_instruction()?)?;
        let narrow = Value(widening.operands[0]);
        let is_truth = self.function.value_type(narrow) == Some(Type::class(Class::B1));
        let is_widened = widening.opcode == Opcode::Convert && is_truth;
        is_widened.then_some(narrow)
    }

    /// Appends an instruction to the block begun last; its value is its index.
    pub fn instruction_push(&mut self, opcode: Opcode, type_word: Type, operands: [u32; 2]) -> Value {
        let index = self.function.instructions.len() as u32;
        let instruction = Instruction { opcode, type_word, operands };
        self.function.instructions.push(instruction);
        if self.site != SITE_NONE && instruction.has_site() {
            self.function.sites.push(TrapSite { instruction: index, offset: self.site, line: 0, column: 0 });
        }
        if let Some(block) = self.function.blocks.last_mut() {
            block.instruction_count += 1;
        }
        if opcode == Opcode::Local || (opcode.has_slot() && type_word.as_layout().is_some()) {
            self.scratch.live.push(index);
        }
        Value(index)
    }

    /// How many slots are live, where a scope begins whose end `lifetimes_end` gives.
    pub fn slots_live_count(&self) -> usize {
        self.scratch.live.len()
    }

    /// Makes `value`, where it lies in a slot, live as long as the scope being lowered: a name of that scope is given
    /// it.
    pub fn lifetime_extend(&mut self, value: Value) {
        if let Some(index) = value.as_instruction()
            && self.function.instruction(index).is_some_and(|given| given.opcode.has_slot())
        {
            self.scratch.live.push(index);
        }
    }

    /// Ends the lifetime of the live slots in `scope`, which `slots_live_count` counted.
    pub fn lifetimes_end(&mut self, scope: std::ops::Range<usize>) {
        let end = self.instruction_count();
        let ended = self.scratch.live.drain(scope).map(|instruction| Lifetime { instruction, end });
        self.scratch.ended.extend(ended);
    }

    /// Writes each slot one lifetime, to the last end it was given, into `extra`, and gives the scratch back to the
    /// thread for the next function.
    fn lifetimes_finish(&mut self) {
        let ended = &mut self.scratch.ended;
        ended.sort_unstable_by_key(|lifetime| (lifetime.instruction, std::cmp::Reverse(lifetime.end)));
        ended.dedup_by_key(|lifetime| lifetime.instruction);
        self.function.lifetimes_set(ended);
        std::mem::take(&mut self.scratch).give_back();
    }

    /// Writes a list into `extra`, its count first, and returns its index.
    pub fn list_push(&mut self, words: impl IntoIterator<Item = u32>) -> u32 {
        let start = self.function.extra.len();
        self.function.extra.push(0);
        self.function.extra.extend(words);
        let count = (self.function.extra.len() - start - 1) as u32;
        self.function.extra[start] = count;
        start as u32
    }

    /// A `const` of `type_word` holding `bytes`, each relocation's slot filled with its symbol's address.
    pub fn constant(&mut self, type_word: Type, bytes: &[u8], relocations: &[(u32, SymbolIndex)]) -> Value {
        let start = self.function.extra.len() as u32;
        self.function.extra.push(bytes.len() as u32);
        self.function.extra.push(relocations.len() as u32);
        let (words, rest) = bytes.as_chunks::<4>();
        self.function.extra.extend(words.iter().map(|word| u32::from_le_bytes(*word)));
        if !rest.is_empty() {
            let mut word = [0; 4];
            word[..rest.len()].copy_from_slice(rest);
            self.function.extra.push(u32::from_le_bytes(word));
        }
        for (offset, symbol) in relocations {
            self.function.extra.extend([*offset, symbol.0]);
        }
        self.instruction_push(Opcode::Const, type_word, [start, Value::NONE.0])
    }

    /// `constant` of `byte_count` zero bytes and no relocation.
    pub fn constant_zero(&mut self, type_word: Type, byte_count: u32) -> Value {
        let start = self.function.extra.len();
        self.function.extra.extend([byte_count, 0]);
        self.function.extra.resize(start + 2 + byte_count.div_ceil(4) as usize, 0);
        self.instruction_push(Opcode::Const, type_word, [word_index(start), Value::NONE.0])
    }

    /// A `const` of a scalar class, from the low bytes of `value`.
    pub fn integer(&mut self, class: Class, value: u128) -> Value {
        let bytes = value.to_le_bytes();
        let byte_count = self.function.class_bytes(class) as usize;
        self.constant(Type::class(class), &bytes[..byte_count], &[])
    }

    /// A `ptr` constant holding the address of `symbol`.
    pub fn address(&mut self, symbol: SymbolIndex) -> Value {
        let zeros = [0; POINTER_BYTES_MAX as usize];
        let byte_count = usize::from(self.function.pointer_bytes);
        self.constant(Type::class(Class::Pointer), &zeros[..byte_count], &[(0, symbol)])
    }

    /// A `const` vector of `lane`, from the low bytes of each of `values`; a third lane of three is followed by the
    /// zero one memory holds, R-045.
    pub fn vector(&mut self, lane: Class, values: &[u128]) -> Value {
        let width = lane.bytes() as usize;
        let mut bytes: Vec<u8> = values.iter().flat_map(|value| value.to_le_bytes().into_iter().take(width)).collect();
        bytes.resize(values.len().next_power_of_two() * width, 0);
        self.constant(Type::vector(lane, values.len() as u32), &bytes, &[])
    }

    fn record_push<const COUNT: usize>(&mut self, words: [u32; COUNT]) -> u32 {
        self.function.extra.extend(words);
        (self.function.extra.len() - COUNT) as u32
    }

    /// `left * right + addend`, rounded once.
    pub fn float_multiply_add(&mut self, value_type: Type, left: Value, right: Value, addend: Value) -> Value {
        let record = self.record_push([right.0, addend.0]);
        self.instruction_push(Opcode::FloatMultiplyAdd, value_type, [left.0, record])
    }

    /// A two-operand row: arithmetic, bitwise, `_overflow`, compare or shift.
    pub fn binary(&mut self, opcode: Opcode, type_word: Type, left: Value, right: Value) -> Value {
        self.instruction_push(opcode, type_word, [left.0, right.0])
    }

    /// A one-operand row: `bit_not`, `float_negate`, a conversion, `bitcast`, a reduction or `load`.
    pub fn unary(&mut self, opcode: Opcode, type_word: Type, operand: Value) -> Value {
        self.instruction_push(opcode, type_word, [operand.0, Value::NONE.0])
    }

    pub fn compare(&mut self, opcode: Opcode, left: Value, right: Value) -> Value {
        let compared = self.function.value_type(left).unwrap_or(Type::VOID).with_lane(Class::B1);
        self.binary(opcode, compared, left, right)
    }

    pub fn field(&mut self, layout: Type, place: Value, index: u32) -> Value {
        self.instruction_push(Opcode::Field, layout, [place.0, index])
    }

    /// The place `index`, a `u64`, whole elements of `element` on from `place`.
    pub fn element(&mut self, element: Type, place: Value, index: Value) -> Value {
        self.instruction_push(Opcode::Element, element, [place.0, index.0])
    }

    /// A stack slot holding a value of `slot_type`.
    pub fn local(&mut self, slot_type: Type) -> Value {
        self.instruction_push(Opcode::Local, slot_type, [Value::NONE.0; 2])
    }

    /// The pointer to the calling thread's context, which every nya function gets, R-315.
    pub fn context(&mut self) -> Value {
        self.instruction_push(Opcode::Context, Type::class(Class::Pointer), [Value::NONE.0; 2])
    }

    /// The value of `value_type`, a class or a layout, that a place holds now.
    pub fn load(&mut self, value_type: Type, place: Value) -> Value {
        self.unary(Opcode::Load, value_type, place)
    }

    /// A `validated` load of a value crossing in from outside nya, R-329, which traps `tag` unless its bits lie in one
    /// of `ranges`, each a lowest and a highest value, in order.
    pub fn load_validated(&mut self, value_type: Type, place: Value, ranges: &[(u128, u128)]) -> Value {
        let record = self.function.extra.len() as u32;
        self.function.extra.push(ranges.len() as u32);
        for (low, high) in ranges {
            self.function.extra.extend(words_of_value(*low).into_iter().chain(words_of_value(*high)));
        }
        self.instruction_push(Opcode::Load, value_type, [place.0, record])
    }

    pub fn atomic_load(&mut self, class: Class, place: Value, ordering: MemoryOrdering) -> Value {
        self.instruction_push(Opcode::AtomicLoad, Type::class(class), [place.0, ordering as u32])
    }

    pub fn atomic_store(&mut self, class: Class, place: Value, value: Value, ordering: MemoryOrdering) {
        let record = self.record_push([value.0, ordering as u32]);
        self.instruction_push(Opcode::AtomicStore, Type::class(class), [place.0, record]);
    }

    /// Replaces the value at `place` by `operation` over it and `value`, and gives the one it held.
    pub fn atomic_rmw(
        &mut self,
        operation: AtomicOperation,
        class: Class,
        place: Value,
        value: Value,
        ordering: MemoryOrdering,
    ) -> Value {
        let record = self.record_push([operation as u32, value.0, ordering as u32]);
        self.instruction_push(Opcode::AtomicRmw, Type::class(class), [place.0, record])
    }

    /// `compare_exchange` or `compare_exchange_weak`, `opcode`, whose value is the `tuple` of the value `place` held
    /// and whether `desired` replaced it; `orderings` are success's and failure's.
    pub fn compare_exchange(
        &mut self,
        opcode: Opcode,
        tuple: Type,
        place: Value,
        [expected, desired]: [Value; 2],
        [success, failure]: [MemoryOrdering; 2],
    ) -> Value {
        let record = self.record_push([expected.0, desired.0, success as u32, failure as u32]);
        self.instruction_push(opcode, tuple, [place.0, record])
    }

    pub fn fence(&mut self, ordering: MemoryOrdering) {
        self.instruction_push(Opcode::Fence, Type::VOID, [ordering as u32, Value::NONE.0]);
    }

    /// The schedule point of the source site numbered `site`, R-350.
    pub fn yield_point(&mut self, site: u32) {
        self.instruction_push(Opcode::Yield, Type::VOID, [site, Value::NONE.0]);
    }

    /// A block of inline assembly, R-241.
    pub fn asm(&mut self) -> Value {
        Opcode::Asm.not_supported()
    }

    pub fn store(&mut self, value_type: Type, place: Value, value: Value) {
        self.instruction_push(Opcode::Store, value_type, [place.0, value.0]);
    }

    /// Copies the bytes of an aggregate of `layout` from the place `from` to the place `to`.
    pub fn copy(&mut self, layout: Type, to: Value, from: Value) {
        self.instruction_push(Opcode::Copy, layout, [to.0, from.0]);
    }

    fn trap_record(&mut self, kind: TrapKind, message: Option<SymbolIndex>) -> u32 {
        self.function.extra.extend([kind as u32, message.map_or(Value::NONE.0, |message| message.0)]);
        self.function.extra.len() as u32 - 2
    }

    /// Traps with `kind` when `condition`, a `b1`, is false.
    pub fn check(&mut self, condition: Value, kind: TrapKind, message: Option<SymbolIndex>) {
        let record = self.trap_record(kind, message);
        self.instruction_push(Opcode::Check, Type::VOID, [condition.0, record]);
    }

    /// Traps with `kind`, the terminator of the block begun last.
    pub fn trap(&mut self, kind: TrapKind, message: Option<SymbolIndex>) {
        let record = self.trap_record(kind, message);
        self.instruction_push(Opcode::Trap, Type::VOID, [Value::NONE.0, record]);
    }

    /// A call through a function value, its `code` and its `environment`, by nya's convention.
    pub fn call_value(&mut self, code: Value, environment: Value, result: Type, arguments: &[Value]) -> Value {
        let list = self.list_push([environment].iter().chain(arguments).map(|argument| argument.0));
        self.instruction_push(Opcode::CallValue, result, [code.0, list])
    }

    pub fn call(&mut self, callee: SymbolIndex, result: Type, arguments: &[Value]) -> Value {
        let list = self.list_push(arguments.iter().map(|argument| argument.0));
        self.instruction_push(Opcode::Call, result, [callee.0, list])
    }

    pub fn call_c(&mut self, callee: Value, result: Type, arguments: &[Value]) -> Value {
        let list = self.list_push(arguments.iter().map(|argument| argument.0));
        self.instruction_push(Opcode::CallC, result, [callee.0, list])
    }

    /// A call of a variadic C function whose own parameters take the first `fixed` arguments, the others promoted as C
    /// promotes, R-303.
    pub fn call_c_variadic(&mut self, callee: Value, result: Type, fixed: u32, arguments: &[Value]) -> Value {
        let record = self.function.extra.len() as u32;
        self.function.extra.push(fixed);
        self.list_push(arguments.iter().map(|argument| argument.0));
        self.instruction_push(Opcode::CallCVariadic, result, [callee.0, record])
    }

    pub fn return_value(&mut self, value: Option<Value>) {
        self.instruction_push(Opcode::Return, Type::VOID, [value.unwrap_or(Value::NONE).0, Value::NONE.0]);
    }

    fn edge_list(&mut self, arguments: &[Value]) -> u32 {
        self.list_push(arguments.iter().map(|argument| argument.0))
    }

    /// A `jump` to the block `target`, its index or a `Label::block`, passing `arguments`, the terminator of the block
    /// begun last, R-347.
    pub fn jump(&mut self, target: u32, arguments: &[Value]) {
        let list = self.edge_list(arguments);
        self.instruction_push(Opcode::Jump, Type::VOID, [target, list]);
    }

    /// A `branch` on the `b1` `condition`, to `then`'s block with its arguments when true and to `otherwise`'s when
    /// false, the terminator of the block begun last, R-347.
    pub fn branch(&mut self, condition: Value, then: (u32, &[Value]), otherwise: (u32, &[Value])) {
        let lists = [self.edge_list(then.1), self.edge_list(otherwise.1)];
        let record = self.function.extra.len() as u32;
        self.function.extra.extend([then.0, lists[0], otherwise.0, lists[1]]);
        self.instruction_push(Opcode::Branch, Type::VOID, [condition.0, record]);
    }

    /// A `switch` on `scrutinee`, an integer or `b8`: to the block of the case holding its value's bits, else to
    /// `default`'s, the terminator of the block begun last.
    pub fn switch(&mut self, scrutinee: Value, default: (u32, &[Value]), cases: &[(u128, u32, &[Value])]) {
        self.switch_over(scrutinee, default, cases.iter().copied());
    }

    /// `switch` whose blocks take no arguments, each case its value and its block.
    pub fn switch_without_arguments(&mut self, scrutinee: Value, default: u32, cases: &[(u128, u32)]) {
        self.switch_over(scrutinee, (default, &[]), cases.iter().map(|&(value, block)| (value, block, &[][..])));
    }

    fn switch_over<'arguments, Cases>(&mut self, scrutinee: Value, default: (u32, &[Value]), cases: Cases)
    where
        Cases: ExactSizeIterator<Item = (u128, u32, &'arguments [Value])> + Clone,
    {
        let default_list = self.edge_list(default.1);
        // The cases' lists stand one behind the other, so each starts where the one before ends.
        let mut list = word_index(self.function.extra.len());
        for (_, _, arguments) in cases.clone() {
            self.edge_list(arguments);
        }
        let record = self.function.extra.len() as u32;
        self.function.extra.extend([cases.len() as u32, default.0, default_list]);
        for (value, block, arguments) in cases {
            self.function.extra.extend(words_of_value(value));
            self.function.extra.extend([block, list]);
            list += 1 + word_index(arguments.len());
        }
        self.instruction_push(Opcode::Switch, Type::VOID, [scrutinee.0, record]);
    }

    /// A `tail_call` of `callee` with `arguments`, whose frame replaces the caller's and whose result the caller
    /// returns: the terminator of the block begun last, LLVM `musttail` then `ret`, R-390.
    pub fn tail_call(&mut self, callee: SymbolIndex, arguments: &[Value]) {
        let list = self.edge_list(arguments);
        self.instruction_push(Opcode::TailCall, self.function.result, [callee.0, list]);
    }

    /// The function, every label written as its block's index. Panics on an edge to a label whose block never began.
    pub fn finish(mut self) -> IrFunction {
        self.lifetimes_finish();
        if self.labels.is_empty() {
            return self.function;
        }
        // An edge stands in a terminator alone, the last instruction of its block.
        for block in 0..self.function.blocks.len() {
            let Block { instructions_start, instruction_count, .. } = self.function.blocks[block];
            let Some(last) = instruction_count.checked_sub(1) else { continue };
            let index = (instructions_start + last) as usize;
            let Instruction { opcode, operands: [first, second], .. } = self.function.instructions[index];
            let record = second as usize;
            match opcode {
                Opcode::Jump => self.function.instructions[index].operands[0] = self.block_of(first),
                Opcode::Branch => self.words_resolve(record..record + 3, 2),
                Opcode::Switch => {
                    let cases = self.function.extra[record] as usize;
                    self.words_resolve(record + 1..record + 2, 1);
                    self.words_resolve(record + 7..record + 3 + cases * CASE_WORDS, CASE_WORDS);
                }
                _ => {}
            }
        }
        self.function
    }

    fn words_resolve(&mut self, words: std::ops::Range<usize>, step: usize) {
        for word in words.step_by(step) {
            self.function.extra[word] = self.block_of(self.function.extra[word]);
        }
    }

    fn block_of(&self, word: u32) -> u32 {
        if word & Label::TAG == 0 {
            return word;
        }
        match self.labels.get((word & !Label::TAG) as usize) {
            Some(&block) if block != u32::MAX => block,
            _ => panic!("an edge enters a label whose block never began"),
        }
    }
}

// --------------------------------------------------------------------------------------------------------- verifier

/// IR the verifier rejects, Failure modes 32: an internal error naming the function, the opcode and the rule.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct VerifyError {
    pub module: String,
    /// The function's symbol, empty for a rule over the module.
    pub function: String,
    /// The instruction's index and opcode, when the rule is an instruction's.
    pub instruction: Option<(u32, Opcode)>,
    pub rule: String,
}

impl fmt::Display for VerifyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "the IR verifier rejects module `{}`", self.module)?;
        if !self.function.is_empty() {
            write!(formatter, ", function `{}`", self.function)?;
        }
        if let Some((index, opcode)) = self.instruction {
            write!(formatter, ", instruction {index} `{opcode}`")?;
        }
        write!(formatter, ": {}", self.rule)
    }
}

impl std::error::Error for VerifyError {}

/// The symbol the C `main` takes, which no function of a module with an entry may take; the checker refuses it first.
pub const C_MAIN_SYMBOL: &[u8] = lang::C_MAIN_SYMBOL.as_bytes();
/// The prefix of LLVM's intrinsics, whose declarations codegen makes itself, so no symbol takes it.
pub const LLVM_RESERVED_PREFIX: &[u8] = lang::LLVM_RESERVED_PREFIX.as_bytes();

/// A type as it crosses a call: a scalar or vector, or an aggregate by its layout's contents, so two functions' layouts
/// agree when their contents do, whatever their indices.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CallType {
    Value(Type),
    Layout(u128),
}

/// A call signature, `void` as its class.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Signature {
    parameters: Vec<CallType>,
    result: CallType,
}

/// The signature of each callee no function of the module defines, its first call's, by its symbol's bytes, which
/// codegen declares it by, so two symbols of one name are one callee.
type Signatures<'module> = BTreeMap<&'module [u8], Signature>;

/// Checks every rule of the module; the first broken one is the error.
pub fn module_verify(module: &Module) -> Result<(), VerifyError> {
    module_name_verify(module)?;
    pointer_sizes_verify(module)?;
    for index in 0..module.symbols.entries.len() {
        symbol_verify(module, SymbolIndex(index as u32))?;
    }
    symbol_kinds_verify(module)?;
    constants_verify(module)?;
    let defined = functions_by_name(module)?;
    entry_verify(module)?;
    c_symbols_verify(module)?;

    let layout_hashes: Vec<Vec<u128>> = module.functions.iter().map(IrFunction::layout_hashes).collect();
    let mut signatures: Signatures<'_> = BTreeMap::new();
    for (function, layouts) in module.functions.iter().zip(&layout_hashes) {
        let _span = harness::probe!("ir.verify", u64::from(function.symbol.0));
        let dominators = Dominators::new(function);
        let verifier = FunctionVerifier {
            module,
            function,
            defined: &defined,
            layouts,
            layout_hashes: &layout_hashes,
            dominators,
        };
        verifier.function_verify(&mut signatures)?;
    }
    let instructions: usize = module.functions.iter().map(|function| function.instructions.len()).sum();
    harness::log!(Level::Debug, "ir.verified", module.functions.len() as u64, instructions as u64);
    harness::counter!("ir.functions", module.functions.len() as u64);
    harness::counter!("ir.instructions", instructions as u64);
    Ok(())
}

fn module_error(module: &Module, rule: impl Into<String>) -> VerifyError {
    VerifyError { module: module.name.clone(), function: String::new(), instruction: None, rule: rule.into() }
}

fn module_name_verify(module: &Module) -> Result<(), VerifyError> {
    let is_allowed = |byte: u8| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-');
    if module.name.is_empty() || !module.name.bytes().all(is_allowed) {
        let rule = "a module name is letters, digits, `_` and `-`, so a part's `.` names no module";
        return Err(module_error(module, rule));
    }
    Ok(())
}

/// The functions of a module have pointers of one size, some target's.
fn pointer_sizes_verify(module: &Module) -> Result<(), VerifyError> {
    let pointer_bytes = module.pointer_bytes();
    if !TARGETS.iter().any(|target| target.pointer_bytes() == pointer_bytes) {
        return Err(module_error(module, format!("no target has pointers of {pointer_bytes} bytes")));
    }
    if module.functions.iter().any(|function| u32::from(function.pointer_bytes) != pointer_bytes) {
        return Err(module_error(module, "the functions of a module have pointers of one size"));
    }
    Ok(())
}

fn symbol_verify(module: &Module, index: SymbolIndex) -> Result<(), VerifyError> {
    let fail = |rule: &str| Err(module_error(module, rule));
    let symbol = module.symbols.entries[index.0 as usize];
    if symbol.bytes_start > symbol.bytes_end || symbol.bytes_end as usize > module.symbols.bytes.len() {
        return fail("a symbol's bytes lie outside the table");
    }
    let bytes = module.symbols.symbol_bytes(symbol);
    if symbol.kind == SymbolKind::Data {
        if module.symbols.data_is_valid(index, module.pointer_bytes()) {
            return Ok(());
        }
        let rule =
            "a block of data has an alignment, its own hash, and relocations that fill its zeroed pointers in order";
        return fail(rule);
    }
    let is_utf8 = std::str::from_utf8(bytes).is_ok();
    if symbol.kind == SymbolKind::Text {
        return if is_utf8 { Ok(()) } else { fail("a string literal is valid UTF-8, R-106") };
    }
    if bytes.is_empty() || !is_utf8 || bytes.contains(&0) {
        return fail("a function's symbol is UTF-8 text without a zero byte");
    }
    if bytes.starts_with(LLVM_RESERVED_PREFIX) {
        return fail("a function's symbol starts with `llvm.`, which LLVM keeps for intrinsics");
    }
    let is_yield = symbol.kind == SymbolKind::Function && bytes == YIELD_SYMBOL.as_bytes();
    if bytes.starts_with(NYA_RESERVED_PREFIX) && !is_yield {
        let name = String::from_utf8_lossy(bytes);
        return fail(&format!("`{name}`: codegen keeps the symbols that start with `__nya_`"));
    }
    if module.entry.is_some() && bytes == C_MAIN_SYMBOL {
        return fail("a function takes the symbol `main` of the emitted C main");
    }
    Ok(())
}

/// Each constant that a module defines has a `Constant` symbol and a block of data, and is defined once.
fn constants_verify(module: &Module) -> Result<(), VerifyError> {
    let mut defined = BTreeSet::new();
    let is_kind = |symbol, kind| module.symbols.get(symbol).is_some_and(|symbol| symbol.kind == kind);
    for constant in &module.symbols.constants {
        if !is_kind(constant.name, SymbolKind::Constant) || !is_kind(constant.data, SymbolKind::Data) {
            return Err(module_error(module, "a constant is defined by its name and a block of data"));
        }
        if !defined.insert(constant.name) {
            let name = module.symbols.text(constant.name);
            return Err(module_error(module, format!("the constant `{name}` is defined twice")));
        }
    }
    Ok(())
}

/// No C function has a nya function's symbol, since the linker would take one for the other.
fn symbol_kinds_verify(module: &Module) -> Result<(), VerifyError> {
    let names = |kind: SymbolKind| -> BTreeSet<&[u8]> {
        let symbols = module.symbols.entries.iter().filter(|symbol| symbol.kind == kind);
        symbols.map(|symbol| module.symbols.symbol_bytes(*symbol)).collect()
    };
    let nya_names = names(SymbolKind::Function);
    if let Some(shared) = names(SymbolKind::CFunction).intersection(&nya_names).next() {
        let name = String::from_utf8_lossy(shared);
        return Err(module_error(module, format!("a C function and a nya function share the symbol `{name}`")));
    }
    Ok(())
}

/// The index of each function the module defines by its symbol's bytes, of which it defines each once.
fn functions_by_name(module: &Module) -> Result<BTreeMap<&[u8], u32>, VerifyError> {
    let mut defined = BTreeMap::new();
    for (index, function) in module.functions.iter().enumerate() {
        let symbol = module.symbols.get(function.symbol).filter(|symbol| symbol.kind == SymbolKind::Function);
        let symbol =
            symbol.ok_or_else(|| module_error(module, format!("function {index} names no function symbol")))?;
        let name = module.symbols.symbol_bytes(symbol);
        let takes_site = function.parameters() == [Type::class(Class::U32).0].as_slice();
        if name == YIELD_SYMBOL.as_bytes() && !(takes_site && function.result.is_void()) {
            return Err(module_error(module, format!("`{YIELD_SYMBOL}` takes one u32 and returns nothing, R-350")));
        }
        if defined.insert(name, index as u32).is_some() {
            let name = String::from_utf8_lossy(name);
            return Err(module_error(module, format!("two functions define `{name}`")));
        }
    }
    Ok(defined)
}

fn entry_verify(module: &Module) -> Result<(), VerifyError> {
    let Some(entry) = module.entry else { return Ok(()) };
    let Some(function) = module.functions.get(entry as usize) else {
        return Err(module_error(module, "the entry is no function"));
    };
    if function.parameters().is_empty() && function.result.is_void() {
        return Ok(());
    }
    let status = Type::class(Class::U32);
    if function.parameters() != [status.0] || function.result != status {
        return Err(module_error(module, "the entry takes nothing and returns nothing, or a `u32` for a `u32`"));
    }
    Ok(())
}

/// Holds each function C calls to a C function's symbol of its own, or gives the broken rule.
fn c_symbols_verify(module: &Module) -> Result<(), VerifyError> {
    let mut names: BTreeSet<&[u8]> = BTreeSet::new();
    for function in &module.functions {
        let Some(c_symbol) = function.c_symbol else { continue };
        let symbol = module.symbols.get(c_symbol).filter(|symbol| symbol.kind == SymbolKind::CFunction);
        let symbol = symbol.ok_or_else(|| module_error(module, "C calls a function by a C function's symbol"))?;
        let name = module.symbols.symbol_bytes(symbol);
        if !names.insert(name) {
            let name = String::from_utf8_lossy(name);
            return Err(module_error(module, format!("C calls two functions by `{name}`")));
        }
    }
    Ok(())
}

/// Checks one function, in `function_verify`'s order.
struct FunctionVerifier<'module> {
    module: &'module Module,
    function: &'module IrFunction,
    defined: &'module BTreeMap<&'module [u8], u32>,
    /// This function's layout hashes, and every function's by index.
    layouts: &'module [u128],
    layout_hashes: &'module [Vec<u128>],
    dominators: Dominators,
}

/// Each block's neighbours along the edges one way, a range per block of one array.
struct Neighbours {
    /// Where each block's range starts in `blocks`, and the end of the last.
    starts: Vec<u32>,
    blocks: Vec<u32>,
}

impl Neighbours {
    /// The blocks each block's terminator enters; an edge to no block is left out.
    fn successors(function: &IrFunction) -> Self {
        let count = function.blocks.len();
        let mut found = Self { starts: Vec::with_capacity(count + 1), blocks: Vec::with_capacity(2 * count) };
        found.starts.push(0);
        for block in &function.blocks {
            let last = (block.instructions_start as usize + block.instruction_count as usize).checked_sub(1);
            if let Some(terminator) = last.and_then(|last| function.instructions.get(last)) {
                let entered =
                    |edge: Edge<'_>| found.blocks.extend(Some(edge.block).filter(|&to| (to as usize) < count));
                // The edges before a record outside `extra` are kept; the verifier reports the record.
                let _ = function.edges_walk(terminator, entered);
            }
            found.starts.push(found.blocks.len() as u32);
        }
        found
    }

    /// The same edges the other way.
    fn reversed(&self) -> Self {
        let count = self.starts.len() - 1;
        let mut starts = vec![0u32; count + 1];
        for &to in &self.blocks {
            starts[to as usize + 1] += 1;
        }
        for index in 0..count {
            starts[index + 1] += starts[index];
        }
        let mut next = starts.clone();
        let mut blocks = vec![0u32; self.blocks.len()];
        for from in 0..count as u32 {
            for &to in self.neighbours(from) {
                blocks[next[to as usize] as usize] = from;
                next[to as usize] += 1;
            }
        }
        Self { starts, blocks }
    }

    /// The blocks the entry reaches, each after every block first reached through it.
    fn postorder(&self) -> Vec<u32> {
        let count = self.starts.len() - 1;
        let mut postorder: Vec<u32> = Vec::with_capacity(count);
        let mut is_seen = vec![false; count];
        // Each block entered and not yet left, with how many of its neighbours have been looked at.
        let mut entered: Vec<(u32, usize)> = vec![(0, 0)];
        is_seen[0] = true;
        while let Some((block, looked_at)) = entered.last_mut() {
            let Some(&neighbour) = self.neighbours(*block).get(*looked_at) else {
                postorder.push(*block);
                entered.pop();
                continue;
            };
            *looked_at += 1;
            if !std::mem::replace(&mut is_seen[neighbour as usize], true) {
                entered.push((neighbour, 0));
            }
        }
        postorder
    }

    fn neighbours(&self, block: u32) -> &[u32] {
        let block = block as usize;
        &self.blocks[self.starts[block] as usize..self.starts[block + 1] as usize]
    }
}

/// A count or position in a function's rows as the 32 bit index the IR holds.
fn word_index(count: usize) -> u32 {
    u32::try_from(count).expect("a function's words are indexed by 32 bits")
}

/// Which blocks each block dominates, as ranges of a numbering of the dominator tree. A row holds a block's own number
/// and the end of the numbers of what it dominates, the empty `UNREACHED` for a block no edge reaches; a function of
/// one block has no rows.
struct Dominators {
    ranges: Vec<[u32; 2]>,
}

impl Dominators {
    const UNREACHED: [u32; 2] = [u32::MAX, 0];

    /// Total over IR the verifier rejects: an edge to no block is left out here and reported there.
    fn new(function: &IrFunction) -> Self {
        let count = function.blocks.len();
        if count <= 1 {
            return Self { ranges: Vec::new() };
        }
        let successors = Neighbours::successors(function);
        let postorder = successors.postorder();
        let predecessors = successors.reversed();
        // The positions in reverse postorder serve again as the counts of what each block dominates.
        let ImmediateDominators { immediate, order: mut dominated } = immediate_dominators(&postorder, &predecessors);
        dominated.fill(1);
        // A block leaves the walk after each it dominates, so its count is whole when its own dominator takes it.
        for &block in postorder.iter().filter(|&&block| block != 0) {
            dominated[immediate[block as usize] as usize] += dominated[block as usize];
        }
        // A block's row holds its own number and the one its next dominated block takes, which ends as the end of its
        // range, so a dominator is numbered before every block it dominates.
        let mut ranges = vec![Self::UNREACHED; count];
        ranges[0] = [0, 1];
        for &block in postorder.iter().rev().filter(|&&block| block != 0) {
            let above = immediate[block as usize] as usize;
            let number = ranges[above][1];
            ranges[above][1] += dominated[block as usize];
            ranges[block as usize] = [number, number + 1];
        }
        Self { ranges }
    }

    /// Whether every path from the entry to `block` passes `dominator`; a block no edge reaches is dominated by all.
    fn dominates(&self, dominator: u32, block: u32) -> bool {
        if dominator == block {
            return true;
        }
        let number = self.ranges[block as usize][0];
        let [first, end] = self.ranges[dominator as usize];
        self.ranges[block as usize] == Self::UNREACHED || (first <= number && number < end)
    }
}

/// What the iteration over reverse postorder of Cooper, Harvey and Kennedy gives: each block's immediate dominator, the
/// entry its own and `u32::MAX` for a block no edge reaches, and each block's position in reverse postorder.
struct ImmediateDominators {
    immediate: Vec<u32>,
    order: Vec<u32>,
}

fn immediate_dominators(postorder: &[u32], predecessors: &Neighbours) -> ImmediateDominators {
    let count = predecessors.starts.len() - 1;
    let mut order = vec![u32::MAX; count];
    for (position, &block) in postorder.iter().rev().enumerate() {
        order[block as usize] = word_index(position);
    }
    let mut found = ImmediateDominators { immediate: vec![u32::MAX; count], order };
    found.immediate[0] = 0;
    let mut changed = true;
    while changed {
        changed = false;
        for &block in postorder.iter().rev().filter(|&&block| block != 0) {
            let placed = predecessors.neighbours(block).iter().copied();
            let placed = placed.filter(|&before| found.immediate[before as usize] != u32::MAX);
            let nearest = placed.reduce(|left, right| found.nearest_common(left, right));
            if let Some(nearest) = nearest
                && found.immediate[block as usize] != nearest
            {
                found.immediate[block as usize] = nearest;
                changed = true;
            }
        }
    }
    found
}

impl ImmediateDominators {
    /// The nearest block dominating both.
    fn nearest_common(&self, mut left: u32, mut right: u32) -> u32 {
        while left != right {
            if self.order[left as usize] > self.order[right as usize] {
                left = self.immediate[left as usize];
            } else {
                right = self.immediate[right as usize];
            }
        }
        left
    }
}

impl<'module> FunctionVerifier<'module> {
    fn error(&self, instruction: Option<u32>, rule: impl Into<String>) -> VerifyError {
        VerifyError {
            module: self.module.name.clone(),
            function: self.module.symbols.text(self.function.symbol),
            instruction: instruction
                .and_then(|index| self.function.instruction(index).map(|item| (index, item.opcode))),
            rule: rule.into(),
        }
    }

    /// A type that is a class, a vector or a layout of this function.
    fn type_valid(&self, value_type: Type) -> bool {
        value_type.as_lanes().is_some() || self.function.layout(value_type).is_some()
    }

    /// A type a value may have across a call or in a parameter beside an aggregate: a scalar or vector, never `void`
    /// or `b1`, the IR's own truth value, which crosses as a `b8`.
    fn crosses_calls(value_type: Type) -> bool {
        value_type.lane().is_some_and(|lane| !matches!(lane, Class::Void | Class::B1))
    }

    /// The type a value of `value_type` crosses a call as, given its function's layout hashes; `None` for one that
    /// crosses none.
    fn call_type(layouts: &[u128], value_type: Type) -> Option<CallType> {
        match value_type.as_layout() {
            Some(index) => layouts.get(index as usize).map(|hash| CallType::Layout(*hash)),
            None => Self::crosses_calls(value_type).then_some(CallType::Value(value_type)),
        }
    }

    /// The type a function's or a call's result crosses as: `void`, or a type that crosses calls; `None` for another.
    fn result_type(layouts: &[u128], result: Type) -> Option<CallType> {
        if result.is_void() { Some(CallType::Value(Type::VOID)) } else { Self::call_type(layouts, result) }
    }

    /// The signature the function at `index` of the module is defined with; `None` when a type of it crosses no call.
    fn defined_signature(&self, index: u32) -> Option<Signature> {
        let function = &self.module.functions[index as usize];
        let layouts = &self.layout_hashes[index as usize];
        let mut parameters = Vec::with_capacity(function.parameters().len());
        for parameter in function.parameters() {
            parameters.push(Self::call_type(layouts, Type(*parameter))?);
        }
        Some(Signature { parameters, result: Self::result_type(layouts, function.result)? })
    }

    fn function_verify(&self, signatures: &mut Signatures<'module>) -> Result<(), VerifyError> {
        self.layouts_verify()?;
        self.signature_verify()?;
        self.blocks_verify()?;
        self.frame_verify()?;
        self.sites_verify()?;
        self.cleanup_scopes_verify()?;
        self.lifetimes_verify()?;
        self.instructions_verify(signatures)
    }

    /// Each lifetime is that of a stack slot and ends after the instruction that gives what it holds, in their order.
    fn lifetimes_verify(&self) -> Result<(), VerifyError> {
        let function = self.function;
        let start = function.lifetimes_start;
        let count = function.extra.get(start as usize).copied();
        if start != LIFETIMES_NONE && count.is_none_or(|count| function.lifetimes().len() != count as usize) {
            return Err(self.error(None, "the lifetimes lie inside extra"));
        }
        if !function.lifetimes().is_sorted_by(|before, after| before.instruction < after.instruction) {
            return Err(self.error(None, "the lifetimes follow the instructions' order, one for each"));
        }
        for lifetime in function.lifetimes() {
            let has_slot = function.instruction(lifetime.instruction).is_some_and(|given| given.opcode.has_slot());
            let is_past_end = usize::try_from(lifetime.end).is_ok_and(|end| end > function.instructions.len());
            if !has_slot || lifetime.end <= lifetime.instruction || is_past_end {
                let rule = "a lifetime is that of a stack slot and ends after its instruction";
                return Err(self.error(Some(lifetime.instruction), rule));
            }
        }
        Ok(())
    }

    fn layouts_verify(&self) -> Result<(), VerifyError> {
        for (index, layout) in self.function.layouts.iter().enumerate() {
            if !layout.align.is_power_of_two() || layout.size % u64::from(layout.align) != 0 {
                return Err(self.error(None, format!("layout {index}'s alignment is a power of two dividing its size")));
            }
            for field_index in 0..layout.field_count {
                let field = self
                    .function
                    .field(layout, field_index)
                    .ok_or_else(|| self.error(None, format!("layout {index}'s fields lie outside extra")))?;
                let nested = field.field_type.as_layout().is_some_and(|nested| nested < index as u32);
                if field.field_type.as_lanes().is_none() && !nested {
                    return Err(
                        self.error(None, format!("layout {index}'s field is a class, a vector or an earlier layout"))
                    );
                }
                // `void` has no bytes: a field of it, or a union's variant without a payload.
                let (size, align) = self.function.size_align(field.field_type).unwrap_or((0, 1));
                let fits = field.offset.checked_add(size).is_some_and(|end| end <= layout.size);
                if !fits || field.offset % u64::from(align) != 0 || align > layout.align {
                    return Err(self.error(None, format!("layout {index}'s field {field_index} is misplaced")));
                }
                if layout.is_union && field.offset != 0 {
                    return Err(self.error(None, format!("layout {index} is a union, its fields at 0")));
                }
                if !is_own_align(&field, layout.align) {
                    let rule = "0 or a power of two that divides its offset and is at most the layout's";
                    let field = format!("layout {index}'s field {field_index}");
                    return Err(self.error(None, format!("{field}'s own alignment is {rule}")));
                }
            }
        }
        Ok(())
    }

    fn signature_verify(&self) -> Result<(), VerifyError> {
        if Self::result_type(self.layouts, self.function.result).is_none() {
            return Err(self.error(None, "a function returns void, a scalar other than b1, or an aggregate"));
        }
        if self.function.blocks.is_empty() {
            return Err(self.error(None, "a function has an entry block"));
        }
        if self.function.c_symbol.is_some() && !self.is_callable_from_c() {
            let rule = "a function C calls takes and returns scalars other than b1, vectors of numbers and aggregates";
            return Err(self.error(None, rule));
        }
        for parameter in self.function.parameters() {
            if !self.is_parameter(Type(*parameter)) {
                return Err(self.error(None, "a parameter is a scalar other than b1, or an aggregate"));
            }
        }
        let first_parameter = self.function.parameters().first().map(|&word| Type(word));
        if self.function.takes_environment && first_parameter != Some(Type::class(Class::Pointer)) {
            return Err(self.error(None, "the first parameter of a closure's code is its environment, a ptr"));
        }
        Ok(())
    }

    /// Whether a function takes a parameter of a type: what crosses calls, and an aggregate as its address.
    fn is_parameter(&self, value_type: Type) -> bool {
        Self::crosses_calls(value_type) || self.function.layout(value_type).is_some()
    }

    /// Whether C takes a value of a type and gives one: a scalar other than `b1`, a vector of numbers or an aggregate,
    /// what clang makes of which code generation asks it, R-303.
    fn is_passable_to_c(&self, value_type: Type) -> bool {
        match value_type.as_lanes() {
            Some((class, 1)) => !matches!(class, Class::Void | Class::B1),
            Some((class, _)) => !class.is_boolean() && class != Class::Pointer,
            None => self.function.layout(value_type).is_some(),
        }
    }

    /// Whether C can call the function by its types.
    fn is_callable_from_c(&self) -> bool {
        let is_result = self.function.result.is_void() || self.is_passable_to_c(self.function.result);
        is_result && self.function.parameters().iter().all(|parameter| self.is_passable_to_c(Type(*parameter)))
    }

    /// Each block's arguments and instructions follow the earlier block's, and every instruction is in a block.
    fn blocks_verify(&self) -> Result<(), VerifyError> {
        let function = self.function;
        let mut arguments_end = 0u64;
        let mut instructions_end = 0u64;
        for (index, block) in function.blocks.iter().enumerate() {
            let start = block.arguments_start as usize;
            let arguments = function.extra.get(start..start + block.argument_count as usize);
            let Some(arguments) = arguments.filter(|_| u64::from(block.arguments_start) >= arguments_end) else {
                return Err(
                    self.error(None, format!("block {index}'s arguments lie in extra after the earlier block's"))
                );
            };
            // An aggregate's value is an address its instruction writes again when it runs again, so none crosses an
            // edge; the paths to a block write one slot instead.
            let passes = |argument: &u32| Self::crosses_calls(Type(*argument));
            if index > 0 && !arguments.iter().all(passes) {
                return Err(self.error(None, format!("block {index}'s argument is a scalar or vector other than b1")));
            }
            arguments_end = u64::from(block.arguments_start) + u64::from(block.argument_count);
            if u64::from(block.instructions_start) != instructions_end || block.instruction_count == 0 {
                return Err(self.error(None, format!("block {index}'s instructions follow the earlier block's")));
            }
            instructions_end += u64::from(block.instruction_count);
        }
        if instructions_end != function.instructions.len() as u64 {
            return Err(self.error(None, "every instruction is in a block"));
        }
        Ok(())
    }

    fn frame_verify(&self) -> Result<(), VerifyError> {
        if self.function.frame_bytes() > FRAME_BYTES_MAX {
            return Err(self.error(None, format!("the stack slots take at most {FRAME_BYTES_MAX} bytes, R-330")));
        }
        Ok(())
    }

    fn sites_verify(&self) -> Result<(), VerifyError> {
        let mut next = 0u32;
        for site in &self.function.sites {
            let checks = self.function.instruction(site.instruction).is_some_and(Instruction::has_site);
            if site.instruction < next || !checks || site.offset == SITE_NONE {
                return Err(
                    self.error(None, "each site is an offset, of an instruction that checks its operands, in order")
                );
            }
            next = site.instruction + 1;
        }
        let path = self.function.path.map(|path| self.module.symbols.get(path).map(|symbol| symbol.kind));
        if path.is_some_and(|kind| kind != Some(SymbolKind::Text)) {
            return Err(self.error(None, "the sites' file is a text symbol"));
        }
        Ok(())
    }

    /// Each cleanup scope lies in an earlier one, and a block of deferred code in the scope around its own.
    fn cleanup_scopes_verify(&self) -> Result<(), VerifyError> {
        let scopes = &self.function.cleanup_scopes;
        let lies_before = |scope: u32, end: usize| scope == CLEANUP_NONE || (scope as usize) < end;
        if !scopes.iter().enumerate().all(|(index, parent)| lies_before(*parent, index)) {
            return Err(self.error(None, "a cleanup scope lies in an earlier one"));
        }
        for (index, block) in self.function.blocks.iter().enumerate() {
            let around = if block.cleanup_of == CLEANUP_NONE {
                lies_before(block.cleanup_scope, scopes.len())
            } else {
                scopes.get(block.cleanup_of as usize) == Some(&block.cleanup_scope)
            };
            if !around || (index == 0 && (block.cleanup_scope, block.cleanup_of) != (CLEANUP_NONE, CLEANUP_NONE)) {
                return Err(self.error(
                    None,
                    format!("block {index} lies in a cleanup scope, its own deferred code in the scope around it"),
                ));
            }
        }
        Ok(())
    }

    fn instructions_verify(&self, signatures: &mut Signatures<'module>) -> Result<(), VerifyError> {
        for (block_index, block) in self.function.blocks.iter().enumerate() {
            let end = block.instructions_start + block.instruction_count;
            for index in block.instructions_start..end {
                let instruction = &self.function.instructions[index as usize];
                if instruction.opcode.is_terminator() != (index + 1 == end) {
                    return Err(self.error(Some(index), "a block ends in its one terminator"));
                }
                if !self.type_valid(instruction.type_word) {
                    return Err(self.error(Some(index), "the type word names no class or layout"));
                }
                let verifier = InstructionVerifier {
                    verifier: self,
                    function: self.function,
                    instruction,
                    index,
                    block: block_index as u32,
                };
                verifier.instruction_verify(signatures)?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Conversion {
    Exact,
    Wrap,
    Round,
    Truncate,
    Saturate,
}

/// Checks one instruction by its row's rule, in the block it stands in.
struct InstructionVerifier<'verifier, 'module> {
    verifier: &'verifier FunctionVerifier<'module>,
    function: &'module IrFunction,
    instruction: &'module Instruction,
    index: u32,
    block: u32,
}

impl<'module> InstructionVerifier<'_, 'module> {
    /// Checks the instruction by its row's rule, each family of rows by the function named for it.
    fn instruction_verify(&self, signatures: &mut Signatures<'module>) -> Result<(), VerifyError> {
        match self.instruction.opcode {
            Opcode::Const => self.constant_verify(),
            Opcode::Add
            | Opcode::Subtract
            | Opcode::Multiply
            | Opcode::AddWrap
            | Opcode::SubtractWrap
            | Opcode::MultiplyWrap
            | Opcode::Divide
            | Opcode::Remainder
            | Opcode::DivideWrap
            | Opcode::RemainderWrap
            | Opcode::BitAnd
            | Opcode::BitOr
            | Opcode::BitXor => self.integer_binary_verify(),
            Opcode::BitNot => self.bit_not_verify(),
            Opcode::ShiftLeft | Opcode::ShiftRight => self.shift_verify(),
            Opcode::AddOverflow | Opcode::SubtractOverflow | Opcode::MultiplyOverflow => {
                self.overflow_flag_arithmetic_verify()
            }
            Opcode::Equal
            | Opcode::NotEqual
            | Opcode::CompareLess
            | Opcode::CompareLessEqual
            | Opcode::CompareGreater
            | Opcode::CompareGreaterEqual => self.compare_verify(),
            Opcode::ReduceAnd | Opcode::ReduceOr => self.reduce_verify(),
            Opcode::FloatAdd | Opcode::FloatSubtract | Opcode::FloatMultiply | Opcode::FloatDivide => {
                self.float_binary_verify()
            }
            Opcode::FloatMultiplyAdd => self.float_multiply_add_verify(),
            Opcode::FloatNegate => self.float_negate_verify(),
            Opcode::Convert => self.convert_verify(Conversion::Exact),
            Opcode::ConvertWrap => self.convert_verify(Conversion::Wrap),
            Opcode::ConvertRound => self.convert_verify(Conversion::Round),
            Opcode::ConvertTruncate => self.convert_verify(Conversion::Truncate),
            Opcode::ConvertSaturate => self.convert_verify(Conversion::Saturate),
            Opcode::Bitcast => self.bitcast_verify(),
            Opcode::Field => self.field_verify(),
            Opcode::Local => self.local_verify(),
            Opcode::Context => self.context_verify(),
            Opcode::Element => self.element_verify(),
            Opcode::Load => self.load_verify(),
            Opcode::Store => self.store_verify(),
            Opcode::Copy => self.copy_verify(),
            Opcode::AtomicLoad => self.atomic_load_verify(),
            Opcode::AtomicStore => self.atomic_store_verify(),
            Opcode::AtomicRmw => self.atomic_update_verify(),
            Opcode::CompareExchange | Opcode::CompareExchangeWeak => self.compare_exchange_verify(),
            Opcode::Fence => self.fence_verify(),
            Opcode::Call => self.call_verify(signatures),
            Opcode::TailCall => self.tail_call_verify(signatures),
            Opcode::CallValue => self.call_value_verify(),
            Opcode::CallC | Opcode::CallCVariadic => self.call_c_verify(),
            Opcode::Yield => self.yield_verify(),
            Opcode::Asm => self.instruction.opcode.not_supported(),
            Opcode::Check => self.check_verify(),
            Opcode::Trap => self.trap_verify(),
            Opcode::Jump => self.edges_verify(),
            Opcode::Branch => self.branch_verify(),
            Opcode::Switch => self.switch_verify(),
            Opcode::Return => self.return_verify(),
        }
    }

    fn error(&self, rule: impl Into<String>) -> VerifyError {
        self.verifier.error(Some(self.index), rule)
    }

    fn fail(&self, rule: &str) -> Result<(), VerifyError> {
        Err(self.error(rule))
    }

    /// The operand's type when it is defined before the instruction, in this block or one that dominates it: an
    /// instruction's value or a block's argument.
    fn operand_type(&self, operand: u32) -> Result<Type, VerifyError> {
        let value = Value(operand);
        let definition = match value.as_argument() {
            Some(argument) => self.function.argument_block(argument),
            None if value == Value::NONE || value.0 >= self.index => None,
            None if value.0 >= self.function.blocks[self.block as usize].instructions_start => Some(self.block),
            None => {
                let after = self.function.blocks.partition_point(|block| block.instructions_start <= value.0);
                after.checked_sub(1).map(|index| index as u32)
            }
        };
        let is_defined_before = definition.is_some_and(|definition| {
            definition <= self.block && self.verifier.dominators.dominates(definition, self.block)
        });
        let value_type = is_defined_before.then(|| self.function.value_type(value)).flatten();
        value_type.ok_or_else(|| self.error(format!("operand {operand:#x} is no value defined before it")))
    }

    fn operand_class(&self, operand: u32) -> Result<Class, VerifyError> {
        let class = self.operand_type(operand)?.as_class();
        class.ok_or_else(|| self.error("an operand is an aggregate or a vector where a scalar stands"))
    }

    /// The words of `extra` the instruction's row holds.
    fn record(&self) -> Result<&'module [u32], VerifyError> {
        self.function.record(self.instruction).ok_or_else(|| self.error("the record lies outside extra"))
    }

    fn constant_verify(&self) -> Result<(), VerifyError> {
        let constant_type = self.instruction.type_word;
        let Some(constant) = self.function.constant(self.instruction.operands[0]) else {
            return self.fail("the constant's record lies outside extra");
        };
        let Some((size, _)) = self.function.size_align(constant_type) else {
            return self.fail("a constant has a type with a size");
        };
        if u64::from(constant.byte_count) != size {
            return self.fail("a constant holds exactly its type's bytes");
        }
        self.relocations_verify(&constant)?;
        if let Some((lane, lanes)) = constant_type.as_vector() {
            return self.vector_constant_verify(&constant, lane, lanes);
        }
        match constant_type.as_class() {
            Some(Class::Pointer) => {
                let is_address = constant.relocations.len() == 1;
                let is_null = constant.relocations.is_empty() && constant.bytes().all(|byte| byte == 0);
                if !is_address && !is_null {
                    return self.fail("a ptr constant is one symbol's address or zero");
                }
            }
            Some(Class::B1 | Class::B8) if constant.byte(0).is_some_and(|byte| byte > 1) => {
                return self.fail("a boolean constant is 0 or 1");
            }
            Some(_) if !constant.relocations.is_empty() => {
                return self.fail("only a ptr or an aggregate has relocations");
            }
            _ => {}
        }
        Ok(())
    }

    fn relocations_verify(&self, constant: &Constant<'_>) -> Result<(), VerifyError> {
        let pointer_bytes = u32::from(self.function.pointer_bytes);
        let mut end = 0u32;
        for (offset, symbol) in constant.relocation_pairs() {
            let is_inside = offset.checked_add(pointer_bytes).is_some_and(|slot_end| slot_end <= constant.byte_count);
            let slot = offset as usize / 4..(offset as usize + pointer_bytes as usize) / 4;
            let is_zeroed = is_inside && constant.words[slot].iter().all(|&word| word == 0);
            if offset < end || offset % pointer_bytes != 0 || !is_zeroed {
                return self.fail("each relocation fills its own aligned, zeroed pointer slot, in order");
            }
            end = offset + pointer_bytes;
            if self.verifier.module.symbols.get(symbol).is_none() {
                return self
                    .fail("a relocation names a string literal, a block of data, a C function or a nya function");
            }
        }
        Ok(())
    }

    fn vector_constant_verify(&self, constant: &Constant<'_>, lane: Class, lanes: u32) -> Result<(), VerifyError> {
        let lanes_end = lane.bytes() * lanes;
        let is_padded = (lanes_end..constant.byte_count).all(|index| constant.byte(index) == Some(0));
        if !constant.relocations.is_empty() || !is_padded {
            return self.fail("a vector constant has no relocation, and the lane after a third is zero");
        }
        if lane.is_boolean() && constant.bytes().any(|byte| byte > 1) {
            return self.fail("a boolean constant is 0 or 1");
        }
        Ok(())
    }

    fn integer_binary_verify(&self) -> Result<(), VerifyError> {
        let result_type = self.instruction.type_word;
        let is_bitwise = self.instruction.opcode.is_bitwise();
        let takes = |lane: Class| lane.is_integer() || (is_bitwise && lane == Class::B1);
        if !result_type.lane().is_some_and(takes) {
            return self.fail("the type word is an integer class or its vector, or of b1 for a bitwise row");
        }
        for operand in self.instruction.operands {
            if self.operand_type(operand)? != result_type {
                return self.fail("both operands have the type word's class");
            }
        }
        Ok(())
    }

    fn bit_not_verify(&self) -> Result<(), VerifyError> {
        let result_type = self.instruction.type_word;
        let [inverted, unused] = self.instruction.operands;
        if !result_type.lane().is_some_and(|lane| lane.is_integer() || lane == Class::B1) {
            return self.fail("the type word is an integer class, b1 or a vector of one");
        }
        if self.operand_type(inverted)? != result_type || unused != Value::NONE.0 {
            return self.fail("the one operand has the type word's class");
        }
        Ok(())
    }

    fn shift_verify(&self) -> Result<(), VerifyError> {
        let result_type = self.instruction.type_word;
        let [shifted, count] = self.instruction.operands;
        if !result_type.lane().is_some_and(Class::is_integer) || self.operand_type(shifted)? != result_type {
            return self.fail("the value is an integer of the type word's class");
        }
        let count_type = self.operand_type(count)?;
        let Some(count_lane) = count_type.lane() else {
            return self.fail("an operand is an aggregate where a scalar or vector stands");
        };
        let is_per_lane = count_type == result_type.with_lane(count_lane);
        if !count_lane.is_integer() || (count_type.as_vector().is_some() && !is_per_lane) {
            return self.fail("the count is an integer, or a vector of one per lane");
        }
        Ok(())
    }

    fn overflow_flag_arithmetic_verify(&self) -> Result<(), VerifyError> {
        let Some(value_type) = self.flagged_value_type(Class::is_integer) else {
            return self.fail("the type word is the layout of a tuple of an integer at offset 0 and a b1");
        };
        for operand in self.instruction.operands {
            if self.operand_type(operand)? != value_type {
                return self.fail("both operands have the tuple's integer class");
            }
        }
        Ok(())
    }

    /// The T of the tuple (T, b1) the type word is the layout of, when `is_valid` accepts its class and the flag lies
    /// past it.
    fn flagged_value_type(&self, is_valid: impl Fn(Class) -> bool) -> Option<Type> {
        let layout = self.function.layout(self.instruction.type_word).filter(|layout| layout.field_count == 2)?;
        let value = self.function.field(layout, 0)?;
        let flag = self.function.field(layout, 1)?;
        let class = value.field_type.as_class().filter(|class| is_valid(*class))?;
        let is_flag_past = flag.offset >= u64::from(class.bytes()) && flag.field_type == Type::class(Class::B1);
        (value.offset == 0 && is_flag_past).then_some(value.field_type)
    }

    fn compare_verify(&self) -> Result<(), VerifyError> {
        let [left, right] = self.instruction.operands;
        let compared_type = self.operand_type(left)?;
        let Some(compared) = compared_type.lane() else { return self.fail("a compare takes scalars or vectors") };
        if self.instruction.type_word != compared_type.with_lane(Class::B1) {
            return self.fail("a compare's type word is b1, one per lane");
        }
        if self.operand_type(right)? != compared_type {
            return self.fail("both operands have one type");
        }
        let is_equality = matches!(self.instruction.opcode, Opcode::Equal | Opcode::NotEqual);
        let is_number = compared.is_integer() || compared.is_arithmetic_float();
        let is_equality_only = compared.is_boolean() || compared == Class::Pointer;
        if !is_number && !(is_equality && is_equality_only) {
            return self.fail("an ordered compare takes integers, f32 and f64, an equality also b1, b8 and ptr");
        }
        Ok(())
    }

    fn reduce_verify(&self) -> Result<(), VerifyError> {
        let [reduced, unused] = self.instruction.operands;
        let reduced_type = self.operand_type(reduced)?;
        let is_b1_vector = reduced_type.as_vector().is_some() && reduced_type.lane() == Some(Class::B1);
        if self.instruction.type_word != Type::class(Class::B1) || !is_b1_vector {
            return self.fail("a reduction gives the b1 of a b1 vector");
        }
        if unused != Value::NONE.0 {
            return self.fail("a reduction takes one operand");
        }
        Ok(())
    }

    fn float_binary_verify(&self) -> Result<(), VerifyError> {
        self.float_type_verify()?;
        self.float_operands_verify(&self.instruction.operands)
    }

    fn float_multiply_add_verify(&self) -> Result<(), VerifyError> {
        self.float_type_verify()?;
        let right_and_addend = self.record()?;
        self.float_operands_verify(&self.instruction.operands[..1])?;
        self.float_operands_verify(right_and_addend)
    }

    fn float_negate_verify(&self) -> Result<(), VerifyError> {
        self.float_type_verify()?;
        let [negated, unused] = self.instruction.operands;
        if unused != Value::NONE.0 {
            return self.fail("a negation takes one operand");
        }
        self.float_operands_verify(&[negated])
    }

    fn float_type_verify(&self) -> Result<(), VerifyError> {
        if !self.instruction.type_word.lane().is_some_and(Class::is_arithmetic_float) {
            return self.fail("the type word is f32, f64 or a vector of one; f16 has no arithmetic, R-199");
        }
        Ok(())
    }

    fn float_operands_verify(&self, operands: &[u32]) -> Result<(), VerifyError> {
        for operand in operands {
            if self.operand_type(*operand)? != self.instruction.type_word {
                return self.fail("every operand has the type word's type");
            }
        }
        Ok(())
    }

    fn convert_verify(&self, conversion: Conversion) -> Result<(), VerifyError> {
        let [converted, unused] = self.instruction.operands;
        let source_type = self.operand_type(converted)?;
        let target_type = self.instruction.type_word;
        let Some(source) = source_type.lane() else {
            return self.fail("an operand is an aggregate where a scalar or vector stands");
        };
        let Some(target) = target_type.lane() else { return self.fail("the target is a class or a vector") };
        if unused != Value::NONE.0 || source_type.with_lane(target) != target_type {
            return self.fail("a conversion takes one operand, of as many lanes as its target");
        }
        let is_number = |class: Class| class.is_integer() || class.is_float();
        let is_valid = match conversion {
            Conversion::Exact => {
                let is_integral = source.is_bit_pattern() && target.is_bit_pattern();
                is_integral || (is_number(source) && is_number(target))
            }
            Conversion::Wrap => source.is_integer() && target.is_integer() && target.bits() <= source.bits(),
            Conversion::Round if target.is_float() => is_number(source),
            Conversion::Round | Conversion::Truncate => source.is_float() && target.is_integer(),
            Conversion::Saturate => is_number(source) && target.is_integer(),
        };
        if !is_valid {
            return self
                .fail("a convert_wrap's target is an integer no wider, and each row converts between its classes");
        }
        Ok(())
    }

    fn bitcast_verify(&self) -> Result<(), VerifyError> {
        let [cast, unused] = self.instruction.operands;
        let source_type = self.operand_type(cast)?;
        let target_type = self.instruction.type_word;
        let bits = |value_type: Type| {
            let (lane, lanes) = value_type.as_lanes()?;
            (!matches!(lane, Class::Void | Class::B1)).then(|| self.function.class_bits(lane) * lanes)
        };
        if unused != Value::NONE.0 || bits(source_type).is_none() || bits(source_type) != bits(target_type) {
            return self.fail("a bitcast is between scalars or vectors other than b1 of as many bits");
        }
        let is_address = |value_type: Type| value_type == Type::class(Class::Pointer);
        // The other side has as many bits, so it is an integer of a pointer's size.
        let holds_address =
            |value_type: Type| is_address(value_type) || value_type.as_class().is_some_and(Class::is_integer);
        let casts_address = is_address(source_type) || is_address(target_type);
        if casts_address && !(holds_address(source_type) && holds_address(target_type)) {
            return self.fail("a ptr's bits are those of an integer of its size");
        }
        Ok(())
    }

    fn field_verify(&self) -> Result<(), VerifyError> {
        let [place, field_index] = self.instruction.operands;
        let layout_type = self.instruction.type_word;
        let Some(layout) = self.function.layout(layout_type) else {
            return self.fail("the type word is the place's layout");
        };
        let place_type = self.operand_type(place)?;
        if place_type != layout_type && place_type != Type::class(Class::Pointer) {
            return self.fail("the place is a ptr or a value of the type word's layout");
        }
        if field_index >= layout.field_count {
            return self.fail("the field's index is in the layout");
        }
        Ok(())
    }

    fn local_verify(&self) -> Result<(), VerifyError> {
        let is_sized = self.function.size_align(self.instruction.type_word).is_some();
        if !is_sized || self.instruction.operands != [Value::NONE.0; 2] {
            return self.fail("a slot holds a type with a size and takes no operand");
        }
        Ok(())
    }

    fn context_verify(&self) -> Result<(), VerifyError> {
        let is_pointer = self.instruction.type_word == Type::class(Class::Pointer);
        if !is_pointer || self.instruction.operands != [Value::NONE.0; 2] {
            return self.fail("the context pointer is a ptr and takes no operand");
        }
        Ok(())
    }

    fn element_verify(&self) -> Result<(), VerifyError> {
        let [place, element_index] = self.instruction.operands;
        if self.function.size_align(self.instruction.type_word).is_none() {
            return self.fail("an element has a type with a size");
        }
        self.place_type(place)?;
        if self.operand_type(element_index)? != Type::class(Class::U64) {
            return self.fail("an element's index is a u64");
        }
        Ok(())
    }

    /// The type of an operand that is a place: a `ptr` or an aggregate's value, its address.
    fn place_type(&self, place: u32) -> Result<Type, VerifyError> {
        let place_type = self.operand_type(place)?;
        if place_type.as_layout().is_none() && place_type != Type::class(Class::Pointer) {
            return Err(self.error("the place is a ptr or an aggregate's value"));
        }
        Ok(place_type)
    }

    /// Whether a place of `place_type`, when it is an aggregate's value, has room for a value of `accessed_type`, a type
    /// with a size; what a `ptr` points at is not known.
    fn place_has_room(&self, place_type: Type, accessed_type: Type) -> bool {
        let Some(layout) = self.function.layout(place_type) else { return true };
        let Some((size, align)) = self.function.size_align(accessed_type) else { return true };
        size <= layout.size && align <= layout.align
    }

    fn load_verify(&self) -> Result<(), VerifyError> {
        let [place, ranges] = self.instruction.operands;
        let loaded_type = self.instruction.type_word;
        if self.function.size_align(loaded_type).is_none() {
            return self.fail("a load reads a type with a size");
        }
        if ranges != Value::NONE.0 {
            self.valid_ranges_verify()?;
        }
        if !self.place_has_room(self.place_type(place)?, loaded_type) {
            return self.fail("a load from an aggregate's value fits the layout's size and alignment");
        }
        Ok(())
    }

    fn valid_ranges_verify(&self) -> Result<(), VerifyError> {
        let Some(lane) = self.instruction.type_word.lane() else {
            return self.fail("a validated load reads a scalar or a vector, an aggregate's parts each their own");
        };
        let Some(ranges) = self.function.valid_ranges(self.instruction) else {
            return self.fail("the ranges lie outside extra");
        };
        let is_each_ordered = ranges.iter().all(|(low, high)| low <= high);
        let is_apart = |pair: &[(u128, u128)]| matches!(pair, [(_, high), (next_low, _)] if high < next_low);
        let is_ordered = is_each_ordered && ranges.windows(2).all(is_apart);
        let bits = self.function.class_bits(lane);
        let fits = ranges.last().is_some_and(|(_, high)| bits == 128 || high >> bits == 0);
        let is_checked = lane.is_integer() || matches!(lane, Class::B8 | Class::Pointer);
        if !is_ordered || !fits || !is_checked {
            return self.fail("a validated load takes ranges of an integer's, a b8's or a ptr's bits, in order");
        }
        Ok(())
    }

    fn store_verify(&self) -> Result<(), VerifyError> {
        let [place, stored] = self.instruction.operands;
        let stored_type = self.instruction.type_word;
        if !stored_type.lane().is_some_and(|lane| lane != Class::Void) {
            return self.fail("a store writes a scalar or a vector; an aggregate is a copy");
        }
        if !self.place_has_room(self.place_type(place)?, stored_type) {
            return self.fail("a store to an aggregate's value fits the layout's size and alignment");
        }
        if self.operand_type(stored)? != stored_type {
            return self.fail("the stored value has the type word's type");
        }
        Ok(())
    }

    fn copy_verify(&self) -> Result<(), VerifyError> {
        if self.instruction.type_word.as_layout().is_none() {
            return self.fail("a copy moves an aggregate; a scalar is a store");
        }
        for place in self.instruction.operands {
            if !self.place_has_room(self.place_type(place)?, self.instruction.type_word) {
                return self.fail("a copy at an aggregate's value fits the layout's size and alignment");
            }
        }
        Ok(())
    }

    fn atomic_load_verify(&self) -> Result<(), VerifyError> {
        self.atomic_place_verify(self.atomic_type())?;
        self.ordering_verify(self.instruction.operands[1], MemoryOrdering::orders_load)
    }

    fn atomic_store_verify(&self) -> Result<(), VerifyError> {
        let value_type = self.atomic_place_verify(self.atomic_type())?;
        let [value, ordering] = self.record()? else {
            return self.fail("an atomic's record holds its values and orderings");
        };
        self.atomic_value_verify(*value, value_type)?;
        self.ordering_verify(*ordering, MemoryOrdering::orders_store)
    }

    fn atomic_update_verify(&self) -> Result<(), VerifyError> {
        let value_type = self.atomic_place_verify(self.atomic_type())?;
        let [operation, value, ordering] = self.record()? else {
            return self.fail("an atomic's record holds its values and orderings");
        };
        let operation = AtomicOperation::from_word(*operation);
        let is_exchange = operation == Some(AtomicOperation::Exchange);
        if operation.is_none() || (value_type == Type::class(Class::Pointer) && !is_exchange) {
            return self.fail("an atomic_rmw names an operation, a ptr's the exchange");
        }
        self.atomic_value_verify(*value, value_type)?;
        self.ordering_verify(*ordering, |_| true)
    }

    fn compare_exchange_verify(&self) -> Result<(), VerifyError> {
        let value_type = self.atomic_place_verify(self.flagged_value_type(is_atomic))?;
        let [expected, desired, success, failure] = self.record()? else {
            return self.fail("an atomic's record holds its values and orderings");
        };
        self.atomic_value_verify(*expected, value_type)?;
        self.atomic_value_verify(*desired, value_type)?;
        self.ordering_verify(*success, |_| true)?;
        self.ordering_verify(*failure, MemoryOrdering::orders_load)
    }

    /// The type word of an atomic row that names its value's class itself.
    fn atomic_type(&self) -> Option<Type> {
        Some(self.instruction.type_word).filter(|value_type| value_type.as_class().is_some_and(is_atomic))
    }

    /// Checks that an atomic row's place has room for a value of `value_type`, which it returns.
    fn atomic_place_verify(&self, value_type: Option<Type>) -> Result<Type, VerifyError> {
        let rule = "an atomic is an integer or a ptr, a compare_exchange's type word its tuple with a b1";
        let value_type = value_type.ok_or_else(|| self.error(rule))?;
        let place = self.instruction.operands[0];
        if !self.place_has_room(self.place_type(place)?, value_type) {
            return Err(self.error("an atomic at an aggregate's value fits the layout's size and alignment"));
        }
        Ok(value_type)
    }

    fn atomic_value_verify(&self, value: u32, value_type: Type) -> Result<(), VerifyError> {
        if self.operand_type(value)? != value_type {
            return self.fail("an atomic's values have its type");
        }
        Ok(())
    }

    /// Checks that `word` is an ordering and one the row's access can take, R-333.
    fn ordering_verify(&self, word: u32, can_take: impl Fn(MemoryOrdering) -> bool) -> Result<(), VerifyError> {
        if !MemoryOrdering::from_word(word).is_some_and(can_take) {
            return self.fail("an ordering is one its access can take, R-333");
        }
        Ok(())
    }

    fn fence_verify(&self) -> Result<(), VerifyError> {
        let [ordering, unused] = self.instruction.operands;
        let is_ordering = MemoryOrdering::from_word(ordering).is_some();
        if !is_ordering || !self.instruction.type_word.is_void() || unused != Value::NONE.0 {
            return self.fail("a fence is an ordering and gives no value");
        }
        Ok(())
    }

    fn yield_verify(&self) -> Result<(), VerifyError> {
        if !self.instruction.type_word.is_void() || self.instruction.operands[1] != Value::NONE.0 {
            return self.fail("a yield is a site's number and gives no value");
        }
        Ok(())
    }

    fn check_verify(&self) -> Result<(), VerifyError> {
        self.trap_record_verify()?;
        if self.operand_class(self.instruction.operands[0])? != Class::B1 {
            return self.fail("a check's condition is a b1");
        }
        Ok(())
    }

    fn trap_verify(&self) -> Result<(), VerifyError> {
        self.trap_record_verify()?;
        if self.instruction.operands[0] != Value::NONE.0 {
            return self.fail("a trap takes no condition");
        }
        Ok(())
    }

    /// What a `check` and a `trap` share: a kind, a message that is text, and no value.
    fn trap_record_verify(&self) -> Result<(), VerifyError> {
        let Some((_, message)) = self.function.trap(self.instruction) else {
            return self.fail("the record names a trap kind");
        };
        let symbols = &self.verifier.module.symbols;
        let is_text = |message| symbols.get(message).is_some_and(|symbol| symbol.kind == SymbolKind::Text);
        if !message.is_none_or(is_text) {
            return self.fail("a trap's message is a text symbol");
        }
        if !self.instruction.type_word.is_void() {
            return self.fail("a trap gives no value");
        }
        Ok(())
    }

    fn branch_verify(&self) -> Result<(), VerifyError> {
        if self.operand_class(self.instruction.operands[0])? != Class::B1 {
            return self.fail("a branch's condition is a b1");
        }
        self.edges_verify()
    }

    fn switch_verify(&self) -> Result<(), VerifyError> {
        let scrutinee = self.operand_class(self.instruction.operands[0])?;
        if !scrutinee.is_integer() && scrutinee != Class::B8 {
            return self.fail("a switch is over an integer or a b8");
        }
        let Some(cases) = self.function.switch_cases(self.instruction.operands[1]) else {
            return self.fail("no cases");
        };
        let bits = scrutinee.bits();
        let set_bits = cases.iter().fold(0, |set_bits, case| set_bits | value_of_words(&case[..4]));
        let fits = bits == 128 || set_bits >> bits == 0;
        if !fits || has_repeated_value(cases) {
            return self.fail("each case is another value of the scrutinee's bits");
        }
        self.edges_verify()
    }

    /// The edges of a terminator: each enters a block other than the entry and passes values of its arguments' types.
    fn edges_verify(&self) -> Result<(), VerifyError> {
        if !self.instruction.type_word.is_void() {
            return self.fail("a jump, a branch or a switch gives no value");
        }
        // A record outside `extra` is refused ahead of what any edge breaks.
        let Some(edge_count) = self.function.edge_count(self.instruction) else {
            return self.fail("the edges' record lies outside extra");
        };
        for edge in (0..edge_count).filter_map(|index| self.function.edge_at(self.instruction, index)) {
            let Some(target) = self.function.blocks.get(edge.block as usize).filter(|_| edge.block != 0) else {
                return self.fail("an edge enters a block other than the entry");
            };
            self.cleanup_edge_verify(target)?;
            if edge.arguments.len() != target.argument_count as usize {
                return self.fail("an edge passes one value for each argument of its block");
            }
            for (position, argument) in edge.arguments.iter().enumerate() {
                let argument_type = Type(self.function.extra[target.arguments_start as usize + position]);
                if self.operand_type(*argument)? != argument_type {
                    return self.fail("an edge passes values of its block's argument types");
                }
            }
        }
        Ok(())
    }

    /// An edge keeps its block's cleanup scope, enters one begun in it, or leaves it by a cleanup edge, R-056, R-347.
    fn cleanup_edge_verify(&self, target: &Block) -> Result<(), VerifyError> {
        let left_scope = self.function.blocks[self.block as usize].cleanup_scope;
        if target.cleanup_of != CLEANUP_NONE {
            if target.cleanup_of != left_scope {
                return self.fail("a cleanup edge leaves the scope whose deferred code it enters");
            }
            return Ok(());
        }
        let is_begun = self.function.cleanup_scopes.get(target.cleanup_scope as usize) == Some(&left_scope);
        if target.cleanup_scope != left_scope && !is_begun {
            return self.fail("an exit of a scope holding a `defer` takes its cleanup edge");
        }
        Ok(())
    }

    /// A `return` or `tail_call` leaves every scope, so each `defer` has run by a cleanup edge before it.
    fn no_cleanup_scope_verify(&self) -> Result<(), VerifyError> {
        if self.function.blocks[self.block as usize].cleanup_scope != CLEANUP_NONE {
            return self.fail("an exit of a scope holding a `defer` takes its cleanup edge");
        }
        Ok(())
    }

    fn return_verify(&self) -> Result<(), VerifyError> {
        let [returned, unused] = self.instruction.operands;
        self.no_cleanup_scope_verify()?;
        if !self.instruction.type_word.is_void() {
            return self.fail("a return gives no value");
        }
        if unused != Value::NONE.0 {
            return self.fail("a return takes one operand");
        }
        let returned_type = if returned == Value::NONE.0 { Type::VOID } else { self.operand_type(returned)? };
        if returned_type != self.function.result {
            return self.fail("the returned value has the function's result type");
        }
        Ok(())
    }

    /// A `call`: its callee's definition has its signature, or, of a callee no function defines, every other call has.
    fn call_verify(&self, signatures: &mut Signatures<'module>) -> Result<(), VerifyError> {
        let module = self.verifier.module;
        let callee = module.symbols.get(SymbolIndex(self.instruction.operands[0]));
        let Some(callee) = callee.filter(|symbol| symbol.kind == SymbolKind::Function) else {
            return self.fail("the callee is a nya function's symbol");
        };
        let result = self.call_result_type()?;
        let parameters = self.call_argument_types()?;
        let name = module.symbols.symbol_bytes(callee);
        if name == YIELD_SYMBOL.as_bytes() {
            return self.fail("a `yield` alone calls the scheduler, R-350");
        }
        let signature = Signature { parameters, result };
        if let Some(function_index) = self.verifier.defined.get(name) {
            if module.functions[*function_index as usize].takes_environment {
                return self.fail("a `call_value` alone passes a closure's code its environment, R-053");
            }
            if self.verifier.defined_signature(*function_index).as_ref() != Some(&signature) {
                return self
                    .fail("the call's arguments and result match the callee's definition, an aggregate by layout");
            }
            return Ok(());
        }
        let earlier = signatures.entry(name).or_insert_with(|| signature.clone());
        if *earlier != signature {
            return self.fail("every call of an undefined callee has one signature");
        }
        Ok(())
    }

    /// A `tail_call`: a call whose callee takes and gives what its caller does, R-390, so each aggregate passed has the
    /// size of the parameter whose bytes it is written over.
    fn tail_call_verify(&self, signatures: &mut Signatures<'module>) -> Result<(), VerifyError> {
        self.no_cleanup_scope_verify()?;
        self.call_verify(signatures)?;
        if self.function.takes_environment {
            return self.fail("a closure's code, called with an environment, ends in no tail call");
        }
        let passed = self.call_argument_types()?.into_iter().map(Some);
        let layouts = self.verifier.layouts;
        let parameters =
            self.function.parameters().iter().map(|word| FunctionVerifier::call_type(layouts, Type(*word)));
        if !passed.eq(parameters) || self.instruction.type_word != self.function.result {
            return self.fail("a tail call's callee has its caller's parameters and result, R-390");
        }
        Ok(())
    }

    fn call_value_verify(&self) -> Result<(), VerifyError> {
        let [callee, list] = self.instruction.operands;
        if self.operand_class(callee)? != Class::Pointer {
            return self.fail("the callee is a function value's code, a ptr");
        }
        let Some(environment) = self.function.list(list).and_then(<[u32]>::first) else {
            return self.fail("a function value has an environment");
        };
        if self.operand_class(*environment)? != Class::Pointer {
            return self.fail("the environment is a ptr");
        }
        self.call_result_type()?;
        self.call_argument_types()?;
        Ok(())
    }

    /// The type a nya call's result crosses as.
    fn call_result_type(&self) -> Result<CallType, VerifyError> {
        let result = FunctionVerifier::result_type(self.verifier.layouts, self.instruction.type_word);
        result.ok_or_else(|| self.error("a call returns void, a scalar or vector other than b1, or an aggregate"))
    }

    /// The types a nya call's arguments cross as.
    fn call_argument_types(&self) -> Result<Vec<CallType>, VerifyError> {
        let arguments = self.function.list(self.instruction.operands[1]);
        let arguments = arguments.ok_or_else(|| self.error("no argument list"))?;
        let mut types = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let call_type = FunctionVerifier::call_type(self.verifier.layouts, self.operand_type(*argument)?);
            let rule = "an argument is a scalar or vector other than b1, or an aggregate";
            types.push(call_type.ok_or_else(|| self.error(rule))?);
        }
        Ok(types)
    }

    /// A `call_c` or `call_c_variadic`: a callee C gave, values C takes, and after a variadic function's own parameters
    /// what C promotes to.
    fn call_c_verify(&self) -> Result<(), VerifyError> {
        if self.operand_class(self.instruction.operands[0])? != Class::Pointer {
            return self.fail("the callee is a c_fn value, a ptr");
        }
        let result = self.instruction.type_word;
        if !result.is_void() && !self.verifier.is_passable_to_c(result) {
            return self.fail("a C call returns void, a scalar other than b1, a vector of numbers or an aggregate");
        }
        let Some(call) = self.function.c_call(self.instruction) else { return self.fail("no argument list") };
        let own_count = call.fixed.map_or(call.arguments.len(), |fixed| fixed as usize);
        if own_count > call.arguments.len() {
            return self.fail("a variadic C call passes an argument for each fixed parameter");
        }
        for (position, argument) in call.arguments.iter().enumerate() {
            let argument_type = self.operand_type(*argument)?;
            if !self.verifier.is_passable_to_c(argument_type) {
                return self.fail("a C argument is a scalar other than b1, a vector of numbers or an aggregate");
            }
            let is_variadic = position >= own_count;
            if is_variadic && argument_type.as_class().is_some_and(is_c_promoted) {
                return self.fail("an argument after a variadic C function's own is promoted as C promotes, R-303");
            }
        }
        Ok(())
    }
}

/// Whether two cases of a `switch` hold one value. The lowering writes most in ascending order.
fn has_repeated_value(cases: &[[u32; CASE_WORDS]]) -> bool {
    let value_of = |case: &[u32; CASE_WORDS]| value_of_words(&case[..4]);
    if cases.is_sorted_by(|before, after| value_of(before) < value_of(after)) {
        return false;
    }
    let mut values: Vec<u128> = cases.iter().map(value_of).collect();
    values.sort_unstable();
    values.windows(2).any(|pair| pair[0] == pair[1])
}

/// Whether an atomic row takes the class, R-202.
fn is_atomic(class: Class) -> bool {
    class.is_integer() || class == Class::Pointer
}

/// Whether a field may state its own alignment: it has none, or one its offset keeps and its layout covers.
fn is_own_align(field: &Field, layout_align: u32) -> bool {
    if field.align == 0 {
        return true;
    }
    field.align.is_power_of_two() && field.offset.is_multiple_of(field.align.into()) && field.align <= layout_align
}

/// Whether C promotes an argument of `class` after a variadic function's own. It leaves `_Float16` as it is.
fn is_c_promoted(class: Class) -> bool {
    class == Class::F32 || (class.bits() < 32 && class != Class::F16)
}

// ------------------------------------------------------------------------------------------------------------- hash

/// A function's IR hash, the key R-017 caches its machine code by: equal in every process, since it reads no id
/// value and no index of the module's symbol table, of `extra` or of the function's layouts.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct IrHash(pub u128);

/// What a stream of bytes is written to.
trait Sink {
    fn put(&mut self, bytes: &[u8]);
}

impl Sink for Xxh3 {
    fn put(&mut self, bytes: &[u8]) {
        self.update(bytes);
    }
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// One operand of an instruction by its meaning, which the hash and the dump both read, so neither can leave out what
/// the other has.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Operand<'function> {
    Value(Value),
    /// A field's index or a schedule point's site.
    Number(u32),
    Callee(SymbolIndex),
    /// The values a call passes.
    Arguments(&'function [u32]),
    Constant(Constant<'function>),
    /// The ranges of a `validated` load, none for a plain one.
    Ranges(Vec<(u128, u128)>),
    Ordering(u32),
    Operation(u32),
    Trap(TrapKind, Option<SymbolIndex>),
    /// An edge and the value a `switch` takes it for, `None` for its default, which stands last.
    Edge(Option<u128>, Edge<'function>),
    /// What a record outside `extra` holds, in IR the verifier rejects.
    Invalid,
}

/// The layouts a function's types reach, numbered by their first use, one number for equal contents.
struct UsedLayouts {
    /// Each layout's number, `u32::MAX` for one no type reaches.
    numbers: Vec<u32>,
    /// The layout of each number, after those its fields hold.
    order: Vec<u32>,
}

impl UsedLayouts {
    fn number(&self, value_type: Type) -> Option<u32> {
        let number = self.numbers.get(value_type.as_layout()? as usize)?;
        (*number != u32::MAX).then_some(*number)
    }
}

/// The word of a type, a symbol or an argument that names nothing, in IR the verifier rejects.
const WORD_INVALID: u32 = u32::MAX - 1;

/// Set in the first word of a stream that holds a pointer's size: every other stream begins with its count of layouts,
/// which is smaller.
pub const POINTER_BYTES_MARK: u32 = 1 << 31;

impl IrFunction {
    /// The xxh3-128 of `stream`; meant for a function `module_verify` accepted, and total over any other.
    pub fn hash(&self, symbols: &Symbols) -> IrHash {
        let mut state = Xxh3::new();
        self.stream_write(symbols, &mut state);
        IrHash(state.digest128())
    }

    /// The bytes the hash reads, which name the function and no other: a pointer's size where it is not the usual,
    /// every list follows its length, every operand is written by its meaning, a block argument as its block and
    /// position, a symbol as its kind and bytes and a layout as its contents, and a layout no type reaches is left out.
    pub fn stream(&self, symbols: &Symbols) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.stream_write(symbols, &mut bytes);
        bytes
    }

    fn stream_write(&self, symbols: &Symbols, sink: &mut impl Sink) {
        let layouts = self.layouts_used();
        let mut writer = StreamWriter { function: self, symbols, layouts, sink };
        if u32::from(self.pointer_bytes) != POINTER_BYTES_USUAL {
            writer.word(POINTER_BYTES_MARK | u32::from(self.pointer_bytes));
        }
        writer.layouts_write();
        writer.symbol(self.symbol);
        writer.type_word(self.result);
        writer.word(u32::from(self.c_symbol.is_some()));
        self.c_symbol.into_iter().for_each(|symbol| writer.symbol(symbol));
        writer.word(u32::from(self.takes_environment));
        writer.word(self.cleanup_scopes.len() as u32);
        self.cleanup_scopes.iter().for_each(|parent| writer.word(*parent));
        writer.word(u32::try_from(self.lifetimes().len()).expect("a function has fewer than 2^32 lifetimes"));
        for lifetime in self.lifetimes() {
            writer.word(lifetime.instruction);
            writer.word(lifetime.end);
        }
        writer.word(self.blocks.len() as u32);
        for block in &self.blocks {
            writer.word(block.argument_count);
            self.block_types(block).for_each(|argument| writer.type_word(argument));
            writer.word(block.cleanup_scope);
            writer.word(block.cleanup_of);
            writer.word(block.instruction_count);
        }
        writer.word(self.instructions.len() as u32);
        let mut sites = self.sites.iter().peekable();
        for (index, instruction) in self.instructions.iter().enumerate() {
            writer.word(instruction.opcode as u32);
            writer.type_word(instruction.type_word);
            self.operands_visit(instruction, |operand| writer.operand(operand));
            let site = sites.next_if(|site| site.instruction as usize <= index);
            writer.word(site.map_or(SITE_NONE, |site| site.offset));
        }
    }

    /// The instructions, in order, whose aggregate a call passes without a copy: one that lies in a slot of its own, a
    /// `load`'s or a call's result, and that no operand of the function names but one argument of a later call of its
    /// own block. The callee may write those bytes, R-390, which the block fills again before it calls again.
    pub fn aggregates_passed_without_copy(&self) -> Vec<u32> {
        let mut candidates = Vec::new();
        for block in &self.blocks {
            let range = block.instructions_start..block.instructions_start + block.instruction_count;
            for call in range.clone().filter_map(|index| self.instruction(index)) {
                if !matches!(call.opcode, Opcode::Call | Opcode::CallValue) {
                    continue;
                }
                let arguments = self.list(call.operands[1]).unwrap_or_default();
                for index in arguments.iter().filter_map(|argument| Value(*argument).as_instruction()) {
                    let is_owner = self.instruction(index).is_some_and(|owner| {
                        matches!(owner.opcode, Opcode::Load | Opcode::Call | Opcode::CallValue)
                            && owner.type_word.as_layout().is_some()
                    });
                    if is_owner && range.contains(&index) {
                        candidates.push(index);
                    }
                }
            }
        }
        if candidates.is_empty() {
            return candidates;
        }
        let mut uses = vec![0u32; self.instructions.len()];
        let mut count = |values: &[u32]| {
            for index in values.iter().filter_map(|value| Value(*value).as_instruction()) {
                if let Some(uses) = uses.get_mut(index as usize) {
                    *uses += 1;
                }
            }
        };
        for instruction in &self.instructions {
            self.operands_visit(instruction, |operand| match operand {
                Operand::Value(value) => count(&[value.0]),
                Operand::Arguments(values) => count(values),
                Operand::Edge(_, edge) => count(edge.arguments),
                _ => {}
            });
        }
        candidates.retain(|index| uses[*index as usize] == 1);
        candidates.sort_unstable();
        candidates
    }

    /// The types of a block's arguments, none when they lie outside `extra`.
    fn block_types(&self, block: &Block) -> impl Iterator<Item = Type> + '_ {
        let words = self.words(block.arguments_start, block.argument_count as usize).unwrap_or_default();
        words.iter().map(|word| Type(*word))
    }

    /// A block argument's block and its position there.
    fn argument_place(&self, value: Value) -> Option<(u32, u32)> {
        let argument = value.as_argument()?;
        let block = self.argument_block(argument)?;
        Some((block, argument - self.blocks[block as usize].arguments_start))
    }

    /// Gives `visit` each operand the instruction's row in `opcode.rs` states, in one order for the hash and the dump.
    fn operands_visit<'function>(
        &'function self,
        instruction: &Instruction,
        mut visit: impl FnMut(Operand<'function>),
    ) {
        let [first, second] = instruction.operands;
        let value = |word: u32| Operand::Value(Value(word));
        let arguments = |list: u32| self.list(list).map_or(Operand::Invalid, Operand::Arguments);
        match instruction.opcode {
            Opcode::Const => visit(self.constant(first).map_or(Operand::Invalid, Operand::Constant)),
            Opcode::Add
            | Opcode::Subtract
            | Opcode::Multiply
            | Opcode::AddWrap
            | Opcode::SubtractWrap
            | Opcode::MultiplyWrap
            | Opcode::AddOverflow
            | Opcode::SubtractOverflow
            | Opcode::MultiplyOverflow
            | Opcode::Divide
            | Opcode::Remainder
            | Opcode::DivideWrap
            | Opcode::RemainderWrap
            | Opcode::ShiftLeft
            | Opcode::ShiftRight
            | Opcode::BitAnd
            | Opcode::BitOr
            | Opcode::BitXor
            | Opcode::Equal
            | Opcode::NotEqual
            | Opcode::CompareLess
            | Opcode::CompareLessEqual
            | Opcode::CompareGreater
            | Opcode::CompareGreaterEqual
            | Opcode::FloatAdd
            | Opcode::FloatSubtract
            | Opcode::FloatMultiply
            | Opcode::FloatDivide
            | Opcode::Element
            | Opcode::Store
            | Opcode::Copy => [first, second].map(value).into_iter().for_each(visit),
            Opcode::BitNot
            | Opcode::ReduceAnd
            | Opcode::ReduceOr
            | Opcode::FloatNegate
            | Opcode::Convert
            | Opcode::ConvertWrap
            | Opcode::ConvertRound
            | Opcode::ConvertTruncate
            | Opcode::ConvertSaturate
            | Opcode::Bitcast
            | Opcode::Return => visit(value(first)),
            Opcode::Field => [value(first), Operand::Number(second)].into_iter().for_each(visit),
            Opcode::Local | Opcode::Context | Opcode::Asm => {}
            Opcode::Load => {
                visit(value(first));
                visit(self.valid_ranges(instruction).map_or(Operand::Invalid, Operand::Ranges));
            }
            Opcode::Fence => visit(Operand::Ordering(first)),
            Opcode::AtomicLoad => [value(first), Operand::Ordering(second)].into_iter().for_each(visit),
            Opcode::AtomicStore
            | Opcode::AtomicRmw
            | Opcode::CompareExchange
            | Opcode::CompareExchangeWeak
            | Opcode::FloatMultiplyAdd => {
                visit(value(first));
                match (instruction.opcode, self.record(instruction).unwrap_or_default()) {
                    (Opcode::FloatMultiplyAdd, [right, addend]) => {
                        [*right, *addend].map(value).into_iter().for_each(visit);
                    }
                    (_, [stored, order]) => {
                        [value(*stored), Operand::Ordering(*order)].into_iter().for_each(visit);
                    }
                    (_, [operation, operand, order]) => {
                        let operands = [Operand::Operation(*operation), value(*operand), Operand::Ordering(*order)];
                        operands.into_iter().for_each(visit);
                    }
                    (_, [expected, desired, success, failure]) => {
                        [*expected, *desired].map(value).into_iter().for_each(&mut visit);
                        [*success, *failure].map(Operand::Ordering).into_iter().for_each(visit);
                    }
                    _ => visit(Operand::Invalid),
                }
            }
            Opcode::Call | Opcode::TailCall => {
                [Operand::Callee(SymbolIndex(first)), arguments(second)].into_iter().for_each(visit);
            }
            Opcode::CallValue | Opcode::CallC => [value(first), arguments(second)].into_iter().for_each(visit),
            Opcode::CallCVariadic => match self.words(second, 1) {
                Some(fixed) => {
                    [value(first), Operand::Number(fixed[0]), arguments(second + 1)].into_iter().for_each(visit);
                }
                None => visit(Operand::Invalid),
            },
            Opcode::Yield => visit(Operand::Number(first)),
            Opcode::Check | Opcode::Trap => {
                if instruction.opcode == Opcode::Check {
                    visit(value(first));
                }
                visit(self.trap(instruction).map_or(Operand::Invalid, |(kind, message)| Operand::Trap(kind, message)));
            }
            Opcode::Jump | Opcode::Branch | Opcode::Switch => {
                if instruction.opcode != Opcode::Jump {
                    visit(value(first));
                }
                let Some(edge_count) = self.edge_count(instruction) else { return visit(Operand::Invalid) };
                let is_switch = instruction.opcode == Opcode::Switch;
                for index in u32::from(is_switch)..edge_count {
                    let value = is_switch.then(|| self.case_value(second, index - 1)).flatten();
                    visit(self.edge_at(instruction, index).map_or(Operand::Invalid, |edge| Operand::Edge(value, edge)));
                }
                if is_switch {
                    visit(self.edge_at(instruction, 0).map_or(Operand::Invalid, |edge| Operand::Edge(None, edge)));
                }
            }
        }
    }

    /// The value of the case at `index` of a `switch`'s record.
    fn case_value(&self, record: u32, index: u32) -> Option<u128> {
        self.switch_cases(record)?.get(index as usize).map(|case| value_of_words(&case[..4]))
    }

    fn layouts_used(&self) -> UsedLayouts {
        let hashes = self.layout_hashes();
        let mut used = UsedLayouts { numbers: vec![u32::MAX; self.layouts.len()], order: Vec::new() };
        let mut by_contents: BTreeMap<u128, u32> = BTreeMap::new();
        // Each layout being numbered and its next field: the layouts its fields hold come first.
        let mut open: Vec<(u32, u32)> = Vec::new();
        let mut reach = |value_type: Type| {
            // Most types are a scalar's or a layout numbered before.
            let is_new = |index: &u32| used.numbers.get(*index as usize) == Some(&u32::MAX);
            let Some(index) = value_type.as_layout().filter(is_new) else { return };
            open.push((index, 0));
            while let Some((index, next)) = open.last().copied() {
                let layout = self.layouts.get(index as usize);
                let Some(layout) = layout.filter(|_| used.numbers[index as usize] == u32::MAX) else {
                    open.pop();
                    continue;
                };
                if let Some(field) = self.field(layout, next) {
                    // A layout holds earlier ones alone; one that does not is written as invalid.
                    let held = field.field_type.as_layout().filter(|held| *held < index);
                    if let Some(top) = open.last_mut() {
                        top.1 += 1;
                    }
                    open.extend(held.map(|held| (held, 0)));
                    continue;
                }
                let new = used.order.len() as u32;
                let number = *by_contents.entry(hashes[index as usize]).or_insert(new);
                if number == new {
                    used.order.push(index);
                }
                used.numbers[index as usize] = number;
                open.pop();
            }
        };
        reach(self.result);
        self.blocks.iter().flat_map(|block| self.block_types(block)).for_each(&mut reach);
        self.instructions.iter().for_each(|instruction| reach(instruction.type_word));
        used
    }

    /// Each layout's contents hashed once in index order, a nested layout by its earlier hash, so a type word hashes
    /// in constant time and a field naming its own or a later layout hashes as no layout.
    fn layout_hashes(&self) -> Vec<u128> {
        let mut hashes: Vec<u128> = Vec::with_capacity(self.layouts.len());
        for layout in &self.layouts {
            let mut state = Xxh3::new();
            state.update(&layout.size.to_le_bytes());
            state.update(&layout.align.to_le_bytes());
            state.update(&layout.field_count.to_le_bytes());
            state.update(&u32::from(layout.is_union).to_le_bytes());
            for index in 0..layout.field_count {
                let Some(field) = self.field(layout, index) else {
                    // A corrupt count of fields may be any `u32`; none after the first missing one says more.
                    state.update(&u32::MAX.to_le_bytes());
                    break;
                };
                state.update(&field.offset.to_le_bytes());
                state.update(&field.align.to_le_bytes());
                match (field.field_type.as_lanes(), field.field_type.as_layout()) {
                    (Some(_), _) => state.update(&field.field_type.0.to_le_bytes()),
                    (None, Some(nested)) if (nested as usize) < hashes.len() => {
                        state.update(&Type::LAYOUT.to_le_bytes());
                        state.update(&hashes[nested as usize].to_le_bytes());
                    }
                    (None, _) => state.update(&u32::MAX.to_le_bytes()),
                }
            }
            hashes.push(state.digest128());
        }
        hashes
    }
}

/// Writes a function's IR to the hash or to bytes: every run of variable length after its count, so no two functions
/// write one byte sequence.
struct StreamWriter<'function, S> {
    function: &'function IrFunction,
    symbols: &'function Symbols,
    layouts: UsedLayouts,
    sink: &'function mut S,
}

impl<S: Sink> StreamWriter<'_, S> {
    fn word(&mut self, word: u32) {
        self.sink.put(&word.to_le_bytes());
    }

    fn wide(&mut self, value: u128) {
        self.sink.put(&value.to_le_bytes());
    }

    fn layouts_write(&mut self) {
        self.word(self.layouts.order.len() as u32);
        for position in 0..self.layouts.order.len() {
            let layout = self.function.layouts[self.layouts.order[position] as usize];
            self.sink.put(&layout.size.to_le_bytes());
            self.word(layout.align);
            self.word(layout.field_count);
            self.word(u32::from(layout.is_union));
            for index in 0..layout.field_count {
                let Some(field) = self.function.field(&layout, index) else {
                    self.word(WORD_INVALID);
                    break;
                };
                self.sink.put(&field.offset.to_le_bytes());
                self.type_word(field.field_type);
                self.word(field.align);
            }
        }
    }

    fn symbol(&mut self, index: SymbolIndex) {
        let Some((kind, identity)) = self.symbols.symbol_identity(index) else { return self.word(WORD_INVALID) };
        self.word(kind as u32);
        self.word(identity.len() as u32);
        self.sink.put(identity);
    }

    fn type_word(&mut self, value_type: Type) {
        let word = match value_type.as_lanes() {
            Some(_) => value_type.0,
            None => self.layouts.number(value_type).map_or(WORD_INVALID, |number| Type::layout(number).0),
        };
        self.word(word);
    }

    fn value(&mut self, value: u32) {
        match self.function.argument_place(Value(value)) {
            Some((block, position)) => {
                self.word(block | Value::ARGUMENT);
                self.word(position);
            }
            None if Value(value).as_argument().is_some() => self.word(WORD_INVALID),
            None => self.word(value),
        }
    }

    fn values(&mut self, values: &[u32]) {
        self.word(values.len() as u32);
        values.iter().for_each(|value| self.value(*value));
    }

    fn operand(&mut self, operand: Operand<'_>) {
        match operand {
            Operand::Value(value) => self.value(value.0),
            Operand::Number(word) | Operand::Ordering(word) | Operand::Operation(word) => self.word(word),
            Operand::Callee(symbol) => self.symbol(symbol),
            Operand::Arguments(values) => self.values(values),
            Operand::Constant(constant) => {
                self.word(constant.byte_count);
                for (bytes, used) in constant.chunks() {
                    self.sink.put(&bytes[..used]);
                }
                self.word(constant.relocations.len() as u32);
                for (offset, symbol) in constant.relocation_pairs() {
                    self.word(offset);
                    self.symbol(symbol);
                }
            }
            Operand::Ranges(ranges) => {
                self.word(ranges.len() as u32);
                for (low, high) in ranges {
                    self.wide(low);
                    self.wide(high);
                }
            }
            Operand::Trap(kind, message) => {
                self.word(kind as u32);
                self.word(u32::from(message.is_some()));
                message.into_iter().for_each(|message| self.symbol(message));
            }
            Operand::Edge(value, edge) => {
                self.word(u32::from(value.is_some()));
                value.into_iter().for_each(|value| self.wide(value));
                self.word(edge.block);
                self.values(edge.arguments);
            }
            Operand::Invalid => self.word(WORD_INVALID),
        }
    }
}

// ------------------------------------------------------------------------------------------------------------- dump

/// Where an instruction's trap is reported, R-121: the file and its line and byte column there, from 1.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SiteItem {
    pub path: String,
    pub line: u32,
    pub column: u32,
}

/// One instruction as `-compiler_dump codegen` shows it, R-378, R-336.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InstructionItem {
    pub function: String,
    /// The block the instruction is in.
    pub block: u32,
    pub index: u32,
    pub opcode: Opcode,
    /// The instruction as one line of text, `%3 = call_c s64 %2(%0, %1)`.
    pub text: String,
    /// What stands before the instruction: its block's arguments and cleanup scope at a block's first, and before the
    /// function's first its parameters, result, a pointer's size where it is not the usual, layouts and cleanup scopes;
    /// empty for any other.
    pub header: String,
    /// The offset of its trap site in the function's declaration.
    pub offset: Option<u32>,
    /// Its trap site, once `IrFunction::sites_place` placed it.
    pub site: Option<SiteItem>,
}

impl InstructionItem {
    /// The fields of the item's `dump` event.
    pub fn fields(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::Map::new();
        fields.insert("function".to_owned(), self.function.clone().into());
        fields.insert("block".to_owned(), self.block.into());
        fields.insert("index".to_owned(), self.index.into());
        fields.insert("opcode".to_owned(), self.opcode.name().into());
        fields.insert("text".to_owned(), self.text.clone().into());
        if !self.header.is_empty() {
            fields.insert("header".to_owned(), self.header.clone().into());
        }
        if let Some(offset) = self.offset {
            fields.insert("offset".to_owned(), offset.into());
        }
        if let Some(site) = &self.site {
            fields.insert("path".to_owned(), site.path.clone().into());
            fields.insert("line".to_owned(), site.line.into());
            fields.insert("column".to_owned(), site.column.into());
        }
        fields
    }

    /// The item as text, its trap site's offset behind the instruction and the site's place at the line's end.
    pub fn line(&self) -> String {
        let site = self.site.as_ref().map(|site| format!(" at {}:{}:{}", site.path, site.line, site.column));
        let offset = self.offset.map(|offset| format!(" +{offset}")).unwrap_or_default();
        let header: String = self.header.lines().map(|line| format!("{} {line}\n", self.function)).collect();
        format!("{header}{} {}{offset}{}", self.function, self.text, site.unwrap_or_default())
    }
}

impl Module {
    /// One item per instruction, functions in order.
    pub fn items(&self) -> Vec<InstructionItem> {
        let mut items = Vec::new();
        for function in &self.functions {
            let name = self.symbols.text(function.symbol);
            let dumper = Dumper { function, symbols: &self.symbols, layouts: function.layouts_used() };
            for (index, instruction) in function.instructions.iter().enumerate() {
                let begun = function.blocks.partition_point(|block| block.instructions_start <= index as u32);
                let block = begun.saturating_sub(1) as u32;
                items.push(InstructionItem {
                    function: name.clone(),
                    block,
                    index: index as u32,
                    opcode: instruction.opcode,
                    text: dumper.instruction(index as u32),
                    header: dumper.header(block, index as u32),
                    offset: function.site(index as u32).map(|site| site.offset),
                    site: function.path.zip(function.site(index as u32)).map(|(path, site)| SiteItem {
                        path: self.symbols.text(path),
                        line: site.line,
                        column: site.column,
                    }),
                });
            }
        }
        items
    }

    /// One line for each constant the module defines: its symbol and its data.
    pub fn constant_items(&self) -> Vec<ConstantItem> {
        let item = |constant: &ConstantDefinition| ConstantItem {
            constant: self.symbols.text(constant.name),
            text: self.symbols.text(constant.data),
        };
        self.symbols.constants.iter().map(item).collect()
    }
}

/// A constant that a module defines as `-compiler_dump codegen` shows it, R-378, R-336: its symbol, and its alignment,
/// its bytes and what its addresses name, `Symbols::text`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ConstantItem {
    pub constant: String,
    pub text: String,
}

const _: () = assert!(size_of::<ConstantItem>() == 48);

impl ConstantItem {
    /// The fields of the item's `dump` event.
    pub fn fields(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::Map::new();
        fields.insert("constant".to_owned(), self.constant.clone().into());
        fields.insert("text".to_owned(), self.text.clone().into());
        fields
    }

    pub fn line(&self) -> String {
        format!("{} = {}", self.constant, self.text)
    }
}

impl IrFunction {
    /// The instruction as one line: its value, opcode, type word and operands.
    pub fn instruction_text(&self, index: u32, symbols: &Symbols) -> String {
        Dumper { function: self, symbols, layouts: self.layouts_used() }.instruction(index)
    }
}

/// Writes a function's dump, which names the function as its hash does: two different functions never dump alike.
struct Dumper<'function> {
    function: &'function IrFunction,
    symbols: &'function Symbols,
    layouts: UsedLayouts,
}

impl Dumper<'_> {
    fn type_text(&self, value_type: Type) -> String {
        match (value_type.as_lanes(), self.layouts.number(value_type)) {
            (Some((class, 1)), _) => class.name().to_owned(),
            (Some((lane, lanes)), _) => format!("{}x{lanes}", lane.name()),
            (None, Some(number)) => format!("layout{number}"),
            (None, None) => "invalid".to_owned(),
        }
    }

    fn types_text(&self, types: impl Iterator<Item = Type>) -> String {
        types.map(|value_type| self.type_text(value_type)).collect::<Vec<_>>().join(", ")
    }

    fn value_text(&self, value: u32) -> String {
        match self.function.argument_place(Value(value)) {
            Some((block, position)) => format!("%block{block}.{position}"),
            None if value == Value::NONE.0 => "none".to_owned(),
            None if Value(value).as_argument().is_some() => "invalid".to_owned(),
            None => format!("%{value}"),
        }
    }

    fn values_text(&self, values: &[u32]) -> String {
        values.iter().map(|value| self.value_text(*value)).collect::<Vec<_>>().join(", ")
    }

    /// A text symbol quoted, a nya function by its name, quoted after its kind where the name could read as something
    /// else, and a C function quoted after its kind.
    fn symbol_text(&self, index: SymbolIndex) -> String {
        let Some(symbol) = self.symbols.get(index) else { return "invalid".to_owned() };
        let bytes = self.symbols.symbol_bytes(symbol);
        let text = self.symbols.text(index);
        let is_plain = bytes.iter().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_'));
        match symbol.kind {
            SymbolKind::Text => format!("{text:?}"),
            SymbolKind::Function if is_plain && !bytes.is_empty() => text,
            kind => format!("{} {text:?}", kind.name()),
        }
    }

    fn operand_text(&self, operand: &Operand<'_>) -> String {
        let named = |name: Option<&'static str>| name.unwrap_or("invalid").to_owned();
        match operand {
            Operand::Value(value) => self.value_text(value.0),
            Operand::Number(number) => number.to_string(),
            Operand::Callee(symbol) => self.symbol_text(*symbol),
            Operand::Arguments(values) => format!("({})", self.values_text(values)),
            Operand::Constant(constant) => {
                let mut text = String::from("0x");
                constant.bytes().for_each(|byte| text.push_str(&format!("{byte:02x}")));
                for (offset, symbol) in constant.relocation_pairs() {
                    text.push_str(&format!(" @{offset}={}", self.symbol_text(symbol)));
                }
                text
            }
            Operand::Ranges(ranges) => {
                let ranges: Vec<String> = ranges.iter().map(|(low, high)| format!("{low}..={high}")).collect();
                format!(" in {}", ranges.join(" "))
            }
            Operand::Ordering(word) => named(MemoryOrdering::from_word(*word).map(MemoryOrdering::name)),
            Operand::Operation(word) => named(AtomicOperation::from_word(*word).map(AtomicOperation::name)),
            Operand::Trap(kind, message) => {
                let message = message.map(|message| format!(" {}", self.symbol_text(message)));
                format!("{}{}", kind.name(), message.unwrap_or_default())
            }
            Operand::Edge(value, edge) => {
                let value = value.map(|value| format!("{value}: ")).unwrap_or_default();
                format!("{value}block{}({})", edge.block, self.values_text(edge.arguments))
            }
            Operand::Invalid => "invalid".to_owned(),
        }
    }

    /// The instruction as one line, `%3 = call_c s64 %2(%0, %1)`, a `switch`'s default edge last.
    fn instruction(&self, index: u32) -> String {
        let Some(instruction) = self.function.instruction(index) else { return String::new() };
        let mut operands = String::new();
        self.function.operands_visit(instruction, |operand| {
            if matches!(&operand, Operand::Ranges(ranges) if ranges.is_empty()) {
                return;
            }
            if !operands.is_empty() && !matches!(operand, Operand::Arguments(_) | Operand::Ranges(_)) {
                operands.push_str(", ");
            }
            operands.push_str(&self.operand_text(&operand));
        });
        let result = self.function.value_type(Value(index)).map(|_| format!("%{index} = ")).unwrap_or_default();
        let (opcode, type_text) = (instruction.opcode.name(), self.type_text(instruction.type_word));
        format!("{result}{opcode} {type_text} {operands}").trim_end().to_owned()
    }

    /// What `InstructionItem::header` says of the instruction at `index` of `block`, a line each.
    fn header(&self, block: u32, index: u32) -> String {
        let function = self.function;
        let Some(begun) = function.blocks.get(block as usize).filter(|begun| begun.instructions_start == index) else {
            return String::new();
        };
        let scope_text = |scope: u32| if scope == CLEANUP_NONE { "none".to_owned() } else { format!("scope{scope}") };
        let mut lines = Vec::new();
        if index == 0 {
            let parameters = function.entry().map(|entry| self.types_text(function.block_types(entry)));
            let (name, result) = (self.symbol_text(function.symbol), self.type_text(function.result));
            let c_name = function.c_symbol.map(|symbol| format!(" by {}", self.symbol_text(symbol)));
            let parameters = parameters.unwrap_or_default();
            lines.push(format!("{name} := fn({parameters}) -> {result}{}", c_name.unwrap_or_default()));
            if u32::from(function.pointer_bytes) != POINTER_BYTES_USUAL {
                lines.push(format!("ptr: size {}", function.pointer_bytes));
            }
            for (number, layout) in self.layouts.order.iter().enumerate() {
                let layout = &function.layouts[*layout as usize];
                let fields = (0..layout.field_count).map_while(|field| function.field(layout, field));
                let fields = fields.map(|field| {
                    let align = if field.align == 0 { String::new() } else { format!(" align {}", field.align) };
                    format!("{} at {}{align}", self.type_text(field.field_type), field.offset)
                });
                let fields = fields.collect::<Vec<_>>().join(", ");
                let union = if layout.is_union { "union " } else { "" };
                lines.push(format!("layout{number}: size {}, align {}, {union}({fields})", layout.size, layout.align));
            }
            for (scope, parent) in function.cleanup_scopes.iter().enumerate() {
                lines.push(format!("scope{scope}: in {}", scope_text(*parent)));
            }
            for Lifetime { instruction, end } in function.lifetimes() {
                lines.push(format!("slot %{instruction}: ends before {end}"));
            }
        }
        let mut line = format!("block{block}({}):", self.types_text(function.block_types(begun)));
        if begun.cleanup_scope != CLEANUP_NONE {
            line.push_str(&format!(" in {}", scope_text(begun.cleanup_scope)));
        }
        if begun.cleanup_of != CLEANUP_NONE {
            line.push_str(&format!(" deferred of {}", scope_text(begun.cleanup_of)));
        }
        lines.push(line);
        lines.join("\n")
    }
}

#[cfg(test)]
mod tests {
    use harness::sim::{Random, Seed};

    use super::*;

    fn module_of(function: IrFunction, symbols: Symbols) -> Module {
        Module { name: "unit".to_owned(), symbols, functions: vec![function], entry: None }
    }

    #[test]
    fn type_word_tells_class_from_layout() {
        assert_eq!(Type::class(Class::U32).as_class(), Some(Class::U32));
        assert_eq!(Type::class(Class::U32).as_layout(), None);
        assert_eq!(Type::layout(3).as_layout(), Some(3));
        assert_eq!(Type::layout(3).as_class(), None);
        assert_eq!(Type(200).as_class(), None);
    }

    #[test]
    fn value_tells_argument_from_instruction() {
        assert_eq!(Value::argument(5).as_argument(), Some(5));
        assert_eq!(Value(5).as_instruction(), Some(5));
        assert_eq!(Value::NONE.as_argument(), None);
    }

    #[test]
    fn constant_record_round_trips_bytes_and_relocations() {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let text = symbols.add(SymbolKind::Text, b"hello");
        let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
        let layout = builder.layout_add(16, 8, &[(0, Type::class(Class::Pointer)), (8, Type::class(Class::U64))]);
        let bytes = [0, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 0, 0, 0, 0];
        builder.constant(layout, &bytes, &[(0, text)]);
        builder.return_value(None);
        let function = builder.finish();
        let constant = function.constant(function.instructions[0].operands[0]).expect("the record reads");
        assert_eq!(constant.bytes().collect::<Vec<u8>>(), bytes);
        assert_eq!(constant.relocation_pairs().collect::<Vec<_>>(), vec![(0, text)]);
        assert_eq!(constant.byte(8), Some(5));
        assert_eq!(constant.byte(16), None);
        assert_eq!(module_verify(&module_of(function, symbols)), Ok(()));
    }

    /// The verdict on a module whose symbols are a function, a block of data, the block under test and one more
    /// function.
    fn data_verified(record_of: impl Fn(&Symbols) -> Vec<u8>) -> Result<(), VerifyError> {
        let symbols_with = |record: &[u8]| {
            let mut symbols = Symbols::default();
            symbols.add(SymbolKind::Function, b"unit.f");
            let earlier = symbols.data_record(1, &[1, 2], &[]);
            symbols.add(SymbolKind::Data, &earlier);
            symbols.add(SymbolKind::Data, record);
            symbols.add(SymbolKind::Function, b"unit.g");
            symbols
        };
        // A hash reads what the targets hold, which is the same whatever stands at the index of the block itself.
        let symbols = symbols_with(&record_of(&symbols_with(b"")));
        let mut builder = FunctionBuilder::new(SymbolIndex(0), &[], Type::VOID);
        builder.return_value(None);
        module_verify(&module_of(builder.finish(), symbols))
    }

    #[test]
    fn verifier_rejects_a_block_of_data_that_breaks_a_rule() {
        let to = |offset: u32, addend: i64, target: u32| DataRelocation {
            offset,
            addend,
            symbol: Some(SymbolIndex(target)),
        };
        let refuse = |case: &str, verdict: Result<(), VerifyError>| {
            let error = verdict.expect_err(case);
            assert!(error.rule.contains("a block of data"), "{case}: {error}");
        };
        let zeros = [0; 16];
        let right = |symbols: &Symbols| symbols.data_record(8, &zeros, &[to(0, 0, 0), to(8, 1, 1)]);
        assert_eq!(data_verified(right), Ok(()));
        let hash_changed = |symbols: &Symbols| {
            let mut record = right(symbols);
            record[0] ^= 1;
            record
        };
        refuse("another hash", data_verified(hash_changed));
        refuse("a record cut short", data_verified(|symbols| right(symbols)[..20].to_vec()));
        refuse("an alignment of 3", data_verified(|symbols| symbols.data_record(3, &zeros, &[])));
        let slot_written = [0, 0, 0, 0, 0, 0, 0, 1];
        for (case, bytes, relocations) in [
            ("a later target", &zeros[..], vec![to(0, 0, 3)]),
            ("a slot that holds a number", &slot_written[..], vec![to(0, 0, 1)]),
            ("a slot past the end", &zeros[..], vec![to(12, 0, 1)]),
            ("slots that overlap", &zeros[..], vec![to(0, 0, 1), to(4, 0, 1)]),
            ("a place within a function", &zeros[..], vec![to(0, 1, 0)]),
        ] {
            refuse(case, data_verified(|symbols| symbols.data_record(8, bytes, &relocations)));
        }
    }

    #[test]
    fn verifier_rejects_use_before_definition() {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let mut builder = FunctionBuilder::new(symbol, &[], Type::class(Class::U32));
        builder.binary(Opcode::AddWrap, Type::class(Class::U32), Value(1), Value(1));
        let constant = builder.integer(Class::U32, 1);
        builder.return_value(Some(constant));
        let error = module_verify(&module_of(builder.finish(), symbols)).expect_err("a use before its definition");
        assert_eq!(error.instruction, Some((0, Opcode::AddWrap)));
    }

    #[test]
    fn verifier_requires_one_terminator_at_the_end() {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
        builder.integer(Class::U8, 1);
        let error = module_verify(&module_of(builder.finish(), symbols)).expect_err("no terminator");
        assert!(error.rule.contains("terminator"), "{error}");
    }

    /// Whether `to` is reached from the entry without entering `without`.
    fn is_reached(edges: &[[u32; 2]], to: u32, without: Option<u32>) -> bool {
        let mut reached = Vec::from_iter(Some(0).filter(|&entry| Some(entry) != without));
        let mut looked_at = 0;
        while let Some(&block) = reached.get(looked_at) {
            looked_at += 1;
            for &[from, entered] in edges {
                if from == block && Some(entered) != without && !reached.contains(&entered) {
                    reached.push(entered);
                }
            }
        }
        reached.contains(&to)
    }

    #[test]
    fn dominates_equals_the_walk_of_every_path() {
        let mut random = Random::from_seed(Seed(1));
        for _ in 0..500 {
            let count = 2 + u32::try_from(random.below(9)).expect("a few blocks");
            let mut builder = FunctionBuilder::new(SymbolIndex(0), &[], Type::VOID);
            let mut edges = Vec::new();
            for block in 0..count {
                if block > 0 {
                    builder.block_begin(&[]);
                }
                let [then, otherwise] = [0; 2].map(|_| u32::try_from(random.below(count.into())).expect("a block"));
                match random.below(5) {
                    0 => builder.return_value(None),
                    1 => {
                        builder.jump(then, &[]);
                        edges.push([block, then]);
                    }
                    2 => {
                        let scrutinee = builder.integer(Class::U32, 1);
                        let case = u32::try_from(random.below(count.into())).expect("a block");
                        builder.switch_without_arguments(scrutinee, then, &[(1, otherwise), (2, case)]);
                        edges.extend([[block, then], [block, otherwise], [block, case]]);
                    }
                    _ => {
                        let condition = builder.integer(Class::B1, 1);
                        builder.branch(condition, (then, &[]), (otherwise, &[]));
                        edges.extend([[block, then], [block, otherwise]]);
                    }
                }
            }
            let dominators = Dominators::new(&builder.finish());
            for dominator in 0..count {
                for block in 0..count {
                    let wanted = dominator == block
                        || !is_reached(&edges, block, None)
                        || !is_reached(&edges, block, Some(dominator));
                    assert_eq!(dominators.dominates(dominator, block), wanted, "{dominator} over {block} in {edges:?}");
                }
            }
        }
    }

    #[test]
    fn zero_constants_and_plain_switches_are_written_as_their_general_forms() {
        let built = |build: &dyn Fn(&mut FunctionBuilder)| {
            let mut builder = FunctionBuilder::new(SymbolIndex(0), &[Type::class(Class::U32)], Type::VOID);
            build(&mut builder);
            builder.finish()
        };
        for byte_count in 0..20u32 {
            let general = built(&|builder| {
                builder.constant(Type::VOID, &vec![0; byte_count as usize], &[]);
            });
            let zero = built(&|builder| {
                builder.constant_zero(Type::VOID, byte_count);
            });
            assert_eq!(zero, general, "{byte_count} bytes");
        }
        let general =
            built(&|builder| builder.switch(builder.parameter(0), (1, &[]), &[(7, 2, &[]), (1 << 90, 3, &[])]));
        let plain = built(&|builder| {
            builder.switch_without_arguments(builder.parameter(0), 1, &[(7, 2), (1 << 90, 3)]);
        });
        assert_eq!(plain, general);
        assert_eq!(general.edges(&general.instructions[0]).map(|edges| edges.len()), Some(3));
    }

    #[test]
    fn hash_reads_symbol_bytes_not_indices() {
        let build = |padding: usize| {
            let mut symbols = Symbols::default();
            for _ in 0..padding {
                symbols.add(SymbolKind::Text, b"unused");
            }
            let symbol = symbols.add(SymbolKind::Function, b"unit.f");
            let mut builder = FunctionBuilder::new(symbol, &[Type::class(Class::U8)], Type::class(Class::U8));
            let parameter = builder.parameter(0);
            builder.return_value(Some(parameter));
            builder.finish().hash(&symbols)
        };
        assert_eq!(build(0), build(3));
    }

    #[test]
    fn instruction_text_names_opcode_and_operands() {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let mut builder = FunctionBuilder::new(symbol, &[Type::class(Class::U8)], Type::class(Class::U8));
        let parameter = builder.parameter(0);
        let sum = builder.binary(Opcode::AddWrap, Type::class(Class::U8), parameter, parameter);
        builder.return_value(Some(sum));
        let function = builder.finish();
        assert_eq!(function.instruction_text(0, &symbols), "%0 = add_wrap u8 %block0.0, %block0.0");
        assert_eq!(function.instruction_text(1, &symbols), "return void %0");
    }
}
