//! nya IR, COMPILER_SPEC, nya IR: per function a typed SSA CFG with block arguments in flat arrays, blocks,
//! 16-byte instructions, `extra` for every variable-length operand and `layouts`, the function's own aggregate
//! layouts, and per module the symbols its functions name. An instruction's type is a machine class or a layout
//! index, never a `TypeId`, and no hash reads an id value: a symbol hashes as its kind and bytes, a layout as its
//! contents, R-017.
//!
//! A value is an instruction's index, or a block argument tagged by `Value::ARGUMENT`, the index in `extra` where the
//! argument's type sits. An aggregate's value is the address of its bytes, R-294: a `const` of a layout is read-only
//! data, `field` steps into it and `load` reads a scalar out. The entry block's arguments are the function's
//! parameters; the context pointer, R-315, is not among them, since every nya function takes it first and codegen
//! passes it, so the IR names it nowhere until P5 reads its fields.
//!
//! The verifier, R-347, checks what week 4's rows need: types, operands defined before use, each block ending in its
//! one terminator, call signatures agreeing; dominance across blocks and cleanup edges come with the opcodes that
//! make them, P1a and P3.

pub mod opcode;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use nya_native::POINTER_BYTES;
use opcode::Opcode;
use xxhash_rust::xxh3::Xxh3;

// ------------------------------------------------------------------------------------------------------------ types

/// A machine class, R-347, as week 4 needs them: `b1` and `b8`, the integers and `ptr`; floats and vectors join with
/// their opcodes.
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
        Self::Pointer,
    ];
    pub const INTEGERS: &[Class] =
        &[Self::U8, Self::U16, Self::U32, Self::U64, Self::U128, Self::S8, Self::S16, Self::S32, Self::S64, Self::S128];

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
            Self::Pointer => "ptr",
        }
    }

    /// The value's width in bits: `b1` is one bit, `void` none.
    pub fn bits(self) -> u32 {
        match self {
            Self::Void => 0,
            Self::B1 => 1,
            Self::B8 | Self::U8 | Self::S8 => 8,
            Self::U16 | Self::S16 => 16,
            Self::U32 | Self::S32 => 32,
            Self::U64 | Self::S64 | Self::Pointer => 64,
            Self::U128 | Self::S128 => 128,
        }
    }

    /// Bytes in memory, which is also the alignment: a `b1` takes a byte, R-294.
    pub fn bytes(self) -> u32 {
        self.bits().div_ceil(8)
    }

    pub fn is_integer(self) -> bool {
        Self::INTEGERS.contains(&self)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Self::S8 | Self::S16 | Self::S32 | Self::S64 | Self::S128)
    }

    pub fn is_boolean(self) -> bool {
        matches!(self, Self::B1 | Self::B8)
    }

    /// An integer, `b1` or `b8`: what `convert` takes, the booleans as unsigned.
    pub fn is_bit_pattern(self) -> bool {
        self.is_integer() || self.is_boolean()
    }

    pub fn from_index(index: u32) -> Option<Self> {
        Self::ALL.get(index as usize).copied()
    }
}

/// An instruction's type word: a `Class`, or with `Type::LAYOUT` set, an index into the function's layouts.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Type(pub u32);

impl Type {
    pub const LAYOUT: u32 = 1 << 31;
    pub const VOID: Self = Self::class(Class::Void);

    pub const fn class(class: Class) -> Self {
        Self(class as u32)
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

    pub fn is_void(self) -> bool {
        self == Self::VOID
    }
}

/// An aggregate's layout: its size, alignment and fields, each field three words of `extra`, its offset's low and
/// high halves and its type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Layout {
    pub size: u64,
    pub align: u32,
    pub fields_start: u32,
    pub field_count: u32,
}

/// The words of `extra` one field takes.
pub const FIELD_WORDS: u32 = 3;

/// A field of a layout, read out of `extra`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Field {
    pub offset: u64,
    pub field_type: Type,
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

/// A block: its arguments, a range of `extra` holding their types, and its range of instructions, the last its
/// terminator.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Block {
    pub arguments_start: u32,
    pub argument_count: u32,
    pub instructions_start: u32,
    pub instruction_count: u32,
}

/// One instruction, 16 bytes: its opcode, its type word and two operand words, read as its row in `opcode.rs` says.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Instruction {
    pub opcode: Opcode,
    pub type_word: Type,
    pub operands: [u32; 2],
}

/// A symbol's index in its module's table.
#[repr(transparent)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct SymbolIndex(pub u32);

#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub enum SymbolKind {
    /// A nya function by its stable symbol, R-025, defined in this module or another.
    Function,
    /// A C function a `@c_import` names, R-057.
    CFunction,
    /// A string literal's bytes, R-106: read-only data with a zero byte after them.
    Text,
}

impl SymbolKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Function => "function",
            Self::CFunction => "c_function",
            Self::Text => "text",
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

/// The symbols a module's functions name, their bytes in one array.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Symbols {
    pub entries: Vec<Symbol>,
    pub bytes: Vec<u8>,
}

