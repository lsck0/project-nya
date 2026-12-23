//! Language items and intrinsics, COMPILER_SPEC, Language items: the item table, R-401, each row's name, contract and
//! the phase its check lands; the checks of the rows hello reaches, `void`, `noreturn`, `string` and `precedence`; the
//! scalar intrinsics of R-247 by name; and the native implementations, week 4's one being the scalars' integer literal
//! hook, `IntegerLiteral.from_integer_literal` on each integer scalar, R-310, which the `language_item` fuzz target
//! holds equal to its hand-written oracle.

use std::fmt;

// ---------------------------------------------------------------------------------------------------------- scalars

/// A scalar the checker types, R-030, R-043: `b8`, the integers, and `f32` and `f64`, which float literals take, R-262.
/// `later_type_phase` names the others' phases.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Scalar {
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
    F32,
    F64,
}

impl Scalar {
    pub const ALL: &[Scalar] = &[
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
        Self::F32,
        Self::F64,
    ];
    pub const INTEGERS: &[Scalar] =
        &[Self::U8, Self::U16, Self::U32, Self::U64, Self::U128, Self::S8, Self::S16, Self::S32, Self::S64, Self::S128];

    pub fn name(self) -> &'static str {
        match self {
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
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|scalar| scalar.name() == name)
    }

    /// The width in bits.
    pub fn bits(self) -> u32 {
        match self {
            Self::B8 | Self::U8 | Self::S8 => 8,
            Self::U16 | Self::S16 => 16,
            Self::U32 | Self::S32 | Self::F32 => 32,
            Self::U64 | Self::S64 | Self::F64 => 64,
            Self::U128 | Self::S128 => 128,
        }
    }

    pub fn is_integer(self) -> bool {
        self != Self::B8 && !self.is_float()
    }

    pub fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Self::S8 | Self::S16 | Self::S32 | Self::S64 | Self::S128)
    }

    /// Whether every value of `self` converts into `to` exactly, R-031: a wider integer of the same signedness, or an
    /// unsigned integer into a strictly wider signed one, an integer into a float that holds each of its values, `f32`
    /// into `f64`. `b8` widens into nothing.
    pub fn widens_to(self, to: Scalar) -> bool {
        if to.is_float() {
            let exact_bits = if to == Self::F32 { 16 } else { 32 };
            return self.is_integer() && self.bits() <= exact_bits || (self, to) == (Self::F32, Self::F64);
        }
        if !self.is_integer() || !to.is_integer() || self == to {
            return false;
        }
        match (self.is_signed(), to.is_signed()) {
            (false, false) | (true, true) => to.bits() > self.bits(),
            (false, true) => to.bits() > self.bits(),
            (true, false) => false,
        }
    }

    /// The smallest and the largest value of an integer scalar.
    pub fn range(self) -> (Integer, Integer) {
        let bits = self.bits();
        if self.is_signed() {
            let magnitude = 1u128 << (bits - 1);
            (Integer::negative(magnitude), Integer::positive(magnitude - 1))
        } else {
            (Integer::positive(0), Integer::positive(u128::MAX >> (128 - bits)))
        }
    }
}

impl fmt::Display for Scalar {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

// --------------------------------------------------------------------------------------------- the literal mirror

/// An exact integer as `meta.Integer` holds one, within the 129 bits every integer scalar's values need: a sign and a
/// magnitude, zero never negative.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Integer {
    pub negative: bool,
    pub magnitude: u128,
}

impl Integer {
    pub fn positive(magnitude: u128) -> Self {
        Self { negative: false, magnitude }
    }

    /// The negation of `magnitude`, zero staying positive.
    pub fn negative(magnitude: u128) -> Self {
        Self { negative: magnitude != 0, magnitude }
    }
}

impl fmt::Display for Integer {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.negative {
            formatter.write_str("-")?;
        }
        write!(formatter, "{}", self.magnitude)
    }
}

/// `literal.Error`, R-310, as the scalars' hook gives it: an integer scalar refuses only a value past its range.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LiteralError {
    OutOfRange { minimum: Integer, maximum: Integer },
}

