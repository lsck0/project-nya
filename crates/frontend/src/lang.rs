//! Language items and intrinsics, COMPILER_SPEC, Language items: the item table, R-401, each row's name, contract and
//! the phase its check lands; the checks of the rows hello reaches, `void`, `noreturn`, `string` and `precedence`; the
//! scalar intrinsics of R-247 by name; and the native implementation of the scalars' integer literal
//! hook, `IntegerLiteral.from_integer_literal` on each integer scalar, R-310, which the `language_item` fuzz target
//! holds equal to its hand-written oracle.

use std::fmt;

use harness::target::Target;

use crate::syntax::{number_fault, number_radix};

// ------------------------------------------------------------------------------------------------------------ names

/// The first 8 bytes of a name as one integer, a shorter name's filled up with zeros. Two names whose prefixes differ
/// stand in the order of their prefixes, so a search compares names only where the prefixes are equal.
pub(crate) const fn name_prefix(name: &str) -> u64 {
    let bytes = name.as_bytes();
    if let Some(first) = bytes.first_chunk::<8>() {
        return u64::from_be_bytes(*first);
    }
    let mut prefix = [0; 8];
    let mut index = 0;
    while index < bytes.len() {
        prefix[index] = bytes[index];
        index += 1;
    }
    u64::from_be_bytes(prefix)
}

// ---------------------------------------------------------------------------------------------------------- scalars

/// A scalar the checker types, R-030, R-043: `b8`, the integers, and `f32` and `f64`, which float literals take, R-262.
/// `later_type_phase` names the others' phases.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Scalar {
    /// A boolean one bit wide, R-239: a byte alone, packed in a `meta.storage`, R-277.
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
    F32,
    F64,
}

impl Scalar {
    pub const ALL: &[Scalar] = &[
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
        Self::F32,
        Self::F64,
    ];
    pub const INTEGERS: &[Scalar] =
        &[Self::U8, Self::U16, Self::U32, Self::U64, Self::U128, Self::S8, Self::S16, Self::S32, Self::S64, Self::S128];

    /// The `name_prefix` of each scalar's name, in the order of `ALL`.
    const PREFIXES: [u64; Self::ALL.len()] = {
        let mut prefixes = [0; Self::ALL.len()];
        let mut index = 0;
        while index < prefixes.len() {
            prefixes[index] = name_prefix(Self::ALL[index].name());
            index += 1;
        }
        prefixes
    };

    pub const fn name(self) -> &'static str {
        match self {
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
            Self::F32 => "f32",
            Self::F64 => "f64",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let prefix = name_prefix(name);
        let index = Self::PREFIXES.iter().position(|&other| other == prefix)?;
        let scalar = Self::ALL[index];
        (scalar.name() == name).then_some(scalar)
    }

    /// The width in bits.
    pub fn bits(self) -> u32 {
        match self {
            Self::B1 => 1,
            Self::B8 | Self::U8 | Self::S8 => 8,
            Self::U16 | Self::S16 => 16,
            Self::U32 | Self::S32 | Self::F32 => 32,
            Self::U64 | Self::S64 | Self::F64 => 64,
            Self::U128 | Self::S128 => 128,
        }
    }

    pub fn is_integer(self) -> bool {
        !self.is_boolean() && !self.is_float()
    }

    pub fn is_boolean(self) -> bool {
        matches!(self, Self::B1 | Self::B8)
    }

    /// The bytes a value alone takes, R-080.
    pub fn bytes(self) -> u32 {
        self.bits().div_ceil(8)
    }

    pub fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }

    pub fn is_signed(self) -> bool {
        matches!(self, Self::S8 | Self::S16 | Self::S32 | Self::S64 | Self::S128)
    }

    /// The unsigned integer as wide as this integer.
    const fn unsigned(self) -> Self {
        match self {
            Self::S8 => Self::U8,
            Self::S16 => Self::U16,
            Self::S32 => Self::U32,
            Self::S64 => Self::U64,
            Self::S128 => Self::U128,
            _ => self,
        }
    }

    /// Whether every value of `self` converts into `to` exactly, R-031: a wider integer of the same signedness, or an
    /// unsigned integer into a strictly wider signed one, an integer into a float that holds each of its values, `f32`
    /// into `f64`. A boolean widens into nothing here: `b1` to `b8` is R-115's.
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

    /// The integer a value of this integer scalar's bits is.
    pub fn integer(self, bits: u128) -> Integer {
        let is_negative = self.is_signed() && bits >> (self.bits() - 1) & 1 == 1;
        if !is_negative {
            return Integer::positive(bits);
        }
        Integer::negative(bits.wrapping_neg() & u128::MAX >> (128 - self.bits()))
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

// ------------------------------------------------------------------------------------------------- C's number types

/// The bytes of C's `long double`, of whose format nya has no number: `count` of `unit`, which aligns them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LongDouble {
    pub unit: Scalar,
    pub count: u64,
}

/// What a C number type is to nya.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CNumber {
    Scalar(Scalar),
    LongDouble(LongDouble),
}

/// The type C spells `name` on `target`, R-012, R-304, `None` for a name that is no number type of C's. A test holds
/// each to what clang says of the target.
pub fn c_number(target: &Target, name: &str) -> Option<CNumber> {
    let long = if target.c_long_bytes() == 4 { Scalar::S32 } else { Scalar::S64 };
    let scalar = match name {
        "char" if target.char_is_unsigned() => Scalar::U8,
        "char" | "signed char" => Scalar::S8,
        "unsigned char" => Scalar::U8,
        "short" => Scalar::S16,
        "unsigned short" => Scalar::U16,
        "int" => Scalar::S32,
        "unsigned int" => Scalar::U32,
        "long" => long,
        "unsigned long" => long.unsigned(),
        "long long" => Scalar::S64,
        "unsigned long long" => Scalar::U64,
        "float" => Scalar::F32,
        "double" => Scalar::F64,
        "long double" => {
            let unit = if target.c_long_double_bytes() == 8 { Scalar::U64 } else { Scalar::U128 };
            return Some(CNumber::LongDouble(LongDouble { unit, count: 1 }));
        }
        _ => return None,
    };
    Some(CNumber::Scalar(scalar))
}

// ----------------------------------------------------------------------------------------------------------- vectors

/// A built-in vector, or a square matrix as its columns, each a vector of as many lanes, R-045.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Lanes {
    pub lane: Scalar,
    pub count: u8,
    /// 1 for a vector.
    pub columns: u8,
}
const _: () = assert!(size_of::<Lanes>() == 3);

/// The lane counts a vector has, as a name writes them.
const LANE_COUNTS: &[(&str, u8)] = &[("2", 2), ("3", 3), ("4", 4), ("8", 8), ("16", 16), ("32", 32), ("64", 64)];

fn lane_count_parse(written: &str) -> Option<u8> {
    LANE_COUNTS.iter().find(|(name, _)| *name == written).map(|(_, count)| *count)
}