impl Symbols {
    pub fn add(&mut self, kind: SymbolKind, bytes: &[u8]) -> SymbolIndex {
        let bytes_start = self.bytes.len() as u32;
        self.bytes.extend_from_slice(bytes);
        self.entries.push(Symbol { kind, bytes_start, bytes_end: self.bytes.len() as u32 });
        SymbolIndex(self.entries.len() as u32 - 1)
    }

    pub fn get(&self, index: SymbolIndex) -> Option<Symbol> {
        self.entries.get(index.0 as usize).copied()
    }

    pub fn symbol_bytes(&self, symbol: Symbol) -> &[u8] {
        self.bytes.get(symbol.bytes_start as usize..symbol.bytes_end as usize).unwrap_or_default()
    }

    /// The symbol's bytes as text, lossy where they are not UTF-8.
    pub fn text(&self, index: SymbolIndex) -> String {
        self.get(index)
            .map(|symbol| String::from_utf8_lossy(self.symbol_bytes(symbol)).into_owned())
            .unwrap_or_default()
    }
}

/// One function's IR.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct IrFunction {
    pub symbol: SymbolIndex,
    pub result: Type,
    pub blocks: Vec<Block>,
    pub instructions: Vec<Instruction>,
    pub extra: Vec<u32>,
    pub layouts: Vec<Layout>,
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
const _: () = assert!(size_of::<Block>() == 16);
const _: () = assert!(size_of::<Instruction>() == 16);
const _: () = assert!(size_of::<Symbol>() == 12);
const _: () = assert!(size_of::<IrFunction>() == 104);

const _: () = assert!(size_of::<CallType>() == 32);

const _: () = assert!(size_of::<InstructionItem>() == 56);

impl Module {
    /// The bytes of the symbol function `index` defines, empty for an index out of range.
    pub fn function_name(&self, index: u32) -> &[u8] {
        let symbol = self.functions.get(index as usize).and_then(|function| self.symbols.get(function.symbol));
        symbol.map(|symbol| self.symbols.symbol_bytes(symbol)).unwrap_or_default()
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
        Some(Field { offset: u64::from(words[0]) | (u64::from(words[1]) << 32), field_type: Type(words[2]) })
    }

    /// The type of a value, `None` for an instruction that gives none or an operand out of range.
    pub fn value_type(&self, value: Value) -> Option<Type> {
        if let Some(extra_index) = value.as_argument() {
            return self.extra.get(extra_index as usize).map(|word| Type(*word));
        }
        let instruction = self.instruction(value.as_instruction()?)?;
        let produced = match instruction.opcode {
            Opcode::Return => return None,
            Opcode::Field => Type::class(Class::Pointer),
            opcode if opcode.is_compare() => Type::class(Class::B1),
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

    /// A type's size and alignment in bytes.
    pub fn size_align(&self, value_type: Type) -> Option<(u64, u32)> {
        match value_type.as_class() {
            Some(Class::Void) => None,
            Some(class) => Some((u64::from(class.bytes()), class.bytes())),
            None => self.layout(value_type).map(|layout| (layout.size, layout.align)),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------- builder

/// Builds one function block by block, each instruction appended to the block begun last.
pub struct FunctionBuilder {
    function: IrFunction,
}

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
            },
        };
        builder.block_begin(parameters);
        builder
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
        });
        self.function.blocks.len() as u32 - 1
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

    /// Adds an aggregate layout of `fields`, each its offset and type.
    pub fn layout_add(&mut self, size: u64, align: u32, fields: &[(u64, Type)]) -> Type {
        let fields_start = self.function.extra.len() as u32;
        for (offset, field_type) in fields {
            self.function.extra.extend([*offset as u32, (*offset >> 32) as u32, field_type.0]);
        }
        self.function.layouts.push(Layout { size, align, fields_start, field_count: fields.len() as u32 });
        Type::layout(self.function.layouts.len() as u32 - 1)
    }

    /// Appends an instruction to the block begun last; its value is its index.
    pub fn instruction_push(&mut self, opcode: Opcode, type_word: Type, operands: [u32; 2]) -> Value {
        let index = self.function.instructions.len() as u32;
        self.function.instructions.push(Instruction { opcode, type_word, operands });
        if let Some(block) = self.function.blocks.last_mut() {
            block.instruction_count += 1;
        }
        Value(index)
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
        for chunk in bytes.chunks(4) {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            self.function.extra.push(u32::from_le_bytes(word));
        }
        for (offset, symbol) in relocations {
            self.function.extra.extend([*offset, symbol.0]);
        }
        self.instruction_push(Opcode::Const, type_word, [start, Value::NONE.0])
    }

    /// A `const` of a scalar class, from the low bytes of `value`.
    pub fn integer(&mut self, class: Class, value: u128) -> Value {
        let bytes = value.to_le_bytes();
        self.constant(Type::class(class), &bytes[..class.bytes() as usize], &[])
    }