/// `T.from_integer_literal(value)` for an integer scalar `T`, R-310, the native mirror of its `std` body: the value's
/// two's complement bits in `T`'s width, zero above it, or `.out_of_range` with `T`'s bounds. `b8` meets no
/// `IntegerLiteral`, R-030, so the checker never asks it.
pub fn integer_literal(scalar: Scalar, value: Integer) -> Result<u128, LiteralError> {
    let (minimum, maximum) = scalar.range();
    let fits = if value.negative {
        minimum.negative && value.magnitude <= minimum.magnitude
    } else {
        value.magnitude <= maximum.magnitude
    };
    if !fits || !scalar.is_integer() {
        return Err(LiteralError::OutOfRange { minimum, maximum });
    }
    let mask = u128::MAX >> (128 - scalar.bits());
    let bits = if value.negative { value.magnitude.wrapping_neg() } else { value.magnitude };
    Ok(bits & mask)
}

/// Why a number token is no integer literal week 4 reads.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NumberProblem {
    /// A byte the token's form does not allow, at its offset in the token, R-262.
    Malformed(u32),
    /// A prefix without digits, `0x`, which has no wrong byte.
    DigitsMissing,
    /// A float, `1.5` or `1e9`, which R-043's float types take at P3.
    Float,
    /// An integer past the 128 bits of the widest scalar: every scalar refuses it.
    TooWide,
}

/// The radix a number token's prefix states, 10 without one.
pub fn integer_radix(text: &[u8]) -> u32 {
    match text {
        [b'0', b'x' | b'X', ..] => 16,
        [b'0', b'o' | b'O', ..] => 8,
        [b'0', b'b' | b'B', ..] => 2,
        _ => 10,
    }
}

/// The exact value of an integer token by R-262: decimal without a leading `0` unless it is `0`, or `0x`, `0o` or
/// `0b` digits, `_` only between two digits.
pub fn integer_parse(text: &[u8]) -> Result<Integer, NumberProblem> {
    let radix = integer_radix(text);
    let digits_start = if radix == 10 { 0 } else { 2 };
    let is_float = |byte: &u8| *byte == b'.' || (radix == 10 && matches!(byte, b'e' | b'E'));
    if text.iter().any(is_float) || (radix == 16 && text.iter().any(|byte| matches!(byte, b'p' | b'P'))) {
        return Err(NumberProblem::Float);
    }
    let digits = &text[digits_start..];
    if digits.is_empty() {
        return Err(NumberProblem::DigitsMissing);
    }
    // `0755` and `0_1`; in `0km` the `0` is whole and `k` the wrong byte.
    if radix == 10 && matches!(digits, [b'0', b'0'..=b'9', ..] | [b'0', b'_', b'0'..=b'9', ..]) {
        return Err(NumberProblem::Malformed(0));
    }
    let mut magnitude: u128 = 0;
    let mut too_wide = false;
    for (index, byte) in digits.iter().enumerate() {
        let offset = (digits_start + index) as u32;
        if *byte == b'_' {
            let is_digit = |byte: &u8| char::from(*byte).is_digit(radix);
            let between = index > 0 && is_digit(&digits[index - 1]) && digits.get(index + 1).is_some_and(is_digit);
            if !between {
                return Err(NumberProblem::Malformed(offset));
            }
            continue;
        }
        let Some(digit) = char::from(*byte).to_digit(radix) else { return Err(NumberProblem::Malformed(offset)) };
        match magnitude.checked_mul(u128::from(radix)).and_then(|shifted| shifted.checked_add(u128::from(digit))) {
            Some(next) => magnitude = next,
            None => too_wide = true,
        }
    }
    if too_wide { Err(NumberProblem::TooWide) } else { Ok(Integer::positive(magnitude)) }
}

// --------------------------------------------------------------------------------------------------- string literal

/// Why a string literal's text is refused, R-106, at a byte offset in the token.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StringProblem {
    /// A `\` followed by no escape of R-106; the offset and the escape's length.
    UnknownEscape(u32, u32),
    /// A `\u{...}` that is no Unicode scalar value.
    InvalidScalar(u32, u32),
    /// Bytes that are no UTF-8.
    InvalidUtf8(u32),
}