/// The bytes of the widest vector.
const VECTOR_BYTES_MAX: u32 = 64;

/// The type of a type, which the language names, R-210.
pub const TYPE_OF_TYPES: &str = "type";

/// Whether the language itself gives a name to a type, a scalar's, a vector's or `type` itself, which no declaration
/// takes, R-210.
pub fn is_type_name(name: &str) -> bool {
    name == TYPE_OF_TYPES || Scalar::from_name(name).is_some() || Lanes::from_name(name).is_some()
}

impl Lanes {
    pub const fn vector(lane: Scalar, count: u8) -> Self {
        Self { lane, count, columns: 1 }
    }

    /// The type a name of the language names: `f32x3`, or `f32x4x4`, a matrix of an `f32` or `f64`.
    pub fn from_name(name: &str) -> Option<Self> {
        // Most names asked for are no type's, and a vector's ends in its count.
        if !name.ends_with(|last: char| last.is_ascii_digit()) {
            return None;
        }
        let (lane, counts) = name.split_once('x')?;
        let lane = Scalar::from_name(lane).filter(|&lane| lane != Scalar::B1)?;
        Self::from_counts(lane, counts)
    }

    /// The type of lanes of the scalar `lane` that `counts` writes, `3` or `4x4`.
    fn from_counts(lane: Scalar, counts: &str) -> Option<Self> {
        let Some((count, columns)) = counts.split_once('x') else {
            let lanes = Self::vector(lane, lane_count_parse(counts)?);
            return (lanes.bytes() <= VECTOR_BYTES_MAX).then_some(lanes);
        };
        let count = lane_count_parse(count)?;
        let columns = lane_count_parse(columns)?;
        let is_valid = lane.is_float() && columns == count && count <= 4;
        is_valid.then_some(Self { lane, count, columns })
    }

    pub fn is_matrix(self) -> bool {
        self.columns > 1
    }

    /// A matrix's column; a vector's own.
    pub fn column(self) -> Self {
        Self { columns: 1, ..self }
    }

    /// The bytes of a vector or of a column, its size and its alignment, three lanes counted as four.
    pub fn bytes(self) -> u32 {
        self.lane.bytes() * u32::from(self.count).next_power_of_two()
    }
}

impl fmt::Display for Lanes {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}x{}", self.lane, self.count)?;
        if self.is_matrix() { write!(formatter, "x{}", self.columns) } else { Ok(()) }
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

/// The bits of `value` as one of the float type `scalar`, `None` for another scalar and for a value of more bits than
/// the type's precision, which may lie between two of its values.
pub fn integer_as_float(scalar: Scalar, value: Integer) -> Option<u64> {
    let precision = match scalar {
        Scalar::F32 => f32::MANTISSA_DIGITS,
        Scalar::F64 => f64::MANTISSA_DIGITS,
        _ => return None,
    };
    if value.magnitude > 1 << precision {
        return None;
    }
    let sign = u64::from(value.negative) << (scalar.bits() - 1);
    let magnitude = value.magnitude as f64;
    Some(sign | if scalar == Scalar::F32 { u64::from((magnitude as f32).to_bits()) } else { magnitude.to_bits() })
}

/// Why a number token is no integer literal.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NumberProblem {
    /// No literal of R-262, which the parser reports.
    Malformed,
    /// A float, `1.5` or `1e9`.
    Float,
    /// An integer past the 128 bits of the widest scalar: every scalar refuses it.
    TooWide,
}

/// The exact value of an integer token by R-262: decimal without a leading `0` unless it is `0`, or `0x`, `0o` or
/// `0b` digits, `_` only between two digits.
pub fn integer_parse(text: &[u8]) -> Result<Integer, NumberProblem> {
    if let Some(magnitude) = short_integer_parse(text) {
        return Ok(Integer::positive(u128::from(magnitude)));
    }
    if number_fault(text).is_some() {
        return Err(NumberProblem::Malformed);
    }
    let (radix, digits_start) = number_radix(text);
    let is_float = |byte: &u8| *byte == b'.' || matches!((radix, byte), (10, b'e' | b'E') | (16, b'p' | b'P'));
    if text.iter().any(is_float) {
        return Err(NumberProblem::Float);
    }
    let mut magnitude: u128 = 0;
    let mut too_wide = false;
    for digit in text[digits_start..].iter().filter_map(|byte| char::from(*byte).to_digit(radix)) {
        match magnitude.checked_mul(u128::from(radix)).and_then(|shifted| shifted.checked_add(u128::from(digit))) {
            Some(next) => magnitude = next,
            None => too_wide = true,
        }
    }
    if too_wide { Err(NumberProblem::TooWide) } else { Ok(Integer::positive(magnitude)) }
}

/// The value of an integer token that 64 bits hold, read in one pass; `None` for any other token.
fn short_integer_parse(text: &[u8]) -> Option<u64> {
    let (radix, digits_start) = number_radix(text);
    let digits = &text[digits_start..];
    let has_leading_zero = radix == 10 && digits.len() > 1 && digits[0] == b'0';
    if has_leading_zero {
        return None;
    }
    let mut magnitude = 0u64;
    let mut is_after_digit = false;
    for &byte in digits {
        if byte == b'_' && is_after_digit {
            is_after_digit = false;
            continue;
        }
        let digit = char::from(byte).to_digit(radix)?;
        magnitude = magnitude.checked_mul(u64::from(radix))?.checked_add(u64::from(digit))?;
        is_after_digit = true;
    }
    is_after_digit.then_some(magnitude)
}

// --------------------------------------------------------------------------------------------------- string literal

/// Why a string literal's text is refused, R-106, at a byte offset in the token. `BlankBeforeLineEnd` is a `\` with only
/// spaces or tabs before its line's end: the offset of the `\` and the count of those blanks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StringProblem {
    /// A `\` followed by no escape of R-106; the offset and the escape's length.
    UnknownEscape(u32, u32),
    /// A `\u{...}` that is no Unicode scalar value.
    InvalidScalar(u32, u32),
    /// Bytes that are no UTF-8.
    InvalidUtf8(u32),
    BlankBeforeLineEnd(u32, u32),
}

/// The bytes of a `"..."` token, its quotes stripped and its escapes of R-106 applied: `\n`, `\t`, `\0`, `\\`, `\"`,
/// `\'`, `\u{...}` and the `\` that joins a line with the next. A line break is a `\n` in a file of `\r\n` too. The
/// result is valid UTF-8 or a problem.
pub fn string_decode(token: &[u8]) -> Result<Vec<u8>, StringProblem> {
    let mut bytes = Vec::with_capacity(token.len());
    string_decode_into(token, &mut bytes)?;
    Ok(bytes)
}