    /// A `ptr` constant holding the address of `symbol`.
    pub fn address(&mut self, symbol: SymbolIndex) -> Value {
        self.constant(Type::class(Class::Pointer), &[0; 8], &[(0, symbol)])
    }

    /// A two-operand row: arithmetic, bitwise, `_overflow`, compare or shift.
    pub fn binary(&mut self, opcode: Opcode, type_word: Type, left: Value, right: Value) -> Value {
        self.instruction_push(opcode, type_word, [left.0, right.0])
    }

    /// A one-operand row: `not`, `convert` or `convert_wrap`, or `load`.
    pub fn unary(&mut self, opcode: Opcode, type_word: Type, operand: Value) -> Value {
        self.instruction_push(opcode, type_word, [operand.0, Value::NONE.0])
    }

    pub fn compare(&mut self, opcode: Opcode, left: Value, right: Value) -> Value {
        self.binary(opcode, Type::class(Class::B1), left, right)
    }

    pub fn field(&mut self, layout: Type, place: Value, index: u32) -> Value {
        self.instruction_push(Opcode::Field, layout, [place.0, index])
    }

    pub fn load(&mut self, value_type: Type, place: Value) -> Value {
        self.unary(Opcode::Load, value_type, place)
    }

    pub fn call(&mut self, callee: SymbolIndex, result: Type, arguments: &[Value]) -> Value {
        let list = self.list_push(arguments.iter().map(|argument| argument.0));
        self.instruction_push(Opcode::Call, result, [callee.0, list])
    }

    pub fn call_c(&mut self, callee: Value, result: Type, arguments: &[Value]) -> Value {
        let list = self.list_push(arguments.iter().map(|argument| argument.0));
        self.instruction_push(Opcode::CallC, result, [callee.0, list])
    }

    pub fn return_value(&mut self, value: Option<Value>) {
        self.instruction_push(Opcode::Return, Type::VOID, [value.unwrap_or(Value::NONE).0, Value::NONE.0]);
    }

    /// A `jump` to the block `target` passing `arguments`, the terminator of the block begun last; nya IR complete
    /// from P3, R-347.
    pub fn jump(&mut self, _target: u32, _arguments: &[Value]) {
        harness::not_supported("P3")
    }

    /// A `branch` on the `b1` `condition`, to `then`'s block with its arguments when true and to `otherwise`'s when
    /// false, the terminator of the block begun last, R-347.
    pub fn branch(&mut self, _condition: Value, _then: (u32, &[Value]), _otherwise: (u32, &[Value])) {
        harness::not_supported("P3")
    }

    /// A `tail_call` of `callee` with `arguments`, whose frame replaces the caller's and whose result the caller
    /// returns: the terminator of the block begun last, LLVM `musttail` then `ret`, R-390.
    pub fn tail_call(&mut self, _callee: SymbolIndex, _arguments: &[Value]) {
        harness::not_supported("P3")
    }