/// The bytes of a `"..."` token, its quotes stripped and its escapes of R-106 applied: `\n`, `\t`, `\0`, `\\`, `\"`,
/// `\'` and `\u{...}`. The result is valid UTF-8 or a problem.
pub fn string_decode(token: &[u8]) -> Result<Vec<u8>, StringProblem> {
    let inner = token.get(1..token.len().saturating_sub(1)).unwrap_or_default();
    let mut bytes = Vec::with_capacity(inner.len());
    let mut index = 0;
    while index < inner.len() {
        let offset = index as u32 + 1;
        if inner[index] != b'\\' {
            bytes.push(inner[index]);
            index += 1;
            continue;
        }
        let escaped = match inner.get(index + 1) {
            Some(b'n') => b'\n',
            Some(b't') => b'\t',
            Some(b'0') => 0,
            Some(b'\\') => b'\\',
            Some(b'"') => b'"',
            Some(b'\'') => b'\'',
            Some(b'u') => {
                let close = inner[index..].iter().position(|byte| *byte == b'}').map(|close| index + close);
                let digits = match close {
                    Some(close) if inner.get(index + 2) == Some(&b'{') => &inner[index + 3..close],
                    _ => return Err(StringProblem::UnknownEscape(offset, 2)),
                };
                let length = (close.unwrap_or(index) + 1 - index) as u32;
                let valid_digits = (1..=6).contains(&digits.len()) && digits.iter().all(u8::is_ascii_hexdigit);
                let value = valid_digits
                    .then(|| u32::from_str_radix(std::str::from_utf8(digits).unwrap_or_default(), 16).ok())
                    .flatten()
                    .and_then(char::from_u32);
                let Some(character) = value else { return Err(StringProblem::InvalidScalar(offset, length)) };
                let mut buffer = [0; 4];
                bytes.extend_from_slice(character.encode_utf8(&mut buffer).as_bytes());
                index += length as usize;
                continue;
            }
            Some(other) => {
                let width = utf8_width(*other);
                return Err(StringProblem::UnknownEscape(offset, 1 + width));
            }
            None => return Err(StringProblem::UnknownEscape(offset, 1)),
        };
        bytes.push(escaped);
        index += 2;
    }
    if let Err(error) = std::str::from_utf8(&bytes) {
        let decoded = error.valid_up_to();
        return Err(StringProblem::InvalidUtf8(source_offset(inner, decoded) + 1));
    }
    Ok(bytes)
}

/// A `"..."` token's text, `string_decode`'s bytes: what a name or a path written as a literal says.
pub fn string_text(token: &[u8]) -> Result<String, StringProblem> {
    string_decode(token).map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}

/// The bytes a UTF-8 sequence starting with `first` takes, 1 for a byte no sequence starts with.
fn utf8_width(first: u8) -> u32 {
    match first {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 1,
    }
}

/// The offset in the token's inner text of the `decoded`-th decoded byte; escapes before it all decode to valid
/// UTF-8, so the first invalid byte is a raw one and the walk is exact.
fn source_offset(inner: &[u8], decoded: usize) -> u32 {
    let mut produced = 0;
    let mut index = 0;
    while index < inner.len() && produced < decoded {
        if inner[index] == b'\\' && inner.get(index + 1) == Some(&b'u') {
            let close = inner[index..].iter().position(|byte| *byte == b'}').map_or(inner.len(), |close| index + close);
            let digits = std::str::from_utf8(&inner[(index + 3).min(close)..close]).unwrap_or_default();
            let width = u32::from_str_radix(digits, 16).ok().and_then(char::from_u32).map_or(1, char::len_utf8);
            produced += width;
            index = close + 1;
        } else {
            produced += 1;
            index += if inner[index] == b'\\' { 2 } else { 1 };
        }
    }
    index as u32
}

// ------------------------------------------------------------------------------------------------------- C symbols

/// The symbol of the C `main` the compiler emits around a program's own.
pub const C_MAIN_SYMBOL: &str = "main";
/// The prefix LLVM keeps for its intrinsics.
pub const LLVM_RESERVED_PREFIX: &str = "llvm.";

/// How a name the assembler keeps opens: a private label, `.L`, or a section, `.text`.
pub const ASSEMBLER_RESERVED_PREFIX: char = '.';