/// `string_decode` behind what `bytes` holds, which a problem leaves as it was.
pub fn string_decode_into(token: &[u8], bytes: &mut Vec<u8>) -> Result<(), StringProblem> {
    let start = bytes.len();
    let decoded = string_pieces_read(token, |piece| bytes.extend_from_slice(piece.as_bytes()));
    if decoded.is_err() {
        bytes.truncate(start);
    }
    decoded
}

/// A `"..."` token's text, `string_decode`'s bytes: what a name or a path written as a literal says.
pub fn string_text(token: &[u8]) -> Result<String, StringProblem> {
    let mut text = String::with_capacity(token.len());
    string_pieces_read(token, |piece| text.push_str(piece))?;
    Ok(text)
}

/// Why a `"..."` token has no text, `None` for one that has.
pub fn string_problem(token: &[u8]) -> Option<StringProblem> {
    string_pieces_read(token, |_| {}).err()
}

/// Gives `piece_write` the text of a `"..."` token, a run without escapes or one escape's character at a time. A wrong
/// escape is the problem even behind bytes that are no UTF-8.
fn string_pieces_read<PieceWrite>(token: &[u8], mut piece_write: PieceWrite) -> Result<(), StringProblem>
where
    PieceWrite: FnMut(&str),
{
    let inner = token.get(1..token.len().saturating_sub(1)).unwrap_or_default();
    let mut invalid = None;
    let mut index = 0;
    while index < inner.len() {
        let run_ends = |at: &usize| inner[*at] == b'\\' || breaks_line_in_two_bytes(&inner[*at..]);
        let run_end = (index..inner.len()).find(run_ends).unwrap_or(inner.len());
        match std::str::from_utf8(&inner[index..run_end]) {
            Ok(run) => piece_write(run),
            Err(error) if invalid.is_none() => {
                invalid = Some(StringProblem::InvalidUtf8(token_offset(index + error.valid_up_to())));
            }
            Err(_) => {}
        }
        index = run_end;
        if breaks_line_in_two_bytes(&inner[index..]) {
            index += 1;
        } else if let Some(length) = line_join_length(&inner[index..], token_offset(index))? {
            index += length;
        } else if index < inner.len() {
            let escape = escape_read(&inner[index..], token_offset(index))?;
            piece_write(escape.character.encode_utf8(&mut [0; 4]));
            index += escape.length as usize;
        }
    }
    invalid.map_or(Ok(()), Err)
}

/// The offset in its token of a byte of the text between the quotes.
fn token_offset(index: usize) -> u32 {
    source_length(index) + 1
}

fn source_length(length: usize) -> u32 {
    u32::try_from(length).expect("a source is under 4 GiB")
}

/// An escape of R-106: what it stands for, and how many bytes write it.
struct Escape {
    character: char,
    length: u32,
}

/// The escape `text` starts with, which stands at `offset` in its token.
fn escape_read(text: &[u8], offset: u32) -> Result<Escape, StringProblem> {
    let character = match text.get(1) {
        Some(b'n') => '\n',
        Some(b't') => '\t',
        Some(b'0') => '\0',
        Some(b'\\') => '\\',
        Some(b'"') => '"',
        Some(b'\'') => '\'',
        Some(b'u') => return scalar_escape_read(text, offset),
        Some(&other) => return Err(StringProblem::UnknownEscape(offset, 1 + utf8_width(other))),
        None => return Err(StringProblem::UnknownEscape(offset, 1)),
    };
    Ok(Escape { character, length: 2 })
}

/// The bytes of the `\` that joins a line with the next, of the line break behind it and of the blanks the next line
/// starts with; `None` for a text that starts with no such `\`.
fn line_join_length(text: &[u8], offset: u32) -> Result<Option<usize>, StringProblem> {
    let Some(behind) = text.strip_prefix(b"\\") else { return Ok(None) };
    let blanks = blank_count(behind);
    let line_end = &behind[blanks..];
    let break_length = match line_end {
        [b'\n', ..] => 1,
        [b'\r', b'\n', ..] => 2,
        _ => return Ok(None),
    };
    if blanks > 0 {
        return Err(StringProblem::BlankBeforeLineEnd(offset, source_length(blanks)));
    }
    Ok(Some(1 + break_length + blank_count(&line_end[break_length..])))
}

/// How many spaces and tabs a text starts with.
fn blank_count(text: &[u8]) -> usize {
    text.iter().take_while(|&&byte| matches!(byte, b' ' | b'\t')).count()
}

/// The `\u{...}` that `text` starts with.
fn scalar_escape_read(text: &[u8], offset: u32) -> Result<Escape, StringProblem> {
    let unknown = StringProblem::UnknownEscape(offset, 2);
    if text.get(2) != Some(&b'{') {
        return Err(unknown);
    }
    let close = text.iter().position(|&byte| byte == b'}').ok_or(unknown)?;
    let digits = &text[3..close];
    let length = source_length(close + 1);
    let invalid = StringProblem::InvalidScalar(offset, length);
    if !(1..=6).contains(&digits.len()) {
        return Err(invalid);
    }
    let scalar = hexadecimal_value(digits).ok_or(invalid)?;
    let character = char::from_u32(scalar).ok_or(invalid)?;
    Ok(Escape { character, length })
}

/// Whether a text starts with the `\r` of a `\r\n`, of which only the `\n` is part of a literal.
fn breaks_line_in_two_bytes(text: &[u8]) -> bool {
    text.starts_with(b"\r\n")
}

/// The value of at most eight hexadecimal digits, `None` where a byte is none.
fn hexadecimal_value(digits: &[u8]) -> Option<u32> {
    digits.iter().try_fold(0, |value, &byte| Some(value << 4 | char::from(byte).to_digit(16)?))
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

// ------------------------------------------------------------------------------------------------------- C symbols

/// The symbol of the C `main` the compiler emits around a program's own.
pub const C_MAIN_SYMBOL: &str = "main";
/// The prefix LLVM keeps for its intrinsics.
pub const LLVM_RESERVED_PREFIX: &str = "llvm.";

/// The prefix of the symbols codegen names itself.
pub const NYA_RESERVED_PREFIX: &str = "__nya_";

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
    if symbol.starts_with(NYA_RESERVED_PREFIX) {
        return Some("the compiler keeps the prefix `__nya_` for its own functions");
    }
    if symbol == C_MAIN_SYMBOL {
        return Some("it is the C `main` the compiler writes around the program's own");
    }
    // `<scope path>.<name>(<parameter types>) -> <result type>`, R-025.
    symbol.contains(['(', ')']).then_some("a parenthesis stands in the stable symbols of nya functions alone")
}

// ------------------------------------------------------------------------------------------------ character literal

/// Why a character literal's text is refused, R-100, each by its byte offset in the token and its length: `PastAscii` is a
/// `\x` without two hexadecimal digits up to `7F`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CharacterProblem {
    Empty,
    SeveralCharacters,
    UnknownEscape(u32, u32),
    PastAscii(u32, u32),
    InvalidScalar(u32, u32),
    InvalidUtf8(u32),
}