    pub fn finish(self) -> IrFunction {
        self.function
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

/// The symbol the C `main` takes, which no nya function of a module with an entry may take.
pub const C_MAIN_SYMBOL: &[u8] = b"main";
/// The prefix of LLVM's intrinsics, whose declarations codegen makes itself, so no symbol takes it.
pub const LLVM_RESERVED_PREFIX: &[u8] = b"llvm.";

/// A type as it crosses a call: a scalar class, or an aggregate by its layout's contents, so two functions' layouts
/// agree when their contents do, whatever their indices.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CallType {
    Class(Class),
    Layout(u128),
}

/// A call signature: parameter types and the result, `void` as its class.
type Signature = (Vec<CallType>, CallType);

/// Checks every rule of the module; the first broken one is the error.
pub fn module_verify(module: &Module) -> Result<(), VerifyError> {
    let module_error =
        |rule: String| VerifyError { module: module.name.clone(), function: String::new(), instruction: None, rule };
    let name_valid = !module.name.is_empty()
        && module.name.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'));
    if !name_valid {
        return Err(module_error(
            "a module name is letters, digits, `_` and `-`, so a part's `.` names no module".to_owned(),
        ));
    }
    for symbol in &module.symbols.entries {
        let range_valid =
            symbol.bytes_start <= symbol.bytes_end && symbol.bytes_end as usize <= module.symbols.bytes.len();
        if !range_valid {
            return Err(module_error("a symbol's bytes lie outside the table".to_owned()));
        }
        let bytes = module.symbols.symbol_bytes(*symbol);
        let named = matches!(symbol.kind, SymbolKind::Function | SymbolKind::CFunction);
        if named && (bytes.is_empty() || std::str::from_utf8(bytes).is_err() || bytes.contains(&0)) {
            return Err(module_error("a function's symbol is UTF-8 text without a zero byte".to_owned()));
        }
        if symbol.kind == SymbolKind::Text && std::str::from_utf8(bytes).is_err() {
            return Err(module_error("a string literal is valid UTF-8, R-106".to_owned()));
        }
        if named && bytes.starts_with(LLVM_RESERVED_PREFIX) {
            return Err(module_error(
                "a function's symbol starts with `llvm.`, which LLVM keeps for intrinsics".to_owned(),
            ));
        }
        if named && module.entry.is_some() && bytes == C_MAIN_SYMBOL {
            return Err(module_error("a function takes the symbol `main` of the emitted C main".to_owned()));
        }
    }
    let symbol_names = |kind: SymbolKind| -> BTreeSet<&[u8]> {
        let entries = module.symbols.entries.iter().filter(|symbol| symbol.kind == kind);
        entries.map(|symbol| module.symbols.symbol_bytes(*symbol)).collect()
    };
    let nya_names = symbol_names(SymbolKind::Function);
    if let Some(shared) = symbol_names(SymbolKind::CFunction).intersection(&nya_names).next() {
        let name = String::from_utf8_lossy(shared);
        return Err(module_error(format!("a C function and a nya function share the symbol `{name}`")));
    }
    let mut defined: BTreeMap<&[u8], u32> = BTreeMap::new();
    for (index, function) in module.functions.iter().enumerate() {
        let symbol = module
            .symbols
            .get(function.symbol)
            .filter(|symbol| symbol.kind == SymbolKind::Function)
            .ok_or_else(|| module_error(format!("function {index} names no function symbol")))?;
        let name = module.symbols.symbol_bytes(symbol);
        if defined.insert(name, index as u32).is_some() {
            return Err(module_error(format!("two functions define `{}`", String::from_utf8_lossy(name))));
        }
    }
    if let Some(entry) = module.entry {
        let function =
            module.functions.get(entry as usize).ok_or_else(|| module_error("the entry is no function".to_owned()))?;
        if !function.parameters().is_empty() || !function.result.is_void() {
            return Err(module_error("the entry takes no parameter and returns nothing".to_owned()));
        }
    }
    let layout_hashes: Vec<Vec<u128>> = module.functions.iter().map(IrFunction::layout_hashes).collect();
    let mut signatures: BTreeMap<SymbolIndex, Signature> = BTreeMap::new();
    for (function, layouts) in module.functions.iter().zip(&layout_hashes) {
        let verifier = FunctionVerifier { module, function, defined: &defined, layouts, layout_hashes: &layout_hashes };
        verifier.verify(&mut signatures)?;
    }
    Ok(())
}

struct FunctionVerifier<'module> {
    module: &'module Module,
    function: &'module IrFunction,
    defined: &'module BTreeMap<&'module [u8], u32>,
    /// This function's layout hashes, and every function's by index.
    layouts: &'module [u128],
    layout_hashes: &'module [Vec<u128>],
}