/// Why no `@c_import` can call `symbol`, R-057, `None` for one a C library can define; codegen relies on it.
pub fn c_symbol_problem(symbol: &str) -> Option<&'static str> {
    if symbol.is_empty() {
        return Some("a symbol is not empty");
    }
    if !symbol.bytes().all(|byte| byte.is_ascii_graphic()) {
        return Some("a symbol is printable ASCII without blanks");
    }
    if symbol.starts_with(ASSEMBLER_RESERVED_PREFIX) {
        return Some("the assembler keeps a leading `.` for its own labels and sections");
    }
    if symbol.starts_with(LLVM_RESERVED_PREFIX) {
        return Some("LLVM keeps the prefix `llvm.` for its intrinsics");
    }
    if symbol == C_MAIN_SYMBOL {
        return Some("it is the C `main` the compiler writes around the program's own");
    }
    // `<scope path>.<name>(<parameter types>) -> <result type>`, R-025.
    symbol.contains(['(', ')']).then_some("a parenthesis stands in the stable symbols of nya functions alone")
}

// -------------------------------------------------------------------------------------------------- the item table

/// What kind of declaration a row takes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemKind {
    Type,
    Function,
    Constant,
    Marks,
}

/// One row of COMPILER_SPEC's item table: its name in `@lang(.name)`, the declaration's kind, its contract, and the
/// phase whose checker first reaches it, when its row is checked; a row of a later phase met in `std` ends the run
/// there as not supported yet, so no item is used unchecked.
pub struct ItemRow {
    pub name: &'static str,
    pub kind: ItemKind,
    pub contract: &'static str,
    pub phase: &'static str,
}

const fn row(name: &'static str, kind: ItemKind, contract: &'static str, phase: &'static str) -> ItemRow {
    ItemRow { name, kind, contract, phase }
}

/// Every row, in the table's order, R-401.
pub const ITEMS: &[ItemRow] = &[
    row("void", ItemKind::Type, "struct without fields", "P0"),
    row("noreturn", ItemKind::Type, "union without variants", "P0"),
    row("branch", ItemKind::Type, "union with `.proceed: T` and `.stop: R`", "P6"),
    row("option", ItemKind::Type, "union `some` (`@implicit`), `none`", "P6"),
    row("result", ItemKind::Type, "union `value` (`@implicit`), `error`", "P6"),
    row("error", ItemKind::Type, "struct; every error union converts to it", "P6"),
    row("trace", ItemKind::Type, "struct of the ring index and generation, R-242", "P10"),
    row("string", ItemKind::Type, "struct of a `*u8` start and a `u64` count, valid UTF-8, R-107", "P0"),
    row("char", ItemKind::Type, "struct of one `u32` field, `@niche(0x110000)`, R-108", "P3"),
    row("slice", ItemKind::Type, "`start`, `count`", "P1b"),
    row("literal_struct", ItemKind::Function, "macro over `meta.Literal`", "P1b"),
    row("integer_literal", ItemKind::Function, "`fn(value: meta.Integer) -> Result(Self, literal.Error)`", "P5"),
    row("float_literal", ItemKind::Function, "`fn(value: meta.Number) -> Result(Self, literal.Error)`", "P5"),
    row("widen", ItemKind::Function, "`@implicit` over `types.converts`", "P2"),
    row("converts", ItemKind::Function, "`fn(from: type, to: type) -> b8`, coinductive", "P2"),
    row("subtype", ItemKind::Function, "as `converts`", "P2"),
    row("fallible", ItemKind::Function, "`fn(value: *Self) -> b8`", "P3"),
    row("sendable", ItemKind::Type, "shape", "P9"),
    row("context", ItemKind::Type, "struct; fields `#context.Field`, `#context.State`", "P5"),
    row("root", ItemKind::Function, "`fn(mode: build.Mode)` calling `main`, test or bench root", "P5"),
    row("location", ItemKind::Type, "struct of file, line, column", "P2"),
    row("trap", ItemKind::Type, "enum of kinds; handler `fn(trap: *meta.Trap) -> noreturn`", "P1a"),
    row("boundary", ItemKind::Function, "one function per run", "P7"),
    row("test", ItemKind::Type, "the tag type", "P7"),
    row("tag_key", ItemKind::Type, "tag struct without fields", "P6"),
    row("precedence", ItemKind::Constant, "the literal of `meta.precedence_groups(.{ … })`, never evaluated", "P0"),
    row("gpu", ItemKind::Marks, "marks", "P10"),
];