impl From<StringProblem> for CharacterProblem {
    fn from(problem: StringProblem) -> Self {
        match problem {
            StringProblem::UnknownEscape(offset, length) => Self::UnknownEscape(offset, length),
            StringProblem::InvalidScalar(offset, length) => Self::InvalidScalar(offset, length),
            // A character joins no lines, so its `\` is an escape it does not have.
            StringProblem::BlankBeforeLineEnd(offset, blanks) => Self::UnknownEscape(offset, 1 + blanks),
            StringProblem::InvalidUtf8(offset) => Self::InvalidUtf8(offset),
        }
    }
}

/// The character of a `'...'` token, R-100: one Unicode scalar value as written, an escape of R-106, or `\x00` to
/// `\x7F`.
pub fn character_decode(token: &[u8]) -> Result<char, CharacterProblem> {
    let inner = token.get(1..token.len().saturating_sub(1)).unwrap_or_default();
    if inner.is_empty() {
        return Err(CharacterProblem::Empty);
    }
    if inner[0] == b'\\' {
        let escape = if inner.get(1) == Some(&b'x') { ascii_escape_read(inner)? } else { escape_read(inner, 1)? };
        return if escape.length as usize == inner.len() {
            Ok(escape.character)
        } else {
            Err(CharacterProblem::SeveralCharacters)
        };
    }
    let text =
        std::str::from_utf8(inner).map_err(|error| CharacterProblem::InvalidUtf8(token_offset(error.valid_up_to())))?;
    let mut characters = text.chars();
    match characters.next() {
        Some(character) if characters.as_str().is_empty() => Ok(character),
        _ => Err(CharacterProblem::SeveralCharacters),
    }
}

/// The hash of a `case` of a string `switch`, R-111, which `bytes_hash` of `language/core.nl` computes alike for the text
/// it looks up: FNV-1a over 32 bits.
pub fn string_case_hash(case: &[u8]) -> u32 {
    const OFFSET_BASIS: u32 = 0x811C_9DC5;
    const PRIME: u32 = 0x0100_0193;
    case.iter().fold(OFFSET_BASIS, |hash, &byte| (hash ^ u32::from(byte)).wrapping_mul(PRIME))
}

/// The escape `\x00` to `\x7F` that a character literal's inner text starts with.
fn ascii_escape_read(inner: &[u8]) -> Result<Escape, CharacterProblem> {
    const DIGITS_END: usize = 4;
    let refused = CharacterProblem::PastAscii(1, source_length(inner.len().min(DIGITS_END)));
    let digits = inner.get(2..DIGITS_END).ok_or(refused)?;
    let character = hexadecimal_value(digits).and_then(char::from_u32).filter(char::is_ascii).ok_or(refused)?;
    Ok(Escape { character, length: source_length(DIGITS_END) })
}

/// A character as a literal writes it, an escape for one that has no glyph of its own.
pub fn character_written(character: char) -> String {
    let escaped = match character {
        '\0' => "\\0".to_owned(),
        '\n' => "\\n".to_owned(),
        '\t' => "\\t".to_owned(),
        '\\' => "\\\\".to_owned(),
        '\'' => "\\'".to_owned(),
        ' '..='~' => character.to_string(),
        // Rust escapes what is not printable as `\u{...}`, and `\r`, which nya has no escape for.
        '\r' => "\\u{d}".to_owned(),
        _ => character.escape_debug().to_string(),
    };
    format!("'{escaped}'")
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
    row("branch", ItemKind::Type, "union with `.proceed: T` and `.stop: R`", "P5"),
    row("option", ItemKind::Type, "union `some` (`@implicit`), `none`, in this order", "P1b"),
    row("result", ItemKind::Type, "union `value` (`@implicit`), `error`", "P5"),
    row("error", ItemKind::Type, "struct; every error union converts to it", "P6"),
    row("trace", ItemKind::Type, "struct of the ring index and generation, R-242", "P10"),
    row("string", ItemKind::Type, "struct of a `*u8` start and a `meta.Count` count, valid UTF-8, R-107", "P0"),
    row("string_switch", ItemKind::Function, "`fn(String, cases: String, longest: u64, Slice(*u32)) -> u32`", "P3"),
    row("c_longdouble", ItemKind::Type, "struct of one field, `meta.c_type(\"long double\")`", "P8"),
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
    row("test_tag", ItemKind::Type, "tag struct without fields", "P7"),
    row("tag_key", ItemKind::Type, "tag struct without fields", "P6"),
    row("precedence", ItemKind::Constant, "the literal of `meta.precedence_groups(.{ ... })`, never evaluated", "P0"),
    row("gpu", ItemKind::Marks, "marks", "P10"),
];

pub fn item_row(name: &str) -> Option<&'static ItemRow> {
    ITEMS.iter().find(|row| row.name == name || (row.name == "gpu" && name.starts_with("gpu_")))
}

// ------------------------------------------------------------------------------------------------------- intrinsics

/// A scalar intrinsic's operation, `<scalar>.<opcode>` of COMPILER_SPEC, Intrinsics: each a row of nya IR's opcode
/// table by the same name, which the lowering maps one to one, but `Negate`, the difference of zero and a signed
/// integer, which `subtract` gives.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Operation {
    Add,
    Subtract,
    Multiply,
    Divide,
    Remainder,
    AddWrap,
    SubtractWrap,
    MultiplyWrap,
    BitAnd,
    BitOr,
    BitXor,
    BitNot,
    Equal,
    NotEqual,
    CompareLess,
    CompareLessEqual,
    CompareGreater,
    CompareGreaterEqual,
    ShiftLeft,
    ShiftRight,
    Negate,
    FloatAdd,
    FloatSubtract,
    FloatMultiply,
    FloatDivide,
    FloatMultiplyAdd,
    FloatNegate,
    Convert,
    ConvertWrap,
    ConvertRound,
    ConvertTruncate,
    ConvertSaturate,
}

impl Operation {
    pub const ALL: &[Operation] = &[
        Self::Add,
        Self::Subtract,
        Self::Multiply,
        Self::Divide,
        Self::Remainder,
        Self::AddWrap,
        Self::SubtractWrap,
        Self::MultiplyWrap,
        Self::BitAnd,
        Self::BitOr,
        Self::BitXor,
        Self::BitNot,
        Self::Equal,
        Self::NotEqual,
        Self::CompareLess,
        Self::CompareLessEqual,
        Self::CompareGreater,
        Self::CompareGreaterEqual,
        Self::ShiftLeft,
        Self::ShiftRight,
        Self::Negate,
        Self::FloatAdd,
        Self::FloatSubtract,
        Self::FloatMultiply,
        Self::FloatDivide,
        Self::FloatMultiplyAdd,
        Self::FloatNegate,
        Self::Convert,
        Self::ConvertWrap,
        Self::ConvertRound,
        Self::ConvertTruncate,
        Self::ConvertSaturate,
    ];