impl FunctionVerifier<'_> {
    fn error(&self, instruction: Option<u32>, rule: impl Into<String>) -> VerifyError {
        VerifyError {
            module: self.module.name.clone(),
            function: self.module.symbols.text(self.function.symbol),
            instruction: instruction
                .and_then(|index| self.function.instruction(index).map(|item| (index, item.opcode))),
            rule: rule.into(),
        }
    }

    /// A type that is a class or a layout of this function.
    fn type_valid(&self, value_type: Type) -> bool {
        value_type.as_class().is_some() || self.function.layout(value_type).is_some()
    }

    /// A class a value may have across a call or in a parameter: a scalar, never `void` or `b1`, which LLVM holds only
    /// in branches, R-294.
    fn crosses_calls(class: Class) -> bool {
        !matches!(class, Class::Void | Class::B1)
    }

    /// The type a value of `value_type` crosses a call as, given its function's layout hashes; `None` for one that
    /// crosses none.
    fn call_type(layouts: &[u128], value_type: Type) -> Option<CallType> {
        match value_type.as_class() {
            Some(class) => Self::crosses_calls(class).then_some(CallType::Class(class)),
            None => {
                value_type.as_layout().and_then(|index| layouts.get(index as usize)).map(|hash| CallType::Layout(*hash))
            }
        }
    }

    /// The type a function's or a call's result crosses as: `void`, or a type that crosses calls; `None` for another.
    fn result_type(layouts: &[u128], result: Type) -> Option<CallType> {
        if result.is_void() { Some(CallType::Class(Class::Void)) } else { Self::call_type(layouts, result) }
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
                let class = field.field_type.as_class().filter(|class| *class != Class::Void);
                if class.is_none() && !nested {
                    return Err(self.error(None, format!("layout {index}'s field is a class or an earlier layout")));
                }
                let (size, align) = self
                    .function
                    .size_align(field.field_type)
                    .ok_or_else(|| self.error(None, format!("layout {index}'s field has no size")))?;
                let fits = field.offset.checked_add(size).is_some_and(|end| end <= layout.size);
                if !fits || field.offset % u64::from(align) != 0 || align > layout.align {
                    return Err(self.error(None, format!("layout {index}'s field {field_index} is misplaced")));
                }
            }
        }
        Ok(())
    }

    fn verify(&self, signatures: &mut BTreeMap<SymbolIndex, Signature>) -> Result<(), VerifyError> {
        self.layouts_verify()?;
        let function = self.function;
        if Self::result_type(self.layouts, function.result).is_none() {
            return Err(self.error(None, "a function returns void, a scalar other than b1, or an aggregate"));
        }
        if function.blocks.len() != 1 {
            return Err(self.error(None, "a function is one block until P1a brings jump and branch"));
        }
        let block = function.blocks[0];
        let arguments_end = block.arguments_start as usize + block.argument_count as usize;
        if arguments_end > function.extra.len() {
            return Err(self.error(None, "the entry block's arguments lie outside extra"));
        }
        for parameter in function.parameters() {
            let parameter = Type(*parameter);
            let scalar = parameter.as_class().is_some_and(Self::crosses_calls);
            if !scalar && function.layout(parameter).is_none() {
                return Err(self.error(None, "a parameter is a scalar other than b1, or an aggregate"));
            }
        }
        let instructions_end = block.instructions_start as usize + block.instruction_count as usize;
        if block.instructions_start != 0
            || instructions_end != function.instructions.len()
            || block.instruction_count == 0
        {
            return Err(self.error(None, "the block's instructions are the function's"));
        }
        for index in 0..function.instructions.len() as u32 {
            let instruction = function.instructions[index as usize];
            let last = index as usize + 1 == function.instructions.len();
            if instruction.opcode.is_terminator() != last {
                return Err(self.error(Some(index), "a block ends in its one terminator"));
            }
            if !self.type_valid(instruction.type_word) {
                return Err(self.error(Some(index), "the type word names no class or layout"));
            }
            self.instruction_verify(index, &instruction, &block, signatures)?;
        }
        Ok(())
    }

    /// The operand's type when it is defined before `index` in the block, an argument of the block or an earlier
    /// instruction giving a value.
    fn operand(&self, index: u32, block: &Block, operand: u32) -> Result<Type, VerifyError> {
        let value = Value(operand);
        let defined_before = match value.as_argument() {
            Some(extra_index) => {
                value != Value::NONE
                    && extra_index >= block.arguments_start
                    && extra_index < block.arguments_start + block.argument_count
            }
            None => value.0 < index,
        };
        let value_type = defined_before.then(|| self.function.value_type(value)).flatten();
        value_type.ok_or_else(|| self.error(Some(index), format!("operand {operand:#x} is no value defined before it")))
    }

    fn operand_class(&self, index: u32, block: &Block, operand: u32) -> Result<Class, VerifyError> {
        self.operand(index, block, operand)?
            .as_class()
            .ok_or_else(|| self.error(Some(index), "an operand is an aggregate where a scalar stands"))
    }

    fn instruction_verify(
        &self,
        index: u32,
        instruction: &Instruction,
        block: &Block,
        signatures: &mut BTreeMap<SymbolIndex, Signature>,
    ) -> Result<(), VerifyError> {
        let [first, second] = instruction.operands;
        let type_word = instruction.type_word;
        let class = type_word.as_class();
        let fail = |rule: &str| Err(self.error(Some(index), rule));
        match instruction.opcode {
            Opcode::Const => self.constant_verify(index, type_word, first),
            opcode @ (Opcode::Add
            | Opcode::Sub
            | Opcode::Mul
            | Opcode::AddWrap
            | Opcode::SubWrap
            | Opcode::MulWrap
            | Opcode::Div
            | Opcode::Rem
            | Opcode::And
            | Opcode::Or
            | Opcode::Xor) => {
                let valid =
                    class.is_some_and(|class| class.is_integer() || (opcode.is_bitwise() && class == Class::B1));
                if !valid {
                    return fail("the type word is an integer class, or b1 for a bitwise row");
                }
                for operand in [first, second] {
                    if self.operand(index, block, operand)? != type_word {
                        return fail("both operands have the type word's class");
                    }
                }
                Ok(())
            }
            Opcode::Not => {
                if !class.is_some_and(|class| class.is_integer() || class == Class::B1) {
                    return fail("the type word is an integer class or b1");
                }
                if self.operand(index, block, first)? != type_word || second != Value::NONE.0 {
                    return fail("the one operand has the type word's class");
                }
                Ok(())
            }
            Opcode::Shl | Opcode::Shr => {
                if !class.is_some_and(Class::is_integer) || self.operand(index, block, first)? != type_word {
                    return fail("the value is an integer of the type word's class");
                }
                if !self.operand_class(index, block, second)?.is_integer() {
                    return fail("the count is an integer");
                }
                Ok(())
            }
            Opcode::AddOverflow | Opcode::SubOverflow | Opcode::MulOverflow => {
                let pair = self.function.layout(type_word).filter(|layout| layout.field_count == 2);
                let fields =
                    pair.and_then(|layout| Some((self.function.field(layout, 0)?, self.function.field(layout, 1)?)));
                let Some((value, flag)) = fields else {
                    return fail("the type word is the layout of a tuple of two fields");
                };
                let value_class = value.field_type.as_class().filter(|class| class.is_integer());
                if value_class.is_none() || value.offset != 0 || flag.field_type != Type::class(Class::B1) {
                    return fail("the tuple is an integer at offset 0 and a b1");
                }
                for operand in [first, second] {
                    if self.operand(index, block, operand)? != value.field_type {
                        return fail("both operands have the tuple's integer class");
                    }
                }
                Ok(())
            }
            opcode @ (Opcode::CompareEq
            | Opcode::CompareNe
            | Opcode::CompareLt
            | Opcode::CompareLe
            | Opcode::CompareGt
            | Opcode::CompareGe) => {
                if class != Some(Class::B1) {
                    return fail("a compare's type word is b1");
                }
                let left = self.operand_class(index, block, first)?;
                if self.operand_class(index, block, second)? != left {
                    return fail("both operands have one class");
                }
                let ordered = !matches!(opcode, Opcode::CompareEq | Opcode::CompareNe);
                if !left.is_integer() && (ordered || !(left.is_boolean() || left == Class::Pointer)) {
                    return fail("an ordered compare takes integers, an equality also b1, b8 and ptr");
                }
                Ok(())
            }
            Opcode::Convert | Opcode::ConvertWrap => {
                let source = self.operand_class(index, block, first)?;
                let Some(target) = class else { return fail("the target is a class") };
                if second != Value::NONE.0 {
                    return fail("a conversion takes one operand");
                }
                let valid = if instruction.opcode == Opcode::Convert {
                    source.is_bit_pattern() && target.is_bit_pattern()
                } else {
                    source.is_integer() && target.is_integer() && target.bits() < source.bits()
                };
                if !valid {
                    return fail("convert is between integers, b1 and b8; convert_wrap to a narrower integer");
                }
                Ok(())
            }
            Opcode::Field => {
                let Some(layout) = self.function.layout(type_word) else {
                    return fail("the type word is the place's layout");
                };
                let place = self.operand(index, block, first)?;
                if place != type_word && place != Type::class(Class::Pointer) {
                    return fail("the place is a ptr or a value of the type word's layout");
                }
                if second >= layout.field_count {
                    return fail("the field's index is in the layout");
                }
                Ok(())
            }
            Opcode::Load => {
                if !class.is_some_and(|class| class != Class::Void) {
                    return fail("a load reads a scalar; an aggregate is a copy, P1a");
                }
                let place = self.operand(index, block, first)?;
                if place.as_layout().is_none() && place != Type::class(Class::Pointer) {
                    return fail("the place is a ptr or an aggregate's value");
                }
                Ok(())
            }
            Opcode::Call => self.call_verify(index, block, instruction, signatures),
            Opcode::CallC => {
                if self.operand_class(index, block, first)? != Class::Pointer {
                    return fail("the callee is a c_fn value, a ptr");
                }
                if !class.is_some_and(|class| class == Class::Void || Self::crosses_calls(class)) {
                    return fail("a C call returns void or a scalar other than b1");
                }
                let arguments =
                    self.function.list(second).ok_or_else(|| self.error(Some(index), "no argument list"))?;
                for argument in arguments {
                    if !Self::crosses_calls(self.operand_class(index, block, *argument)?) {
                        return fail("a C argument is a scalar other than b1; an aggregate needs R-303, P8");
                    }
                }
                Ok(())
            }
            Opcode::Return => {
                if second != Value::NONE.0 {
                    return fail("a return takes one operand");
                }
                let returned = if first == Value::NONE.0 { Type::VOID } else { self.operand(index, block, first)? };
                if returned != self.function.result {
                    return fail("the returned value has the function's result type");
                }
                Ok(())
            }
        }
    }

    fn call_verify(
        &self,
        index: u32,
        block: &Block,
        instruction: &Instruction,
        signatures: &mut BTreeMap<SymbolIndex, Signature>,
    ) -> Result<(), VerifyError> {
        let fail = |rule: &str| Err(self.error(Some(index), rule));
        let callee = SymbolIndex(instruction.operands[0]);
        let Some(symbol) = self.module.symbols.get(callee).filter(|symbol| symbol.kind == SymbolKind::Function) else {
            return fail("the callee is a nya function's symbol");
        };
        let Some(result) = Self::result_type(self.layouts, instruction.type_word) else {
            return fail("a call returns void, a scalar other than b1, or an aggregate");
        };
        let arguments =
            self.function.list(instruction.operands[1]).ok_or_else(|| self.error(Some(index), "no argument list"))?;
        let mut parameters = Vec::with_capacity(arguments.len());
        for argument in arguments {
            let argument_type = self.operand(index, block, *argument)?;
            let Some(call_type) = Self::call_type(self.layouts, argument_type) else {
                return fail("an argument is a scalar other than b1, or an aggregate");
            };
            parameters.push(call_type);
        }
        let name = self.module.symbols.symbol_bytes(symbol);
        if let Some(callee_index) = self.defined.get(name) {
            let callee = &self.module.functions[*callee_index as usize];
            let callee_layouts = self.layout_hashes.get(*callee_index as usize).map_or(&[][..], Vec::as_slice);
            let defined_parameters: Option<Vec<CallType>> =
                callee.parameters().iter().map(|parameter| Self::call_type(callee_layouts, Type(*parameter))).collect();
            let agrees = defined_parameters.as_ref() == Some(&parameters)
                && Self::result_type(callee_layouts, callee.result) == Some(result);
            if !agrees {
                return fail("the call's arguments and result match the callee's definition, an aggregate by layout");
            }
            return Ok(());
        }
        let signature = (parameters, result);
        if let Some(earlier) = signatures.get(&callee) {
            if *earlier != signature {
                return fail("every call of an undefined callee has one signature");
            }
        } else {
            signatures.insert(callee, signature);
        }
        Ok(())
    }

    fn constant_verify(&self, index: u32, type_word: Type, record: u32) -> Result<(), VerifyError> {
        let fail = |rule: &str| Err(self.error(Some(index), rule));
        let Some(constant) = self.function.constant(record) else {
            return fail("the constant's record lies outside extra");
        };
        let Some((size, _)) = self.function.size_align(type_word) else {
            return fail("a constant has a type with a size");
        };
        if u64::from(constant.byte_count) != size {
            return fail("a constant holds exactly its type's bytes");
        }
        let mut end = 0u32;
        for (offset, symbol) in constant.relocation_pairs() {
            let slot_end = offset.checked_add(POINTER_BYTES);
            let zeroed =
                slot_end.is_some_and(|slot_end| (offset..slot_end).all(|index| constant.byte(index) == Some(0)));
            if offset < end || offset % POINTER_BYTES != 0 || !zeroed {
                return fail("each relocation fills its own aligned, zeroed pointer slot, in order");
            }
            end = offset + POINTER_BYTES;
            let kind = self.module.symbols.get(symbol).map(|symbol| symbol.kind);
            if !matches!(kind, Some(SymbolKind::Text | SymbolKind::CFunction)) {
                return fail("a relocation names a string literal or a C function");
            }
        }
        match type_word.as_class() {
            Some(Class::Pointer) => {
                let address = constant.relocations.len() == 1;
                let null = constant.relocations.is_empty() && constant.bytes().all(|byte| byte == 0);
                if !address && !null {
                    return fail("a ptr constant is one symbol's address or zero");
                }
            }
            Some(Class::B1 | Class::B8) if constant.byte(0).is_some_and(|byte| byte > 1) => {
                return fail("a boolean constant is 0 or 1");
            }
            Some(_) if !constant.relocations.is_empty() => return fail("only a ptr or an aggregate has relocations"),
            _ => {}
        }
        Ok(())
    }
}