pub fn item_row(name: &str) -> Option<&'static ItemRow> {
    ITEMS.iter().find(|row| row.name == name || (row.name == "gpu" && name.starts_with("gpu_")))
}

// ------------------------------------------------------------------------------------------------------- intrinsics

/// A scalar intrinsic's operation, `<scalar>.<opcode>` of COMPILER_SPEC, Intrinsics: each a row of nya IR's opcode
/// table by the same name, which the lowering maps one to one.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Operation {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    BitAnd,
    BitOr,
    BitXor,
    Equal,
    NotEqual,
    CompareLess,
    CompareLessEqual,
    CompareGreater,
    CompareGreaterEqual,
    Convert,
}

impl Operation {
    pub const ALL: &[Operation] = &[
        Self::Add,
        Self::Subtract,
        Self::Multiply,
        Self::Divide,
        Self::Remainder,
        Self::BitAnd,
        Self::BitOr,
        Self::BitXor,
        Self::Equal,
        Self::NotEqual,
        Self::CompareLess,
        Self::CompareLessEqual,
        Self::CompareGreater,
        Self::CompareGreaterEqual,
        Self::Convert,
    ];

    /// The opcode's name in nya IR's table.
    pub fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Multiply => "multiply",
            Self::Divide => "divide",
            Self::Remainder => "remainder",
            Self::BitAnd => "bit_and",
            Self::BitOr => "bit_or",
            Self::BitXor => "bit_xor",
            Self::Equal => "equal",
            Self::NotEqual => "not_equal",
            Self::CompareLess => "compare_less",
            Self::CompareLessEqual => "compare_less_equal",
            Self::CompareGreater => "compare_greater",
            Self::CompareGreaterEqual => "compare_greater_equal",
            Self::Convert => "convert",
        }
    }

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

    /// Whether the scalar takes the operation: arithmetic, bitwise and order on integers, `==` and `!=` on `b8` too,
    /// R-030.
    fn takes(self, scalar: Scalar) -> bool {
        scalar.is_integer() || matches!(self, Self::Equal | Self::NotEqual)
    }
}

/// A scalar intrinsic: its operation over its operand scalar, and for `convert` the target.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Intrinsic {
    pub operation: Operation,
    pub operand: Scalar,
    pub target: Scalar,
}

impl Intrinsic {
    /// The signature its row gives: two operands of the operand scalar, or one for `convert`, and the result, `b8` for
    /// a compare, R-030.
    pub fn signature(self) -> (Vec<Scalar>, Scalar) {
        match self.operation {
            Operation::Convert => (vec![self.operand], self.target),
            operation if operation.is_compare() => (vec![self.operand, self.operand], Scalar::B8),
            _ => (vec![self.operand, self.operand], self.operand),
        }
    }
}

/// Why an intrinsic's name is refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IntrinsicProblem {
    /// No row of the table lists the name.
    Unknown,
    /// The family or opcode is listed but lands at a later phase.
    Later(&'static str),
}

/// The families of the table beside the scalar operations, and the phase each lands.
const FAMILIES: &[(&str, &str)] = &[
    ("atomic.", "P9"),
    ("volatile.", "P8"),
    ("cpu.", "P3"),
    ("meta.", "P5"),
    ("literal.", "P5"),
    ("build.", "P5"),
    ("bench.", "P7"),
    ("gpu.", "P10"),
];