    /// The opcode's name in nya IR's table.
    pub fn name(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Subtract => "subtract",
            Self::Multiply => "multiply",
            Self::Divide => "divide",
            Self::Remainder => "remainder",
            Self::AddWrap => "add_wrap",
            Self::SubtractWrap => "subtract_wrap",
            Self::MultiplyWrap => "multiply_wrap",
            Self::BitAnd => "bit_and",
            Self::BitOr => "bit_or",
            Self::BitXor => "bit_xor",
            Self::BitNot => "bit_not",
            Self::Equal => "equal",
            Self::NotEqual => "not_equal",
            Self::CompareLess => "compare_less",
            Self::CompareLessEqual => "compare_less_equal",
            Self::CompareGreater => "compare_greater",
            Self::CompareGreaterEqual => "compare_greater_equal",
            Self::ShiftLeft => "shift_left",
            Self::ShiftRight => "shift_right",
            Self::Negate => "negate",
            Self::FloatAdd => "float_add",
            Self::FloatSubtract => "float_subtract",
            Self::FloatMultiply => "float_multiply",
            Self::FloatDivide => "float_divide",
            Self::FloatMultiplyAdd => "float_multiply_add",
            Self::FloatNegate => "float_negate",
            Self::Convert => "convert",
            Self::ConvertWrap => "convert_wrap",
            Self::ConvertRound => "convert_round",
            Self::ConvertTruncate => "convert_truncate",
            Self::ConvertSaturate => "convert_saturate",
        }
    }

    /// Whether the operation takes one operand of one class into another, its name holding both.
    pub fn is_conversion(self) -> bool {
        matches!(
            self,
            Self::Convert | Self::ConvertWrap | Self::ConvertRound | Self::ConvertTruncate | Self::ConvertSaturate
        )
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

    /// Whether the operation is a shift, whose count is of any unsigned scalar and never joins the shifted value,
    /// R-116.
    pub fn is_shift(self) -> bool {
        matches!(self, Self::ShiftLeft | Self::ShiftRight)
    }

    /// The operands of the operation, each of its operand scalar but a shift's count.
    pub fn operand_count(self) -> usize {
        match self {
            Self::BitNot | Self::Negate | Self::FloatNegate => 1,
            Self::FloatMultiplyAdd => 3,
            operation if operation.is_conversion() => 1,
            _ => 2,
        }
    }

    /// Whether the operation is IEEE 754 arithmetic, whose rows the integers have others for.
    fn is_float_arithmetic(self) -> bool {
        matches!(
            self,
            Self::FloatAdd
                | Self::FloatSubtract
                | Self::FloatMultiply
                | Self::FloatDivide
                | Self::FloatMultiplyAdd
                | Self::FloatNegate
        )
    }

    /// Whether the scalar takes the operation, no conversion: arithmetic, bitwise and order on integers, `negate` on
    /// signed ones, IEEE 754 arithmetic and order on floats, R-116, `==` and `!=` on `b8` too, R-030.
    fn takes(self, scalar: Scalar) -> bool {
        match self {
            Self::Equal | Self::NotEqual => true,
            _ if self.is_compare() => scalar.is_integer() || scalar.is_float(),
            _ if self.is_float_arithmetic() => scalar.is_float(),
            Self::Negate => scalar.is_signed(),
            _ => scalar.is_integer(),
        }
    }

    /// Whether the conversion takes one scalar into another, R-031: `convert` between any two numbers, checked,
    /// `convert_wrap` into a narrower integer or one of the other signedness, `convert_round` into a float or from one,
    /// `convert_truncate` from a float into an integer and `convert_saturate` into an integer.
    fn converts(self, from: Scalar, to: Scalar) -> bool {
        let numbers = [from, to].iter().all(|scalar| scalar.is_integer() || scalar.is_float());
        numbers
            && from != to
            && match self {
                Self::ConvertWrap => from.is_integer() && to.is_integer() && to.bits() <= from.bits(),
                Self::ConvertRound => from.is_float() || to.is_float(),
                Self::ConvertTruncate => from.is_float() && to.is_integer(),
                Self::ConvertSaturate => to.is_integer(),
                _ => self == Self::Convert,
            }
    }
}

/// A scalar intrinsic: its operation over its operand scalar, and for a conversion the target.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Intrinsic {
    pub operation: Operation,
    pub operand: Scalar,
    pub target: Scalar,
}

impl Intrinsic {
    /// The signature its row gives: its operands, each of the operand scalar, and the result, the target of a
    /// conversion and `b8` for a compare, R-030. A shift's count stands as the operand scalar, though a use may give it
    /// any unsigned one, R-116: who needs the count's own scalar reads it from the count.
    pub fn signature(self) -> (Vec<Scalar>, Scalar) {
        (vec![self.operand; self.operation.operand_count()], self.result())
    }

    /// The scalar its row gives, `b8` for a compare.
    pub fn result(self) -> Scalar {
        if self.operation.is_compare() { Scalar::B8 } else { self.target }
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

/// The scalar opcodes no intrinsic reaches yet and the phase each lands: the wrapping division of shaders, R-095, the
/// checked rows behind R-032 and the reductions.
const OPCODES_LATER: &[(&str, &str)] = &[
    ("divide_wrap", "P10"),
    ("remainder_wrap", "P10"),
    ("add_overflow", "P3"),
    ("subtract_overflow", "P3"),
    ("multiply_overflow", "P3"),
    ("reduce_and", "P3"),
    ("reduce_or", "P3"),
];

/// The scalars `Scalar` does not hold yet and the phase each lands.
const SCALARS_LATER: &[(&str, &str)] = &[("f16", "P3")];

fn later_scalar_phase(name: &str) -> Option<&'static str> {
    SCALARS_LATER.iter().find(|(later, _)| *later == name).map(|(_, phase)| *phase)
}

/// The phase that brings a type the language names in lowercase, R-210, and the checker does not hold yet: `f16` and
/// its vectors, R-199, or `type` itself, R-074. `None` for any other name.
pub fn later_type_phase(name: &str) -> Option<&'static str> {
    if let Some(phase) = later_scalar_phase(name) {
        return Some(phase);
    }
    // Two bytes a lane, so an `f16` vector has the counts of a `u16` one.
    let vector_phase = name.split_once('x').and_then(|(lane, count)| {
        let phase = later_scalar_phase(lane)?;
        Lanes::from_counts(Scalar::U16, count).map(|_| phase)
    });
    vector_phase.or((name == "type").then_some("P3"))
}

/// The marks of R-073's list that no declaration, field or variant takes yet, and the phase each lands with the
/// requirement that gives it meaning. `@single` and `@override_syntax` stand after a scope line, never here.
const MARKS_LATER: &[(&str, &str)] = &[
    ("implicit", "P2"),
    ("align", "P3"),
    ("layout", "P3"),
    ("check", "P5"),
    ("inline", "P5"),
    ("allocates", "P6"),
    ("must_use", "P6"),
    ("not", "P6"),
    ("crash_handler", "P7"),
    ("deprecated", "P7"),
    ("serialized", "P7"),
    ("trace", "P7"),
    ("c_export", "P8"),
    ("c_promoted", "P8"),
    ("interrupt", "P8"),
    ("naked", "P8"),
    ("section", "P8"),
    ("link_sized", "P9"),
    ("synchronizes", "P9"),
    ("debug_info", "P10"),
];