// ------------------------------------------------------------------------------------------------------------- hash

/// A function's IR hash, the key R-017 caches its machine code by: equal in every process, since it reads no id
/// value and no index of the module's symbol table.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct IrHash(pub u128);

impl IrFunction {
    /// The xxh3-128 of the function's IR with each symbol written as its kind and bytes and each layout as its
    /// contents; meant for a function `module_verify` accepted, and total over any other.
    pub fn hash(&self, symbols: &Symbols) -> IrHash {
        let layouts = self.layout_hashes();
        let mut hasher = FunctionHasher { function: self, symbols, layouts, state: Xxh3::new() };
        hasher.symbol(self.symbol);
        hasher.type_word(self.result);
        for block in &self.blocks {
            hasher.word(block.argument_count);
            for argument in 0..block.argument_count {
                let word = self.extra.get(block.arguments_start as usize + argument as usize);
                hasher.type_word(Type(word.copied().unwrap_or(u32::MAX)));
            }
            hasher.word(block.instruction_count);
        }
        for instruction in &self.instructions {
            hasher.instruction(instruction);
        }
        IrHash(hasher.state.digest128())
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
            for index in 0..layout.field_count {
                let Some(field) = self.field(layout, index) else {
                    state.update(&u32::MAX.to_le_bytes());
                    continue;
                };
                state.update(&field.offset.to_le_bytes());
                match (field.field_type.as_class(), field.field_type.as_layout()) {
                    (Some(class), _) => state.update(&(class as u32).to_le_bytes()),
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

struct FunctionHasher<'function> {
    function: &'function IrFunction,
    symbols: &'function Symbols,
    /// Each layout's hash, `IrFunction::layout_hashes`.
    layouts: Vec<u128>,
    state: Xxh3,
}

impl FunctionHasher<'_> {
    fn word(&mut self, word: u32) {
        self.state.update(&word.to_le_bytes());
    }

    fn symbol(&mut self, index: SymbolIndex) {
        match self.symbols.get(index) {
            Some(symbol) => {
                let bytes = self.symbols.symbol_bytes(symbol);
                self.state.update(&[symbol.kind as u8]);
                self.word(bytes.len() as u32);
                self.state.update(bytes);
            }
            None => self.word(u32::MAX),
        }
    }

    fn type_word(&mut self, value_type: Type) {
        let layout = value_type.as_layout().and_then(|index| self.layouts.get(index as usize)).copied();
        match (value_type.as_class(), layout) {
            (Some(class), _) => self.word(class as u32),
            (None, Some(layout)) => {
                self.word(Type::LAYOUT);
                self.state.update(&layout.to_le_bytes());
            }
            (None, None) => self.word(u32::MAX),
        }
    }

    fn instruction(&mut self, instruction: &Instruction) {
        self.word(instruction.opcode as u32);
        self.type_word(instruction.type_word);
        let [first, second] = instruction.operands;
        match instruction.opcode {
            Opcode::Const => {
                if let Some(constant) = self.function.constant(first) {
                    self.word(constant.byte_count);
                    for (bytes, used) in constant.chunks() {
                        self.state.update(&bytes[..used]);
                    }
                    for (offset, symbol) in constant.relocation_pairs() {
                        self.word(offset);
                        self.symbol(symbol);
                    }
                }
            }
            Opcode::Call | Opcode::CallC => {
                if instruction.opcode == Opcode::Call {
                    self.symbol(SymbolIndex(first));
                } else {
                    self.word(first);
                }
                for argument in self.function.list(second).unwrap_or_default() {
                    self.word(*argument);
                }
            }
            _ => {
                self.word(first);
                self.word(second);
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------------------- dump

/// One instruction as `-compiler_dump codegen` shows it, R-378, R-336.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct InstructionItem {
    pub function: String,
    pub index: u32,
    pub opcode: Opcode,
    /// The instruction as one line of text, `%3 = call_c s64 %2(%0, %1)`.
    pub text: String,
}

impl InstructionItem {
    /// The fields of the item's `dump` event.
    pub fn fields(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::Map::new();
        fields.insert("function".to_owned(), self.function.clone().into());
        fields.insert("index".to_owned(), self.index.into());
        fields.insert("opcode".to_owned(), self.opcode.name().into());
        fields.insert("text".to_owned(), self.text.clone().into());
        fields
    }

    pub fn line(&self) -> String {
        format!("{} {}", self.function, self.text)
    }
}

impl Module {
    /// One item per instruction, functions in order.
    pub fn items(&self) -> Vec<InstructionItem> {
        let mut items = Vec::new();
        for function in &self.functions {
            let name = self.symbols.text(function.symbol);
            for (index, instruction) in function.instructions.iter().enumerate() {
                items.push(InstructionItem {
                    function: name.clone(),
                    index: index as u32,
                    opcode: instruction.opcode,
                    text: function.instruction_text(index as u32, &self.symbols),
                });
            }
        }
        items
    }
}

impl IrFunction {
    fn type_text(&self, value_type: Type) -> String {
        match (value_type.as_class(), value_type.as_layout()) {
            (Some(class), _) => class.name().to_owned(),
            (None, Some(layout)) => format!("layout{layout}"),
            (None, None) => format!("type{:#x}", value_type.0),
        }
    }

    fn value_text(value: u32) -> String {
        match Value(value).as_argument() {
            _ if value == Value::NONE.0 => "none".to_owned(),
            Some(argument) => format!("%argument{argument}"),
            None => format!("%{value}"),
        }
    }

    /// The instruction as one line: its value, opcode, type word and operands.
    pub fn instruction_text(&self, index: u32, symbols: &Symbols) -> String {
        let Some(instruction) = self.instruction(index) else { return String::new() };
        let [first, second] = instruction.operands;
        let opcode = instruction.opcode.name();
        let type_text = self.type_text(instruction.type_word);
        let arguments = |list: u32| {
            let words = self.list(list).unwrap_or_default();
            words.iter().map(|word| Self::value_text(*word)).collect::<Vec<_>>().join(", ")
        };
        let operands = match instruction.opcode {
            Opcode::Const => match self.constant(first) {
                Some(constant) => {
                    let bytes: String = constant.bytes().map(|byte| format!("{byte:02x}")).collect();
                    let relocations: Vec<String> = constant
                        .relocation_pairs()
                        .map(|(offset, symbol)| format!(" @{offset}={:?}", symbols.text(symbol)))
                        .collect();
                    format!("0x{bytes}{}", relocations.concat())
                }
                None => "invalid".to_owned(),
            },
            Opcode::Call => format!("{}({})", symbols.text(SymbolIndex(first)), arguments(second)),
            Opcode::CallC => format!("{}({})", Self::value_text(first), arguments(second)),
            Opcode::Field => format!("{}, {second}", Self::value_text(first)),
            _ if second == Value::NONE.0 => Self::value_text(first),
            _ => format!("{}, {}", Self::value_text(first), Self::value_text(second)),
        };
        match self.value_type(Value(index)) {
            Some(_) => format!("%{index} = {opcode} {type_text} {operands}"),
            None => format!("{opcode} {type_text} {operands}"),
        }
    }
}

#[cfg(test)]
mod tests {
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
        assert_eq!(function.instruction_text(0, &symbols), "%0 = add_wrap u8 %argument0, %argument0");
        assert_eq!(function.instruction_text(1, &symbols), "return void %0");
    }
}