/// The scalar opcodes week 4's intrinsics do not reach yet and the phase each lands: the shifts over R-116's `$U`, the
/// wrapping and checked rows behind R-116 and R-032, `bit_not` behind `~`, and the lossy conversions of `std/convert`.
const OPCODES_LATER: &[(&str, &str)] = &[
    ("add_wrap", "P2"),
    ("subtract_wrap", "P2"),
    ("multiply_wrap", "P2"),
    ("divide_wrap", "P10"),
    ("remainder_wrap", "P10"),
    ("add_overflow", "P3"),
    ("subtract_overflow", "P3"),
    ("multiply_overflow", "P3"),
    ("shift_left", "P5"),
    ("shift_right", "P5"),
    ("bit_not", "P2"),
    ("convert_wrap", "P2"),
    ("convert_round", "P3"),
    ("convert_truncate", "P3"),
    ("convert_saturate", "P2"),
    ("reduce_and", "P3"),
    ("reduce_or", "P3"),
];

/// The scalars `Scalar` does not hold yet and the phase each lands.
const SCALARS_LATER: &[(&str, &str)] = &[("b1", "P3"), ("f16", "P3")];

fn later_scalar_phase(name: &str) -> Option<&'static str> {
    SCALARS_LATER.iter().find(|(later, _)| *later == name).map(|(_, phase)| *phase)
}

/// The phase that brings a type the language names in lowercase, R-210, and the checker does not hold yet: a scalar, a
/// vector or matrix of one, `f32x3`, `f32x4x4`, R-045, or `char`, R-108. `None` for any other name.
pub fn later_type_phase(name: &str) -> Option<&'static str> {
    if let Some(phase) = later_scalar_phase(name) {
        return Some(phase);
    }
    let mut parts = name.split('x');
    let element = parts.next().unwrap_or_default();
    let counts: Vec<&str> = parts.collect();
    let is_counted = matches!(counts.len(), 1 | 2)
        && counts.iter().all(|count| !count.is_empty() && count.bytes().all(|byte| byte.is_ascii_digit()));
    let is_vector = is_counted && (Scalar::from_name(element).is_some() || later_scalar_phase(element).is_some());
    (is_vector || name == "char").then_some("P3")
}

/// The intrinsic an `@intrinsic("name")` names, R-247.
pub fn intrinsic_parse(name: &str) -> Result<Intrinsic, IntrinsicProblem> {
    if let Some((_, phase)) = FAMILIES.iter().find(|(prefix, _)| name.starts_with(prefix)) {
        return Err(IntrinsicProblem::Later(phase));
    }
    let parts: Vec<&str> = name.split('.').collect();
    let scalar_of = |part: &str| match Scalar::from_name(part) {
        Some(scalar) if scalar.is_float() => Err(IntrinsicProblem::Later("P3")),
        Some(scalar) => Ok(scalar),
        None => Err(later_scalar_phase(part).map_or(IntrinsicProblem::Unknown, IntrinsicProblem::Later)),
    };
    match parts.as_slice() {
        [operand, opcode] => {
            let operand = scalar_of(operand)?;
            let Some(operation) = Operation::ALL.iter().copied().find(|operation| operation.name() == *opcode) else {
                return match OPCODES_LATER.iter().find(|(later, _)| later == opcode) {
                    Some((_, phase)) => Err(IntrinsicProblem::Later(phase)),
                    None => Err(IntrinsicProblem::Unknown),
                };
            };
            if operation == Operation::Convert || !operation.takes(operand) {
                return Err(IntrinsicProblem::Unknown);
            }
            Ok(Intrinsic { operation, operand, target: operand })
        }
        [operand, opcode, target] if opcode.starts_with("convert") => {
            let (operand, target) = (scalar_of(operand)?, scalar_of(target)?);
            if *opcode != "convert" {
                let later = OPCODES_LATER.iter().find(|(later, _)| later == opcode);
                return later.map_or(Err(IntrinsicProblem::Unknown), |(_, phase)| Err(IntrinsicProblem::Later(phase)));
            }
            if !operand.is_integer() || !target.is_integer() || operand == target {
                return Err(IntrinsicProblem::Unknown);
            }
            Ok(Intrinsic { operation: Operation::Convert, operand, target })
        }
        _ => Err(IntrinsicProblem::Unknown),
    }
}

const _: () = assert!(size_of::<Scalar>() == 1);
const _: () = assert!(size_of::<Integer>() == 32);
const _: () = assert!(size_of::<Operation>() == 1);
const _: () = assert!(size_of::<Intrinsic>() == 3);