/// The functions of `std/meta` over declarations, R-175, that P5 brings beside `meta.tagged`.
pub(crate) const META_FUNCTIONS_LATER: &[&str] = &["tagged_in", "declaration", "tags"];

/// The phase that brings a mark of the compiler's list, R-073; `None` for one that is read and for any other name.
pub fn later_mark_phase(name: &str) -> Option<&'static str> {
    MARKS_LATER.iter().find(|(later, _)| *later == name).map(|(_, phase)| *phase)
}

/// The intrinsic an `@intrinsic("name")` names, R-247.
pub fn intrinsic_parse(name: &str) -> Result<Intrinsic, IntrinsicProblem> {
    if let Some((_, phase)) = FAMILIES.iter().find(|(prefix, _)| name.starts_with(prefix)) {
        return Err(IntrinsicProblem::Later(phase));
    }
    let (operand, rest) = name.split_once('.').ok_or(IntrinsicProblem::Unknown)?;
    let Some((opcode, target)) = rest.split_once('.') else { return scalar_operation_parse(operand, rest) };
    if target.contains('.') || !opcode.starts_with("convert") {
        return Err(IntrinsicProblem::Unknown);
    }
    let (operand, target) = (intrinsic_scalar_parse(operand)?, intrinsic_scalar_parse(target)?);
    let mut conversions = Operation::ALL.iter().copied().filter(|operation| operation.is_conversion());
    conversions
        .find(|operation| operation.name() == opcode && operation.converts(operand, target))
        .map(|operation| Intrinsic { operation, operand, target })
        .ok_or(IntrinsicProblem::Unknown)
}

/// `<scalar>.<opcode>`, no conversion.
fn scalar_operation_parse(operand: &str, opcode: &str) -> Result<Intrinsic, IntrinsicProblem> {
    let operand = intrinsic_scalar_parse(operand)?;
    let Some(operation) = Operation::ALL.iter().copied().find(|operation| operation.name() == opcode) else {
        let later = OPCODES_LATER.iter().find(|(later, _)| *later == opcode);
        return Err(later.map_or(IntrinsicProblem::Unknown, |(_, phase)| IntrinsicProblem::Later(phase)));
    };
    if operation.is_conversion() || !operation.takes(operand) {
        return Err(IntrinsicProblem::Unknown);
    }
    Ok(Intrinsic { operation, operand, target: operand })
}

fn intrinsic_scalar_parse(name: &str) -> Result<Scalar, IntrinsicProblem> {
    match Scalar::from_name(name) {
        // `b1`'s operators are `b8`'s, R-115.
        Some(Scalar::B1) => Err(IntrinsicProblem::Later("P2")),
        Some(scalar) => Ok(scalar),
        None => Err(later_scalar_phase(name).map_or(IntrinsicProblem::Unknown, IntrinsicProblem::Later)),
    }
}

/// A `meta` primitive P1b reaches, the row `meta` primitives of COMPILER_SPEC, Intrinsics, or a compile time type of
/// the row below it: what `std/meta` declares without a body, and the checker answers. `meta.c_union_read(T, value)`,
/// R-227, is `CUnionRead`, and `c_fn(fn(...) -> R)`, the address of a C function, a type which `language/core`
/// declares, R-201, is `CFunction`, as `meta.c_type` is `CType` there; `file.embed(path)`, R-105, which `std/file`
/// declares, is `Embed`, and `gpu.spirv(entry)`, R-093, which `std/gpu` declares, `Spirv`.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Primitive {
    /// `meta.storage(T, count)`, room for `count` values, a type, R-277.
    Storage,
    /// `meta.storage_start(storage)`, the pointer to a storage's first element, R-277.
    StorageStart,
    /// `meta.storage_bit(storage, index)`, a `b1` of a packed storage, R-277.
    StorageBit,
    /// `meta.storage_bit_set(storage, index, value)`, R-277.
    StorageBitSet,
    /// `meta.storage_literal(T, literal)`, R-280.
    StorageLiteral,
    /// `meta.element(pointer, index)`, R-247.
    Element,
    Address,
    TypeInfo,
    Tagged,
    PointerCast,
    /// `meta.dangling(P)`, an aligned pointer that is never read, R-277.
    Dangling,
    /// `meta.zero(T)`, R-117.
    Zero,
    /// `meta.default(T)`, R-117.
    Default,
    /// `meta.bytes(&value)`, R-331.
    Bytes,
    /// `meta.bytes_mut(&mut value)`, R-331.
    BytesMut,
    /// `meta.size_of(T)`, R-330.
    SizeOf,
    /// `meta.align_of(T)`, R-330.
    AlignOf,
    /// `meta.enum_value(value)`, R-037.
    EnumValue,
    /// `meta.values(E)`, R-037.
    Values,
    /// `meta.kind(T)`, read by `requires`, R-277.
    Kind,
    /// `meta.tag_find(T, Tag)`, R-175.
    TagFind,
    /// `meta.require(condition, help)`, an entry of a `requires` with the help its failure prints, R-082.
    Require,
    /// `meta.trap(kind, message)`, R-121.
    Trap,
    CUnionRead,
    CFunction,
    CType,
    Embed,
    Spirv,
    /// A type whose values exist at compile time alone, `meta.Code` and its like.
    Handle,
    Count,
    CountOf,
}

/// Each primitive and compile time type by the name after `meta.`.
const PRIMITIVES: &[(&str, Primitive)] = &[
    ("storage", Primitive::Storage),
    ("storage_start", Primitive::StorageStart),
    ("storage_bit", Primitive::StorageBit),
    ("storage_bit_set", Primitive::StorageBitSet),
    ("storage_literal", Primitive::StorageLiteral),
    ("element", Primitive::Element),
    ("address", Primitive::Address),
    ("type_info", Primitive::TypeInfo),
    ("tagged", Primitive::Tagged),
    ("pointer_cast", Primitive::PointerCast),
    ("dangling", Primitive::Dangling),
    ("zero", Primitive::Zero),
    ("default", Primitive::Default),
    ("bytes", Primitive::Bytes),
    ("bytes_mut", Primitive::BytesMut),
    ("size_of", Primitive::SizeOf),
    ("align_of", Primitive::AlignOf),
    ("enum_value", Primitive::EnumValue),
    ("values", Primitive::Values),
    ("kind", Primitive::Kind),
    ("tag_find", Primitive::TagFind),
    ("require", Primitive::Require),
    ("trap", Primitive::Trap),
    ("c_union_read", Primitive::CUnionRead),
    ("c_fn", Primitive::CFunction),
    ("c_type", Primitive::CType),
    ("Literal", Primitive::Handle),
    ("Code", Primitive::Handle),
    ("Count", Primitive::Count),
    ("count_of", Primitive::CountOf),
];

impl Primitive {
    /// The primitive `@intrinsic("meta.<name>")`, `@intrinsic("file.embed")` or `@intrinsic("gpu.spirv")` names,
    /// `None` for another name or one a later phase brings.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "file.embed" => return Some(Self::Embed),
            "gpu.spirv" => return Some(Self::Spirv),
            _ => {}
        }
        let name = name.strip_prefix("meta.")?;
        PRIMITIVES.iter().find(|(known, _)| *known == name).map(|(_, primitive)| *primitive)
    }
}

/// The kinds of R-121 a program names in `meta.trap`, in its order.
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
    Unreachable,
    Unimplemented,
    Uninitialized,
    Memory,
    OutOfMemory,
    Stack,
    Fault,
}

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

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|kind| kind.name() == name)
    }
}

const _: () = assert!(size_of::<Primitive>() == 1);
const _: () = assert!(size_of::<TrapKind>() == 1);
const _: () = assert!(size_of::<Scalar>() == 1);
const _: () = assert!(size_of::<Integer>() == 32);
const _: () = assert!(size_of::<Operation>() == 1);
const _: () = assert!(size_of::<Intrinsic>() == 3);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exact::Number;

    #[test]
    fn a_scalar_is_found_by_its_whole_name_only() {
        for &scalar in Scalar::ALL {
            assert_eq!(Scalar::from_name(scalar.name()), Some(scalar));
        }
        for name in ["", "u", "u8\0", "u80", "u128_max", "U8", "s128 "] {
            assert_eq!(Scalar::from_name(name), None, "{name}");
        }
    }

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
        for malformed in ["0755", "0_1", "0km", "12km", "1_km", "1__0", "1_", "0_", "0x"] {
            assert_eq!(integer_parse(malformed.as_bytes()), Err(NumberProblem::Malformed), "{malformed}");
        }
        // What 64 bits hold is read in one pass, and what they do not beside it.
        for (text, value) in [
            ("18446744073709551615", u128::from(u64::MAX)),
            ("18446744073709551616", 1 << 64),
            ("0xffff_ffff_ffff_ffff", u128::from(u64::MAX)),
            ("0x0000_0000_0000_0000_0001", 1),
            ("0b1_0", 2),
        ] {
            assert_eq!(integer_parse(text.as_bytes()), Ok(Integer::positive(value)), "{text}");
        }
        assert_eq!(integer_parse(b"0x1.8"), Err(NumberProblem::Malformed));
        assert_eq!(integer_parse(b"1.5"), Err(NumberProblem::Float));
        assert_eq!(integer_parse(b"1e9"), Err(NumberProblem::Float));
        assert_eq!(integer_parse(b"340282366920938463463374607431768211456"), Err(NumberProblem::TooWide));
    }

    #[test]
    fn an_integer_is_the_float_its_literal_is() {
        for scalar in [Scalar::F32, Scalar::F64] {
            for magnitude in [0, 1, 7, 1 << 23, (1 << 24) - 1, 1 << 24, (1 << 53) - 1, 1 << 53] {
                for value in [Integer::positive(magnitude), Integer::negative(magnitude)] {
                    let exact = Number::parse(magnitude.to_string().as_bytes(), value.negative);
                    let exact = exact.and_then(|number| number.float(scalar)).ok();
                    let is_beyond = scalar == Scalar::F32 && magnitude > 1 << 24;
                    assert_eq!(integer_as_float(scalar, value), exact.filter(|_| !is_beyond), "{value} as {scalar}");
                }
            }
        }
        assert_eq!(integer_as_float(Scalar::F64, Integer::positive((1 << 53) + 2)), None);
        assert_eq!(integer_as_float(Scalar::U64, Integer::positive(1)), None);
    }

    #[test]
    fn characters_decode_one_scalar_value_or_escape_and_refuse_the_rest() {
        for (token, character) in [
            ("'a'", 'a'),
            ("'\"'", '"'),
            ("'\u{e9}'", '\u{e9}'),
            ("'\u{1F600}'", '\u{1F600}'),
            (r"'\n'", '\n'),
            (r"'\t'", '\t'),
            (r"'\0'", '\0'),
            (r"'\\'", '\\'),
            (r"'\''", '\''),
            (r#"'\"'"#, '"'),
            (r"'\x00'", '\0'),
            (r"'\x7F'", '\x7F'),
            (r"'\u{41}'", 'A'),
            (r"'\u{10FFFF}'", '\u{10FFFF}'),
        ] {
            assert_eq!(character_decode(token.as_bytes()), Ok(character), "{token}");
        }
        for (token, problem) in [
            ("''", CharacterProblem::Empty),
            ("'ab'", CharacterProblem::SeveralCharacters),
            (r"'\na'", CharacterProblem::SeveralCharacters),
            // One glyph of two scalar values.
            ("'e\u{301}'", CharacterProblem::SeveralCharacters),
            (r"'\q'", CharacterProblem::UnknownEscape(1, 2)),
            (r"'\u41'", CharacterProblem::UnknownEscape(1, 2)),
            (r"'\x80'", CharacterProblem::PastAscii(1, 4)),
            (r"'\x+1'", CharacterProblem::PastAscii(1, 4)),
            (r"'\x7'", CharacterProblem::PastAscii(1, 3)),
            (r"'\u{D800}'", CharacterProblem::InvalidScalar(1, 8)),
            (r"'\u{110000}'", CharacterProblem::InvalidScalar(1, 10)),
        ] {
            assert_eq!(character_decode(token.as_bytes()), Err(problem), "{token}");
        }
        assert_eq!(character_decode(b"'\xff'"), Err(CharacterProblem::InvalidUtf8(1)));
    }

    #[test]
    fn a_written_character_decodes_to_itself() {
        for character in ('\0'..='\u{3000}').chain('\u{D700}'..='\u{E100}').chain('\u{10FF00}'..=char::MAX) {
            let written = character_written(character);
            assert_eq!(character_decode(written.as_bytes()), Ok(character), "{written}");
        }
        assert_eq!(character_written('A'), "'A'");
        assert_eq!(character_written('\r'), r"'\u{d}'");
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
        // A sequence that an escape cuts is no UTF-8, the first such byte is named, and a wrong escape goes before it.
        assert_eq!(string_decode(b"\"a\xc3\\n\xff\""), Err(StringProblem::InvalidUtf8(2)));
        assert_eq!(string_decode(b"\"\xff\\q\""), Err(StringProblem::UnknownEscape(2, 2)));
        assert_eq!(string_decode(br#""\u{41""#), Err(StringProblem::UnknownEscape(1, 2)));
        assert_eq!(string_decode(br#""\u41}""#), Err(StringProblem::UnknownEscape(1, 2)));

        let mut bytes = b"before".to_vec();
        assert_eq!(string_decode_into(br#""a\q""#, &mut bytes), Err(StringProblem::UnknownEscape(2, 2)));
        assert_eq!(bytes, b"before", "a problem leaves the bytes as they were");
        assert_eq!(string_decode_into(br#""\ta""#, &mut bytes), Ok(()));
        assert_eq!(bytes, b"before\ta");
    }

    #[test]
    fn a_line_break_in_a_string_is_one_newline_in_a_file_of_either_line_ending() {
        assert_eq!(string_decode(b"\"one\r\n\r\n two\""), Ok(b"one\n\n two".to_vec()));
        assert_eq!(string_decode(b"\"one\rtwo\r\""), Ok(b"one\rtwo\r".to_vec()), "a `\\r` alone breaks no line");
        assert_eq!(string_decode(b"\"a\r\nb\xff\""), Err(StringProblem::InvalidUtf8(5)), "its place in the file");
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
        let shift = Intrinsic { operation: Operation::ShiftLeft, operand: Scalar::U32, target: Scalar::U32 };
        assert_eq!(intrinsic_parse("u32.shift_left"), Ok(shift));
        assert_eq!(intrinsic_parse("s32.shift_right").map(|intrinsic| intrinsic.operation), Ok(Operation::ShiftRight));
        assert_eq!(intrinsic_parse("f32.shift_left"), Err(IntrinsicProblem::Unknown), "a float has no bits to shift");
        assert_eq!(intrinsic_parse("f32.add"), Err(IntrinsicProblem::Unknown), "a float's row is `float_add`");
        assert_eq!(intrinsic_parse("u32.float_add"), Err(IntrinsicProblem::Unknown), "no integer takes it");
        assert_eq!(intrinsic_parse("f64.remainder"), Err(IntrinsicProblem::Unknown), "floats have no `%`, R-116");
        assert_eq!(intrinsic_parse("b8.bit_not"), Err(IntrinsicProblem::Unknown), "a boolean's `not` is no row, R-101");
        assert_eq!(intrinsic_parse("f32.add_wrap"), Err(IntrinsicProblem::Unknown), "a float never wraps");
        assert_eq!(intrinsic_parse("u32.divide_wrap"), Err(IntrinsicProblem::Later("P10")));
        let signature = |name: &str| intrinsic_parse(name).map(Intrinsic::signature);
        assert_eq!(signature("u32.bit_not"), Ok((vec![Scalar::U32], Scalar::U32)));
        assert_eq!(signature("s64.multiply_wrap"), Ok((vec![Scalar::S64; 2], Scalar::S64)));
        assert_eq!(signature("s64.negate"), Ok((vec![Scalar::S64], Scalar::S64)));
        assert_eq!(intrinsic_parse("u64.negate"), Err(IntrinsicProblem::Unknown), "no unsigned one is negative");
        assert_eq!(intrinsic_parse("f64.negate"), Err(IntrinsicProblem::Unknown), "a float's row is `float_negate`");
        assert_eq!(signature("f32.float_add"), Ok((vec![Scalar::F32; 2], Scalar::F32)));
        assert_eq!(signature("f64.float_negate"), Ok((vec![Scalar::F64], Scalar::F64)));
        assert_eq!(signature("f64.float_multiply_add"), Ok((vec![Scalar::F64; 3], Scalar::F64)));
        assert_eq!(signature("f64.compare_less"), Ok((vec![Scalar::F64; 2], Scalar::B8)));
        assert_eq!(intrinsic_parse("meta.fields"), Err(IntrinsicProblem::Later("P5")));
        assert_eq!(Primitive::parse("meta.element"), Some(Primitive::Element));
        assert_eq!((Primitive::parse("meta.fields"), Primitive::parse("element")), (None, None));
        assert_eq!(signature("s32.convert.f64"), Ok((vec![Scalar::S32], Scalar::F64)));
        assert_eq!(signature("f64.convert_truncate.s32"), Ok((vec![Scalar::F64], Scalar::S32)));
        assert_eq!(signature("f64.convert_round.f32"), Ok((vec![Scalar::F64], Scalar::F32)));
        assert_eq!(signature("s64.convert_saturate.u16"), Ok((vec![Scalar::S64], Scalar::U16)));
        for unknown in ["u8.convert_round.u16", "u8.convert_truncate.u16", "u8.convert_saturate.f32", "b8.convert.f32"]
        {
            assert_eq!(intrinsic_parse(unknown), Err(IntrinsicProblem::Unknown), "{unknown}");
        }
        let wrap = Intrinsic { operation: Operation::ConvertWrap, operand: Scalar::S64, target: Scalar::U64 };
        assert_eq!(intrinsic_parse("s64.convert_wrap.u64"), Ok(wrap));
        assert_eq!(intrinsic_parse("s32.convert_wrap.u64"), Err(IntrinsicProblem::Unknown), "it never widens");
        assert_eq!(wrap.signature(), (vec![Scalar::S64], Scalar::U64));
    }

    #[test]
    fn a_mark_of_a_later_phase_is_named_with_it() {
        assert_eq!((later_mark_phase("align"), later_mark_phase("c_export")), (Some("P3"), Some("P8")));
        for other in ["c_import", "precedence", "c_layuot", "secret"] {
            assert_eq!(later_mark_phase(other), None, "{other}");
        }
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
    fn a_vector_or_matrix_is_named_by_its_lanes() {
        for (name, bytes, columns) in [
            ("f32x3", 16, 1),
            ("u8x64", 64, 1),
            ("s16x32", 64, 1),
            ("f64x8", 64, 1),
            ("u128x3", 64, 1),
            ("b8x2", 2, 1),
            ("f32x4x4", 16, 4),
            ("f64x3x3", 32, 3),
        ] {
            let lanes = Lanes::from_name(name).unwrap_or_else(|| panic!("`{name}` is a type"));
            assert_eq!((lanes.bytes(), lanes.columns, lanes.to_string().as_str()), (bytes, columns, name));
        }
        for other in [
            "u8x128",
            "u16x64",
            "u32x1",
            "f32x5",
            "f32x03",
            "f32x",
            "x3",
            "u32x4x4",
            "f32x2x3",
            "f32x8x8",
            "b1x8",
            "f32x4x4x4",
            "f32",
            "f32x3x",
            "f32x4x5",
        ] {
            assert_eq!(Lanes::from_name(other), None, "{other}");
        }
    }

    #[test]
    fn a_type_of_a_later_phase_is_named_with_it() {
        for later in ["f16", "f16x3", "f16x32"] {
            assert_eq!(later_type_phase(later), Some("P3"), "{later}");
        }
        for other in ["b1", "f32", "u8", "f32x", "x3", "f32x3", "f16x64", "f16x2x2", "f32xa", "max", "Pair", "char"] {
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