// ------------------------------------------------------------------------------------------------- meta primitives

/// A `meta` primitive P1a reaches, the row `meta` primitives of COMPILER_SPEC, Intrinsics: what `std/meta` declares
/// without a body, and the checker types by its arguments.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Primitive {
    /// `meta.element(pointer, index)`, R-247.
    Element,
}
const _: () = assert!(size_of::<Primitive>() == 1);

/// Each primitive by the name after `meta.`.
const PRIMITIVES: &[(&str, Primitive)] = &[("element", Primitive::Element)];

impl Primitive {
    /// The primitive `@intrinsic("meta.<name>")` names, `None` for another name or one a later phase brings.
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.strip_prefix("meta.")?;
        PRIMITIVES.iter().find(|(known, _)| *known == name).map(|(_, primitive)| *primitive)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literals_fit_their_scalars_only() {
        assert_eq!(integer_literal(Scalar::U8, Integer::positive(255)), Ok(255));
        assert!(integer_literal(Scalar::U8, Integer::positive(256)).is_err());
        assert_eq!(integer_literal(Scalar::S8, Integer::negative(128)), Ok(0x80));
        assert!(integer_literal(Scalar::S8, Integer::positive(128)).is_err());
        assert!(integer_literal(Scalar::U32, Integer::negative(1)).is_err());
        assert_eq!(integer_literal(Scalar::U128, Integer::positive(u128::MAX)), Ok(u128::MAX));
        assert_eq!(integer_literal(Scalar::S128, Integer::negative(1 << 127)), Ok(1 << 127));
        assert!(integer_literal(Scalar::B8, Integer::positive(0)).is_err(), "b8 takes no integer literal");
        let Err(LiteralError::OutOfRange { minimum, maximum }) =
            integer_literal(Scalar::S16, Integer::positive(1 << 20))
        else {
            panic!("out of range")
        };
        assert_eq!((minimum.to_string(), maximum.to_string()), ("-32768".to_owned(), "32767".to_owned()));
    }

    #[test]
    fn numbers_parse_by_r262() {
        assert_eq!(integer_parse(b"1_000"), Ok(Integer::positive(1000)));
        assert_eq!(integer_parse(b"0xFF_ff"), Ok(Integer::positive(0xffff)));
        assert_eq!(integer_parse(b"0o17"), Ok(Integer::positive(15)));
        assert_eq!(integer_parse(b"0b101"), Ok(Integer::positive(5)));
        assert_eq!(integer_parse(b"0"), Ok(Integer::positive(0)));
        assert_eq!(integer_parse(b"0755"), Err(NumberProblem::Malformed(0)));
        assert_eq!(integer_parse(b"0_1"), Err(NumberProblem::Malformed(0)));
        assert_eq!(integer_parse(b"0km"), Err(NumberProblem::Malformed(1)));
        assert_eq!(integer_parse(b"0_"), Err(NumberProblem::Malformed(1)));
        assert_eq!(integer_parse(b"1_km"), Err(NumberProblem::Malformed(1)));
        assert_eq!(integer_parse(b"12km"), Err(NumberProblem::Malformed(2)));
        assert_eq!(integer_parse(b"1__0"), Err(NumberProblem::Malformed(1)));
        assert_eq!(integer_parse(b"1_"), Err(NumberProblem::Malformed(1)));
        assert_eq!(integer_parse(b"0x"), Err(NumberProblem::DigitsMissing));
        assert_eq!(integer_parse(b"1.5"), Err(NumberProblem::Float));
        assert_eq!(integer_parse(b"1e9"), Err(NumberProblem::Float));
        assert_eq!(integer_parse(b"340282366920938463463374607431768211456"), Err(NumberProblem::TooWide));
    }

    #[test]
    fn strings_decode_every_escape_and_refuse_the_rest() {
        assert_eq!(string_decode(br#""a\n\t\0\\\"\'""#), Ok(b"a\n\t\0\\\"'".to_vec()));
        assert_eq!(string_decode(br#""\u{1F600}""#), Ok("\u{1F600}".as_bytes().to_vec()));
        assert_eq!(string_decode(br#""a\q""#), Err(StringProblem::UnknownEscape(2, 2)));
        assert_eq!(string_decode(br#""\u{D800}""#), Err(StringProblem::InvalidScalar(1, 8)));
        assert_eq!(string_decode(br#""\u{}""#), Err(StringProblem::InvalidScalar(1, 4)));
        assert_eq!(string_decode(b"\"ab\xff\""), Err(StringProblem::InvalidUtf8(3)));
        assert_eq!(string_decode(b"\"\\u{e9}\xff\""), Err(StringProblem::InvalidUtf8(7)));
    }

    #[test]
    fn intrinsics_parse_by_their_rows() {
        let add = Intrinsic { operation: Operation::Add, operand: Scalar::U8, target: Scalar::U8 };
        assert_eq!(intrinsic_parse("u8.add"), Ok(add));
        assert_eq!(intrinsic_parse("b8.equal").map(|intrinsic| intrinsic.signature().1), Ok(Scalar::B8));
        assert_eq!(intrinsic_parse("b8.add"), Err(IntrinsicProblem::Unknown), "b8 has no arithmetic");
        assert_eq!(intrinsic_parse("b8.compare_less"), Err(IntrinsicProblem::Unknown), "b8 has no order");
        let widen = Intrinsic { operation: Operation::Convert, operand: Scalar::U8, target: Scalar::U16 };
        assert_eq!(intrinsic_parse("u8.convert.u16"), Ok(widen));
        assert_eq!(intrinsic_parse("u8.frobnicate"), Err(IntrinsicProblem::Unknown));
        assert_eq!(intrinsic_parse("u32.shift_left"), Err(IntrinsicProblem::Later("P5")));
        assert_eq!(intrinsic_parse("f32.float_add"), Err(IntrinsicProblem::Later("P3")));
        assert_eq!(intrinsic_parse("meta.fields"), Err(IntrinsicProblem::Later("P5")));
        assert_eq!(Primitive::parse("meta.element"), Some(Primitive::Element));
        assert_eq!((Primitive::parse("meta.fields"), Primitive::parse("element")), (None, None));
        assert_eq!(intrinsic_parse("u8.convert_wrap.u16"), Err(IntrinsicProblem::Later("P2")));
    }

    #[test]
    fn widening_keeps_every_value() {
        assert!(Scalar::U32.widens_to(Scalar::U64) && Scalar::U32.widens_to(Scalar::S64));
        assert!(!Scalar::U32.widens_to(Scalar::S32) && !Scalar::S8.widens_to(Scalar::U16));
        assert!(!Scalar::U64.widens_to(Scalar::U32) && !Scalar::B8.widens_to(Scalar::U8));
        assert!(Scalar::ALL.iter().all(|scalar| !scalar.widens_to(*scalar)));
        assert!(Scalar::U16.widens_to(Scalar::F32) && Scalar::S32.widens_to(Scalar::F64));
        assert!(!Scalar::S32.widens_to(Scalar::F32) && !Scalar::U64.widens_to(Scalar::F64));
        assert!(Scalar::F32.widens_to(Scalar::F64) && !Scalar::F64.widens_to(Scalar::F32));
        assert!(!Scalar::F32.widens_to(Scalar::S128) && !Scalar::B8.widens_to(Scalar::F64));
    }

    #[test]
    fn a_type_of_a_later_phase_is_named_with_it() {
        for later in ["b1", "f16", "f32x3", "f32x4x4", "b8x64", "b1x8", "char"] {
            assert_eq!(later_type_phase(later), Some("P3"), "{later}");
        }
        for other in ["f32", "u8", "f32x", "x3", "f32x4x4x4", "f32xa", "max", "Pair"] {
            assert_eq!(later_type_phase(other), None, "{other}");
        }
    }

    #[test]
    fn every_row_has_a_phase_and_a_unique_name() {
        for (index, row) in ITEMS.iter().enumerate() {
            assert!(row.phase.starts_with('P'), "{}", row.name);
            assert!(ITEMS[..index].iter().all(|earlier| earlier.name != row.name), "{} twice", row.name);
        }
        assert!(item_row("gpu_layout").is_some_and(|row| row.name == "gpu"));
        assert!(item_row("frobnicate").is_none());
    }
}
