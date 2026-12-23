//! Tokens and the flat lossless tree, COMPILER_SPEC, Pipeline and data structures: the lexer of R-122 and R-262 writes
//! a token kind and a start per token into two parallel arrays, trivia kept, so the tokens' texts give the file back;
//! the parser writes nodes of a kind, a first and last token and two data words, children in `extra`, chains flat and
//! forms by the leading-word rule, R-269, R-270, and never fails.

use std::collections::BTreeMap;
use std::ops::Range;

use harness::log::Level;

use crate::diagnostic::{Applicability, Code, Diagnostic, FileId, Span};

/// One token per 2.5 bytes of source, measured, the arrays' starting capacity.
const BYTES_PER_TOKEN_NUMERATOR: usize = 2;
const BYTES_PER_TOKEN_DENOMINATOR: usize = 5;

/// The longest source a `u32` start can index; a longer one lexes to one `TooLarge` token.
pub const SOURCE_LENGTH_MAX: usize = u32::MAX as usize;

macro_rules! token_kinds {
    (plain { $($plain:ident = $plain_name:literal,)* } keywords { $($keyword:ident = $text:literal,)* }) => {
        /// What a token is, one byte.
        #[repr(u8)]
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum TokenKind {
            $($plain,)*
            $($keyword,)*
        }

        impl TokenKind {
            /// Every reserved word's text, R-122, in declaration order.
            pub const KEYWORD_TEXTS: &[&str] = &[$($text,)*];

            /// The kind's name in dumps: snake case, a keyword as `keyword_<word>`.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$plain => $plain_name,)*
                    $(Self::$keyword => concat!("keyword_", $text),)*
                }
            }

            /// The reserved word `word` spells, R-122.
            #[allow(non_upper_case_globals)] // one constant per kind, under the kind's name
            pub fn keyword(word: &[u8]) -> Option<Self> {
                $(const $keyword: u64 = word_packed($text.as_bytes());)*
                if word.len() > size_of::<u64>() {
                    return None;
                }
                match word_packed(word) {
                    $($keyword => Some(Self::$keyword),)*
                    _ => None,
                }
            }

            pub fn is_keyword(self) -> bool {
                matches!(self, $(Self::$keyword)|*)
            }
        }
    };
}

token_kinds! {
    plain {
        Whitespace = "whitespace",
        Comment = "comment",
        DocComment = "doc_comment",
        FileComment = "file_comment",
        Identifier = "identifier",
        Number = "number",
        String = "string",
        StringUnterminated = "string_unterminated",
        PrefixedString = "prefixed_string",
        PrefixedStringUnterminated = "prefixed_string_unterminated",
        Character = "character",
        CharacterUnterminated = "character_unterminated",
        ParenOpen = "paren_open",
        ParenClose = "paren_close",
        BracketOpen = "bracket_open",
        BracketClose = "bracket_close",
        BraceOpen = "brace_open",
        BraceClose = "brace_close",
        Comma = "comma",
        Semicolon = "semicolon",
        Colon = "colon",
        ColonEqual = "colon_equal",
        Dot = "dot",
        At = "at",
        Hash = "hash",
        Dollar = "dollar",
        Symbol = "symbol",
        Invalid = "invalid",
        InvalidUtf8 = "invalid_utf8",
        TooLarge = "too_large",
        Eof = "eof",
    }
    keywords {
        Scope = "scope",
        Const = "const",
        Let = "let",
        Mut = "mut",
        Pub = "pub",
        Fn = "fn",
        Struct = "struct",
        Union = "union",
        Distinct = "distinct",
        Switch = "switch",
        Case = "case",
        Loop = "loop",
        Limit = "limit",
        Break = "break",
        Continue = "continue",
        Return = "return",
        Defer = "defer",
        Asm = "asm",
        Quote = "quote",
        Requires = "requires",
        Block = "block",
        Enum = "enum",
        As = "as",
        If = "if",
        Else = "else",
        While = "while",
        For = "for",
        In = "in",
        Unroll = "unroll",
        And = "and",
        Or = "or",
        Not = "not",
        Is = "is",
        With = "with",
        Tail = "tail",
        True = "true",
        False = "false",
    }
}

/// The bytes of a word of at most eight, none of them NUL, as one integer, so a word is compared with every keyword
/// at once.
const fn word_packed(word: &[u8]) -> u64 {
    assert!(word.len() <= size_of::<u64>());
    let mut packed = 0;
    let mut index = 0;
    while index < word.len() {
        packed = packed << 8 | word[index] as u64;
        index += 1;
    }
    packed
}

const _: () = assert!(size_of::<TokenKind>() == 1);
const _: () = assert!(size_of::<TokenIndex>() == 4);

const _: () = assert!(size_of::<NodeKind>() == 1);
const _: () = assert!(size_of::<NodeIndex>() == 4);
const _: () = assert!(size_of::<Fixity>() == 4);
const _: () = assert!(size_of::<Shape>() == 1);

impl TokenKind {
    /// What the lexer could not read, each reported by the parser.
    fn is_lex_error(self) -> bool {
        matches!(
            self,
            Self::Invalid
                | Self::InvalidUtf8
                | Self::TooLarge
                | Self::StringUnterminated
                | Self::PrefixedStringUnterminated
                | Self::CharacterUnterminated
        )
    }

    /// Whitespace and comments: kept in the arrays, skipped by the parser.
    pub fn is_trivia(self) -> bool {
        matches!(self, Self::Whitespace | Self::Comment | Self::DocComment | Self::FileComment)
    }

    /// The first token of a declaration with its marks and tags, or the file's end where one may follow.
    fn starts_declaration(self) -> bool {
        matches!(self, Self::Pub | Self::Const | Self::Let | Self::At | Self::Hash | Self::Eof)
    }

    /// A token no source may hold: an unknown character, bytes that are not UTF-8, or an unterminated literal.
    pub fn is_error(self) -> bool {
        matches!(
            self,
            Self::Invalid
                | Self::InvalidUtf8
                | Self::TooLarge
                | Self::StringUnterminated
                | Self::PrefixedStringUnterminated
                | Self::CharacterUnterminated
        )
    }
}

/// A token's position in its file's arrays.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct TokenIndex(pub u32);

/// A file's tokens as two parallel arrays, the last token `Eof` at the source's length. A token's text runs from its
/// start to the next token's start. A source past `SOURCE_LENGTH_MAX` is the one exception: one `TooLarge` token from
/// 0 and `Eof` at `u32::MAX`, its bytes past `u32::MAX` in no token.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Tokens {
    pub kinds: Vec<TokenKind>,
    pub starts: Vec<u32>,
}

impl Tokens {
    /// The number of tokens, `Eof` included.
    pub fn count(&self) -> u32 {
        u32::try_from(self.kinds.len()).unwrap_or(u32::MAX)
    }

    pub fn kind(&self, index: TokenIndex) -> TokenKind {
        self.kinds.get(index.0 as usize).copied().unwrap_or(TokenKind::Eof)
    }

    /// The token's bytes in the source, `Eof`'s empty.
    pub fn range(&self, index: TokenIndex) -> Range<u32> {
        match self.starts.get(index.0 as usize..) {
            Some(&[start, end, ..]) => start..end,
            _ => {
                let end = self.starts.last().copied().unwrap_or(0);
                end..end
            }
        }
    }

    pub fn text<'source>(&self, index: TokenIndex, source: &'source [u8]) -> &'source [u8] {
        let range = self.range(index);
        source.get(range.start as usize..range.end as usize).unwrap_or_default()
    }

    /// The first token at or after `from` that is not trivia; `Eof` ends every file, so one exists.
    pub fn significant(&self, from: TokenIndex) -> TokenIndex {
        let found = self.kinds.iter().skip(from.0 as usize).position(|kind| !kind.is_trivia());
        found.map_or(TokenIndex(self.count().saturating_sub(1)), |offset| TokenIndex(from.0 + offset as u32))
    }

    /// One item per token, `Eof` included, for `-compiler_dump tokens`.
    pub fn items<'tokens, 'source>(&'tokens self, source: &'source [u8]) -> impl Iterator<Item = TokenItem<'source>> {
        let tokens: &'tokens Tokens = self;
        (0..self.count()).map(move |index| {
            let index = TokenIndex(index);
            let range = tokens.range(index);
            TokenItem {
                index,
                kind: tokens.kind(index),
                start: range.start,
                end: range.end,
                text: tokens.text(index, source),
            }
        })
    }
}

/// One token as `-compiler_dump tokens` shows it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct TokenItem<'source> {
    pub index: TokenIndex,
    pub kind: TokenKind,
    pub start: u32,
    pub end: u32,
    pub text: &'source [u8],
}

impl TokenItem<'_> {
    /// The fields of the item's `dump` event, R-336.
    pub fn fields(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::Map::new();
        fields.insert("index".to_owned(), self.index.0.into());
        fields.insert("kind".to_owned(), self.kind.name().into());
        fields.insert("byte_start".to_owned(), self.start.into());
        fields.insert("byte_end".to_owned(), self.end.into());
        fields.insert("text".to_owned(), String::from_utf8_lossy(self.text).into_owned().into());
        fields
    }

    /// The item as one line: index, kind, byte range and the text with control characters escaped.
    pub fn line(&self) -> String {
        let text: String = String::from_utf8_lossy(self.text).escape_debug().collect();
        format!("{} {} {}..{} \"{text}\"", self.index.0, self.kind.name(), self.start, self.end)
    }
}

/// Lexes one file, R-122 and R-262. Never fails: a byte no token takes is an error token, and the texts of all tokens
/// concatenate to `source`, except past `SOURCE_LENGTH_MAX` bytes, which lex to `TooLarge` and `Eof` at `u32::MAX`.
pub fn lex(source: &[u8]) -> Tokens {
    let bytes = source.len() as u64;
    let _span = harness::probe!("lex", bytes);
    let tokens = tokens_scan(source);
    let count = u64::from(tokens.count());
    harness::log!(Level::Debug, "lex.file", bytes, count);
    harness::counter!("lex.tokens", count);
    harness::counter!("lex.bytes", bytes);
    tokens
}

/// The lexer behind `lex`, without its probe.
fn tokens_scan(source: &[u8]) -> Tokens {
    if source.len() > SOURCE_LENGTH_MAX {
        return Tokens { kinds: vec![TokenKind::TooLarge, TokenKind::Eof], starts: vec![0, u32::MAX] };
    }
    let capacity = source.len() * BYTES_PER_TOKEN_NUMERATOR / BYTES_PER_TOKEN_DENOMINATOR + 2;
    let mut tokens = Tokens { kinds: Vec::with_capacity(capacity), starts: Vec::with_capacity(capacity) };
    let mut position = 0;
    while position < source.len() {
        let (kind, end) = token_next(source, position, &tokens.kinds);
        tokens.kinds.push(kind);
        tokens.starts.push(position as u32);
        position = end;
    }
    tokens.kinds.push(TokenKind::Eof);
    tokens.starts.push(source.len() as u32);
    tokens
}

fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

fn is_identifier_continue(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The symbol characters of R-257, whose runs are operator tokens.
fn is_symbol(byte: u8) -> bool {
    matches!(byte, b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>' | b'=' | b'!' | b'?' | b'&' | b'|' | b'^' | b'~')
}

fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// The end of the run from `position` whose bytes `continues` accepts.
fn run_end(source: &[u8], position: usize, continues: impl Fn(u8) -> bool) -> usize {
    source[position..].iter().position(|&byte| !continues(byte)).map_or(source.len(), |offset| position + offset)
}

/// The kind and end of the token starting at `position`; `previous` holds the kinds lexed so far.
fn token_next(source: &[u8], position: usize, previous: &[TokenKind]) -> (TokenKind, usize) {
    let byte = source[position];
    let next = source.get(position + 1).copied();
    match byte {
        b' ' | b'\t' | b'\n' | b'\r' => (TokenKind::Whitespace, run_end(source, position, is_whitespace)),
        b'/' if next == Some(b'/') => comment_scan(source, position),
        b'a'..=b'z' | b'A'..=b'Z' | b'_' => word_scan(source, position),
        b'0'..=b'9' => (TokenKind::Number, number_end(source, position, previous)),
        b'"' => string_scan(source, position + 1, TokenKind::String, TokenKind::StringUnterminated, true),
        b'\'' => character_scan(source, position),
        b'(' => (TokenKind::ParenOpen, position + 1),
        b')' => (TokenKind::ParenClose, position + 1),
        b'[' => (TokenKind::BracketOpen, position + 1),
        b']' => (TokenKind::BracketClose, position + 1),
        b'{' => (TokenKind::BraceOpen, position + 1),
        b'}' => (TokenKind::BraceClose, position + 1),
        b',' => (TokenKind::Comma, position + 1),
        b';' => (TokenKind::Semicolon, position + 1),
        b'@' => (TokenKind::At, position + 1),
        b'#' => (TokenKind::Hash, position + 1),
        b'$' => (TokenKind::Dollar, position + 1),
        b':' if next == Some(b'=') => (TokenKind::ColonEqual, position + 2),
        b':' => match symbol_end(source, position + 1, false) {
            end if end > position + 1 => (TokenKind::Symbol, end),
            end => (TokenKind::Colon, end),
        },
        b'.' if next == Some(b'.') => (TokenKind::Symbol, symbol_end(source, position + 2, true)),
        b'.' => (TokenKind::Dot, position + 1),
        _ if is_symbol(byte) => (TokenKind::Symbol, symbol_end(source, position, false)),
        0x80.. => non_ascii_scan(source, position),
        _ => (TokenKind::Invalid, position + 1),
    }
}

/// `//` to the line's end, the newline left to whitespace: `///` documents the declaration below, `//!` the file.
fn comment_scan(source: &[u8], position: usize) -> (TokenKind, usize) {
    let end = run_end(source, position, |byte| byte != b'\n');
    let kind = match source.get(position + 2) {
        Some(b'/') => TokenKind::DocComment,
        Some(b'!') => TokenKind::FileComment,
        _ => TokenKind::Comment,
    };
    (kind, end)
}

/// An identifier, a reserved word, or a prefixed literal `name"text"`, R-195, when a `"` touches a name.
fn word_scan(source: &[u8], position: usize) -> (TokenKind, usize) {
    let end = run_end(source, position, is_identifier_continue);
    if let Some(keyword) = TokenKind::keyword(&source[position..end]) {
        return (keyword, end);
    }
    if source.get(end) == Some(&b'"') {
        return string_scan(source, end + 1, TokenKind::PrefixedString, TokenKind::PrefixedStringUnterminated, false);
    }
    (TokenKind::Identifier, end)
}

/// R-262's one wide token: digits, letters and `_`, one `.` before a digit or, in a `0x` token, before hexadecimal
/// digits ending in `p` as `0x1.FFFFFEp127` needs, and a sign right after the exponent letter. After a member `.`, a
/// `.` touching its left operand, only decimal digits lex, so `pair.1.2` and `pair. 1.2` are two fields.
fn number_end(source: &[u8], position: usize, previous: &[TokenKind]) -> usize {
    let significant = previous.iter().rposition(|kind| !kind.is_trivia()).map_or(0, |last| last + 1);
    let member = match &previous[..significant] {
        [.., before, TokenKind::Dot] => !before.is_trivia(),
        _ => false,
    };
    if member {
        return run_end(source, position, |byte| byte.is_ascii_digit());
    }
    let hexadecimal = || source[position] == b'0' && matches!(source.get(position + 1), Some(b'x' | b'X'));
    let mut has_dot = false;
    let mut end = position + 1;
    loop {
        end = run_end(source, end, |byte| byte.is_ascii_digit() || is_identifier_continue(byte));
        let joins = match source.get(end) {
            Some(b'.') if !has_dot => {
                has_dot = true;
                source.get(end + 1).is_some_and(u8::is_ascii_digit)
                    || hexadecimal() && hexadecimal_fraction(source, end + 1)
            }
            Some(b'+' | b'-') => {
                let exponent: &[u8] = if hexadecimal() { b"pP" } else { b"eE" };
                exponent.contains(&source[end - 1])
            }
            _ => false,
        };
        if !joins {
            return end;
        }
        end += 1;
    }
}

/// Whether hexadecimal digits from `position` end in the binary exponent `p` or `P`, a hexadecimal float's fraction.
fn hexadecimal_fraction(source: &[u8], position: usize) -> bool {
    let end = run_end(source, position, |byte| byte.is_ascii_hexdigit());
    end > position && matches!(source.get(end), Some(b'p' | b'P'))
}

/// Why a number token is no literal of R-262.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NumberFault {
    /// The byte at this offset is the first one no form of R-262 takes there.
    WrongByte(u32),
    /// A decimal opens with a `0` before another digit, `0755` or `0_755`.
    LeadingZero,
    /// A hexadecimal float without its binary exponent, `0x1.8`.
    ExponentMissing,
    /// The token ends where a digit must follow, `0x` or `1e+`.
    DigitMissing,
}

/// Where a number stands, which decides what its check takes in and what its fix may write.
#[derive(Clone, Copy)]
enum NumberPlace {
    /// Where an operand starts, with the `.` before or after it that misses its digit, `.5` and `5.`.
    Operand { dot_leads: bool, dot_trails: bool },
    /// A tuple's field after a `.`, a decimal integer.
    Member,
}

/// The radix a number token's prefix states and the length of that prefix, R-262.
pub fn number_radix(text: &[u8]) -> (u32, usize) {
    match text {
        [b'0', b'x' | b'X', ..] => (16, 2),
        [b'0', b'o' | b'O', ..] => (8, 2),
        [b'0', b'b' | b'B', ..] => (2, 2),
        _ => (10, 0),
    }
}

/// What keeps `text`, one number token, from being a literal of R-262, `None` for a literal: a decimal, `0x`, `0o` or
/// `0b` integer, a decimal float with a fraction, an exponent or both, or a hexadecimal float with its binary
/// exponent, `_` only between two digits. The parser reports it, and the checker and the formatter read it.
pub fn number_fault(text: &[u8]) -> Option<NumberFault> {
    let (radix, prefix) = number_radix(text);
    if radix == 10
        && text.first() == Some(&b'0')
        && text[1..].iter().find(|&&byte| byte != b'_').is_some_and(|byte| byte.is_ascii_digit())
    {
        return Some(NumberFault::LeadingZero);
    }
    let parts = || -> Result<(), NumberFault> {
        let mut end = digits_end(text, prefix, radix)?;
        let has_fraction = matches!(radix, 10 | 16) && text.get(end) == Some(&b'.');
        if has_fraction {
            end = digits_end(text, end + 1, radix)?;
        }
        let exponent = match text.get(end) {
            None if has_fraction && radix == 16 => return Err(NumberFault::ExponentMissing),
            None => return Ok(()),
            Some(b'e' | b'E') => radix == 10,
            Some(b'p' | b'P') => radix == 16,
            Some(_) => false,
        };
        if !exponent {
            return Err(NumberFault::WrongByte(end as u32));
        }
        let sign = usize::from(matches!(text.get(end + 1), Some(b'+' | b'-')));
        let end = digits_end(text, end + 1 + sign, 10)?;
        if end < text.len() { Err(NumberFault::WrongByte(end as u32)) } else { Ok(()) }
    };
    parts().err()
}

/// Whether a number token is a decimal or `0x` integer, judged in one pass over its bytes: literals `number_fault` takes
/// too, which decides every other token.
#[inline]
fn is_integer(text: &[u8]) -> bool {
    let (hexadecimal, digits) = match text {
        [b'0', b'x' | b'X', digits @ ..] => (true, digits),
        _ => (false, text),
    };
    let mut after_digit = false;
    for &byte in digits {
        let digit = byte.is_ascii_digit() || hexadecimal && byte.is_ascii_hexdigit();
        if !digit && !(after_digit && byte == b'_') {
            return false;
        }
        after_digit = digit;
    }
    after_digit && (hexadecimal || digits.len() == 1 || digits[0] != b'0')
}

/// The end of the run of digits and `_` from `start`, which holds a digit and each `_` between two of them.
fn digits_end(text: &[u8], start: usize, radix: u32) -> Result<usize, NumberFault> {
    let digit = |byte: &u8| {
        if radix == 16 { byte.is_ascii_hexdigit() } else { u32::from(byte.wrapping_sub(b'0')) < radix }
    };
    let mut end = start;
    loop {
        while text.get(end).is_some_and(digit) {
            end += 1;
        }
        let separator = end > start && text.get(end) == Some(&b'_') && text.get(end + 1).is_some_and(digit);
        if !separator {
            break;
        }
        end += 1;
    }
    match text.get(end) {
        None if end == start => Err(NumberFault::DigitMissing),
        Some(b'_') => Err(NumberFault::WrongByte(end as u32)),
        Some(_) if end == start => Err(NumberFault::WrongByte(end as u32)),
        _ => Ok(end),
    }
}

/// The digits of a decimal behind its leading zeros, `755` of `0755` and `0.5` of `00.5`; one `0` where none is left.
fn leading_zeros_strip(text: &str) -> String {
    let digits = text.trim_start_matches(['0', '_']);
    let zero = if digits.starts_with(|first: char| first.is_ascii_digit()) { "" } else { "0" };
    format!("{zero}{digits}")
}

/// The conversion the fix of a suffix writes, `km.(12)` for `12km`: the suffix as a type's name over the literal before
/// it. A suffix on a number of another base is one only as a scalar's name, `0xFFu32`, since `0xFG` is a wrong digit.
fn suffix_fix(text: &str, at: u32) -> Option<String> {
    let (number, suffix) = text.split_at_checked(at as usize)?;
    let scalar = suffix
        .strip_prefix(['u', 's', 'f'])
        .is_some_and(|bits| !bits.is_empty() && bits.bytes().all(|byte| byte.is_ascii_digit()));
    let named = suffix.starts_with(|first: char| first.is_ascii_alphabetic()) && stem_is_identifier(suffix);
    let suffixed =
        number_fault(number.as_bytes()).is_none() && named && (number_radix(number.as_bytes()).0 == 10 || scalar);
    suffixed.then(|| format!("{suffix}.({number})"))
}

/// What the byte at `offset` of a number is wrong in: its exponent, a decimal integer in either base, or its base.
fn wrong_byte_describe(text: &str, offset: usize) -> String {
    let (before, rest) = text.split_at_checked(offset).unwrap_or((text, ""));
    let byte = rest.chars().next().unwrap_or(' ');
    let base = match number_radix(text.as_bytes()).0 {
        _ if byte == '_' => return "`_` stands only between two digits".to_owned(),
        16 if !before.contains(['p', 'P']) => "hexadecimal",
        8 => "octal",
        2 => "binary",
        _ => "decimal",
    };
    format!("`{byte}` is no {base} digit")
}

/// A string from just past its opening `"`: `escapes` lets `\` take the next byte, R-106; a prefixed literal's raw
/// text has `\"` as its one escape, R-195. Invalid UTF-8 inside stays in the token, for the checker to report.
fn string_scan(
    source: &[u8],
    mut position: usize,
    terminated: TokenKind,
    unterminated: TokenKind,
    escapes: bool,
) -> (TokenKind, usize) {
    while let Some(&byte) = source.get(position) {
        match byte {
            b'"' => return (terminated, position + 1),
            b'\\' if escapes || source.get(position + 1) == Some(&b'"') => position += 2,
            _ => position += 1,
        }
    }
    (unterminated, source.len())
}

/// `'c'`, R-100: to the closing `'`, `\` taking the next byte; a line's end first leaves it unterminated.
fn character_scan(source: &[u8], mut position: usize) -> (TokenKind, usize) {
    position += 1;
    while let Some(&byte) = source.get(position) {
        match byte {
            b'\'' => return (TokenKind::Character, position + 1),
            b'\n' => return (TokenKind::CharacterUnterminated, position),
            b'\\' if source.get(position + 1).is_some_and(|&escaped| escaped != b'\n') => position += 2,
            _ => position += 1,
        }
    }
    (TokenKind::CharacterUnterminated, source.len())
}

/// A run of symbol characters from `position`, never across `//`, a `$` joining between two of them, `<$>`, R-192;
/// `dots` lets `.` join, after a leading `..`.
fn symbol_end(source: &[u8], mut position: usize, dots: bool) -> usize {
    while let Some(&byte) = source.get(position) {
        let rest = &source[position + 1..];
        let between = || {
            rest.first().is_some_and(|&next| is_symbol(next))
                && !rest.starts_with(b"//")
                && is_symbol(source[position - 1])
        };
        if source[position..].starts_with(b"//")
            || !(is_symbol(byte) || (dots && byte == b'.') || (!dots && byte == b'$' && between()))
        {
            break;
        }
        position += 1;
    }
    position
}

/// A non-ASCII character outside a literal or comment, one `Invalid` token, since identifiers are ASCII; a byte that
/// starts no UTF-8 sequence is one `InvalidUtf8` token.
fn non_ascii_scan(source: &[u8], position: usize) -> (TokenKind, usize) {
    let length = match source[position] {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return (TokenKind::InvalidUtf8, position + 1),
    };
    let sequence = source.get(position..position + length);
    match sequence.map(std::str::from_utf8) {
        Some(Ok(_)) => (TokenKind::Invalid, position + length),
        _ => (TokenKind::InvalidUtf8, position + 1),
    }
}

/// N0001 from the tokens alone, R-238: the file's first token that is not a comment opens its scope line, `scope`, a
/// name and `;`, or `(` for parameters, or `requires`. A reserved word in the name's place states the line too, and the
/// parser reports the word, R-122. A missing `;` is a `certain` fix where the line ends after the name, `suggested`
/// before a declaration on it, and none before anything else, the rest of a mistyped name. A scope line standing below
/// moves up where the line belongs, below the file's comments and above the `///` of the declaration there, R-122;
/// otherwise the fix inserts `scope <stem>;` there, `certain` only when the stem is an identifier and no `scope name`
/// the parser could read as a misplaced scope line stands below.
pub fn scope_line_missing(tokens: &Tokens, source: &[u8], file: FileId, stem: &str) -> Option<Diagnostic> {
    let first = tokens.significant(TokenIndex(0));
    let name = tokens.significant(TokenIndex(first.0 + 1));
    let after = tokens.significant(TokenIndex(name.0 + 1));
    let scope_first = tokens.kind(first) == TokenKind::Scope;
    let named = tokens.kind(name) == TokenKind::Identifier;
    let goes_on = matches!(tokens.kind(after), TokenKind::Semicolon | TokenKind::ParenOpen | TokenKind::Requires);
    if scope_first && goes_on && (named || tokens.kind(name).is_keyword()) {
        return None;
    }
    // A `scope name` the move below cannot take may still read as a misplaced scope line, so inserting is no
    // certain fix.
    let scope_name_follows = (first.0 + 1..tokens.count()).any(|index| {
        tokens.kind(TokenIndex(index)) == TokenKind::Scope
            && tokens.kind(tokens.significant(TokenIndex(index + 1))) == TokenKind::Identifier
    });
    let applicability =
        if stem_is_identifier(stem) && !scope_name_follows { Applicability::Certain } else { Applicability::Suggested };
    let diagnostic = Diagnostic::error(Code::MissingScopeLine, "missing scope line");
    if scope_first && named {
        let end = tokens.range(name).end;
        let line_ends = tokens.kind(after) == TokenKind::Eof
            || source[end as usize..tokens.range(after).start as usize].contains(&b'\n');
        let label = "the scope line ends with `;`";
        let diagnostic = diagnostic.with_primary(Span::new(file, tokens.range(first).start, end), label);
        if !line_ends && !tokens.kind(after).starts_declaration() {
            return Some(diagnostic.with_help("name the scope with one identifier, then `;`"));
        }
        let applicability = if line_ends { Applicability::Certain } else { Applicability::Suggested };
        return Some(diagnostic.with_help("end the scope line with `;`").with_edit(
            applicability,
            Span::new(file, end, end),
            ";",
        ));
    }
    let range = tokens.range(first);
    let documentation = declaration_documentation(tokens, first);
    let place = documentation.map_or(range.start, |comment| tokens.range(comment).start);
    if let Some(misplaced) = scope_line_misplaced(tokens, source, first) {
        return Some(
            diagnostic
                .with_primary(Span::new(file, range.start, range.end), "the scope line comes before this")
                .with_secondary(Span::new(file, misplaced.start, misplaced.end), "it stands here")
                .with_note("every file's first line that is not a comment states its scope")
                .with_help("move the scope line up")
                .with_edit(Applicability::Certain, Span::new(file, place, place), format!("{}\n", misplaced.line))
                .with_edit(
                    Applicability::Certain,
                    Span::new(file, misplaced.removed.start as u32, misplaced.removed.end as u32),
                    "",
                ),
        );
    }
    let at_end = tokens.kind(first) == TokenKind::Eof;
    let mut text = format!("scope {stem};\n");
    if place < range.end {
        text.push('\n');
    } else if source.last().is_some_and(|&byte| byte != b'\n') {
        text.insert(0, '\n');
    }
    let label = if at_end {
        format!("the file needs `scope {stem};` as its first line that is not a comment")
    } else {
        format!("`scope {stem};` comes before this")
    };
    Some(
        diagnostic
            .with_primary(Span::new(file, range.start, range.end), label)
            .with_note("every file's first line that is not a comment states its scope, named as the file")
            .with_help("insert the scope line")
            .with_edit(applicability, Span::new(file, place, place), text),
    )
}

/// The first `///` of the declaration at `first`: of those above it, the first below every `//!`, since `///` documents
/// what stands below it and nothing above the scope line, R-122, R-238.
fn declaration_documentation(tokens: &Tokens, first: TokenIndex) -> Option<TokenIndex> {
    let above = &tokens.kinds[..first.0 as usize];
    let file_comments = above.iter().rposition(|&kind| kind == TokenKind::FileComment).map_or(0, |last| last + 1);
    let offset = above[file_comments..].iter().position(|&kind| kind == TokenKind::DocComment)?;
    Some(TokenIndex((file_comments + offset) as u32))
}

/// A scope line below the file's first significant token: its text, `scope` to its `;` and the `@single` and
/// `@override_syntax` marks after it, and the bytes moving it removes, its whole line when nothing else stands there.
struct ScopeLineMisplaced {
    line: String,
    start: u32,
    end: u32,
    removed: Range<usize>,
}

/// The first `scope name` after `first` that a `;` ends outside brackets, as the parser reads a misplaced scope line;
/// `None` when none stands there, none ends or its text is not UTF-8.
fn scope_line_misplaced(tokens: &Tokens, source: &[u8], first: TokenIndex) -> Option<ScopeLineMisplaced> {
    let next = |index: TokenIndex| tokens.significant(TokenIndex(index.0 + 1));
    let (mut before, mut previous, mut scope) = (TokenIndex(0), first, next(first));
    loop {
        let statement_starts = match tokens.kind(previous) {
            TokenKind::Semicolon | TokenKind::BraceOpen | TokenKind::BraceClose => true,
            TokenKind::Identifier => tokens.kind(before) == TokenKind::At,
            _ => false,
        };
        let opens = tokens.kind(scope) == TokenKind::Scope && tokens.kind(next(scope)) == TokenKind::Identifier;
        if statement_starts && opens {
            break;
        }
        if tokens.kind(scope) == TokenKind::Eof {
            return None;
        }
        (before, previous, scope) = (previous, scope, next(scope));
    }
    let mut index = next(scope);
    let mut depth = 0u32;
    loop {
        match tokens.kind(index) {
            TokenKind::Eof => return None,
            TokenKind::Semicolon if depth == 0 => break,
            TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => depth += 1,
            TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => {
                depth = depth.checked_sub(1)?;
            }
            _ => {}
        }
        index = next(index);
    }
    let mut last = index;
    while tokens.kind(next(last)) == TokenKind::At
        && matches!(tokens.text(next(next(last)), source), b"single" | b"override_syntax")
    {
        last = next(next(last));
    }
    let text = tokens.range(scope).start as usize..tokens.range(last).end as usize;
    let line_start = source[..text.start].iter().rposition(|&byte| byte == b'\n').map_or(0, |newline| newline + 1);
    let line_end =
        source[text.end..].iter().position(|&byte| byte == b'\n').map_or(source.len(), |offset| text.end + offset + 1);
    let blank = |bytes: &[u8]| bytes.iter().all(|&byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'));
    let alone = blank(&source[line_start..text.start]) && blank(&source[text.end..line_end]);
    let line = std::str::from_utf8(&source[text.clone()]).ok()?.to_owned();
    let removed = if alone { line_start..line_end } else { text.clone() };
    Some(ScopeLineMisplaced { line, start: text.start as u32, end: text.end as u32, removed })
}

/// Whether a file stem can be a scope's name: an identifier and no keyword.
fn stem_is_identifier(stem: &str) -> bool {
    stem.bytes().next().is_some_and(is_identifier_start)
        && stem.bytes().all(is_identifier_continue)
        && TokenKind::keyword(stem.as_bytes()).is_none()
}

/// N0006, R-238: only `//!` documentation and `//` comments stand above the scope line, so a `///` comment there
/// documents nothing. One diagnostic for the file, the fix turning each such `///` into `//!`. `None` for a file
/// without a scope line, which N0001 reports.
pub fn doc_comment_above_scope_line(tokens: &Tokens, file: FileId) -> Option<Diagnostic> {
    let first = tokens.significant(TokenIndex(0));
    if tokens.kind(first) != TokenKind::Scope {
        return None;
    }
    let mut comments = (0..first.0).map(TokenIndex).filter(|&index| tokens.kind(index) == TokenKind::DocComment);
    let first_comment = comments.next()?;
    let range = tokens.range(first_comment);
    let mut diagnostic = Diagnostic::error(Code::DocCommentAboveScopeLine, "doc comment above the scope line")
        .with_primary(Span::new(file, range.start, range.end), "`///` documents the item after it")
        .with_note("above the scope line stand only `//!` documentation of the file and `//` comments")
        .with_help("make it file documentation, `//!`");
    for comment in std::iter::once(first_comment).chain(comments) {
        let start = tokens.range(comment).start;
        diagnostic = diagnostic.with_edit(Applicability::Certain, Span::new(file, start, start + 3), "//!");
    }
    Some(diagnostic)
}

/// `PatternNameInvalid`, R-212: `as` gives a field its new name and `=` matches what is inside it, so a plain name
/// after `=` is an error, but for a constant's, which a pattern that may fail matches by value. A name of the file is a
/// constant when a `const` or the scope line's parameters declare it around the pattern; the prelude declares no value
/// a pattern matches, R-258. A name only a compile time parameter or an `unroll for` gives around the pattern may be
/// meant either way, so its fix is `suggested`. `field as _` and `field as field` are written shorter, and a literal
/// names nothing. Judged over a whole file, for the constants, and apart from `parse`, whose tree holds either
/// spelling.
pub fn pattern_names_check(tree: &SyntaxTree, source: &[u8], file: FileId) -> Vec<Diagnostic> {
    if tree.named_items.is_empty() {
        return Vec::new();
    }
    let assigned = |item: &NamedItem| tree.kind(item.node) == NodeKind::Chain && item.place == ItemPlace::Pattern;
    let constants = if tree.named_items.iter().any(assigned) { constants_find(tree, source) } else { BTreeMap::new() };
    tree.named_items.iter().filter_map(|&item| pattern_name_check(tree, source, file, item, &constants)).collect()
}

/// The names of a file known at compile time, each with where it is seen and by what.
type ConstantScopes<'source> = BTreeMap<&'source [u8], Vec<(Range<u32>, ConstantKind)>>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConstantKind {
    /// A `const` or a scope line's parameter.
    Declared,
    /// A compile time parameter or a name of an `unroll for`.
    Expanded,
}

fn pattern_name_check(
    tree: &SyntaxTree,
    source: &[u8],
    file: FileId,
    item: NamedItem,
    constants: &ConstantScopes<'_>,
) -> Option<Diagnostic> {
    let renames = tree.kind(item.node) == NodeKind::Rename;
    let (field, name) = if renames {
        (tree.slot(item.node, 0)?, tree.slot(item.node, 1)?)
    } else {
        tree.field_named(item.node, source)?
    };
    let text = |node: NodeIndex| tree.tokens.text(tree.main_token(node), source);
    let (field_text, name_text) = (String::from_utf8_lossy(text(field)), String::from_utf8_lossy(text(name)));
    let (field_range, name_range) = (tree.byte_range(field), tree.byte_range(name));
    let is_seen = |kind: ConstantKind| {
        let scopes = constants.get(text(name)).filter(|_| item.place == ItemPlace::Pattern);
        scopes.is_some_and(|scopes| scopes.iter().any(|scope| scope.1 == kind && scope.0.contains(&name_range.start)))
    };
    // The word that belongs between the two, none where the field alone says it.
    let (message, label, help, word) = if item.place == ItemPlace::Literal {
        let label = format!("`{field_text}` is a field to build");
        ("a literal gives no new name", label, "write `=` before the field's value", Some("="))
    } else if name_text == "_" {
        if !renames {
            return None;
        }
        ("`_` is no name", "binds nothing".to_owned(), "match the field with `= _`", Some("="))
    } else if !renames && is_seen(ConstantKind::Declared) {
        return None;
    } else if field_text == name_text {
        let label = format!("`{field_text}` alone binds the field under its own name");
        ("a field renamed to its own name", label, "write the field alone", None)
    } else if renames {
        return None;
    } else {
        let label = format!("binds the field `{field_text}` as `{name_text}`");
        ("`=` gives no new name", label, "write `as` before the new name", Some("as"))
    };
    let is_unsure = item.place == ItemPlace::Literal || (!renames && is_seen(ConstantKind::Expanded));
    let applicability = if is_unsure { Applicability::Suggested } else { Applicability::Certain };
    // With a comment between the two only the word itself changes, and the comment stays where it is.
    let between = source.get(field_range.end as usize..name_range.start as usize)?;
    let word_range = tree.tokens.range(tree.tokens.significant(TokenIndex(tree.main_token(field).0 + 1)));
    let commented = between.trim_ascii().len() > (word_range.end - word_range.start) as usize;
    let edits = match word {
        Some(word) if commented => {
            let blank = |at: Option<usize>| at.and_then(|at| source.get(at)).is_some_and(u8::is_ascii_whitespace);
            let before = if blank((word_range.start as usize).checked_sub(1)) { "" } else { " " };
            let after = if blank(Some(word_range.end as usize)) { "" } else { " " };
            vec![(word_range, format!("{before}{word}{after}"))]
        }
        Some(word) => vec![(field_range.end..name_range.start, format!(" {word} "))],
        None if commented => vec![(word_range, String::new()), (name_range.clone(), String::new())],
        None => vec![(field_range.end..name_range.end, String::new())],
    };
    let diagnostic = Diagnostic::error(Code::PatternNameInvalid, message)
        .with_primary(Span::new(file, field_range.start, name_range.end), label)
        .with_note("in a pattern `as` gives a field its new name and `=` matches what is inside it")
        .with_help(help);
    Some(edits.into_iter().fold(diagnostic, |diagnostic, (range, text)| {
        diagnostic.with_edit(applicability, Span::new(file, range.start, range.end), text)
    }))
}

/// Takes the names `patterns` bind, emptying it: a name, a new name, and the names of what is inside a field.
pub fn names_bound<'source>(
    tree: &SyntaxTree,
    source: &'source [u8],
    patterns: &mut Vec<NodeIndex>,
    mut take: impl FnMut(&'source [u8]),
) {
    while let Some(name) = patterns.pop() {
        match tree.kind(name) {
            NodeKind::Identifier => take(tree.tokens.text(tree.main_token(name), source)),
            NodeKind::CompileTime => patterns.extend(tree.slot(name, 0)),
            NodeKind::Rename | NodeKind::Literal => patterns.extend(tree.slot(name, 1)),
            NodeKind::Chain => patterns.extend(tree.child_last(name)),
            NodeKind::ItemList | NodeKind::Tuple | NodeKind::Paren => patterns.extend(tree.children(name)),
            _ => {}
        }
    }
}

/// Every name a `const` of the file, its scope line's parameters, a compile time parameter or an `unroll for` gives,
/// with the scope that sees it.
fn constants_find<'source>(tree: &SyntaxTree, source: &'source [u8]) -> ConstantScopes<'source> {
    let mut constants = ConstantScopes::new();
    let mut open = vec![(SyntaxTree::ROOT, SyntaxTree::ROOT, SyntaxTree::ROOT)];
    let mut names = Vec::new();
    // `scope` sees a `const`, and `holder` its own parameters.
    while let Some((node, scope, holder)) = open.pop() {
        let scope = if tree.kind(node) == NodeKind::Block { node } else { scope };
        let holds =
            matches!(tree.kind(node), NodeKind::Function | NodeKind::Struct | NodeKind::Union | NodeKind::Distinct);
        let holder = if holds { node } else { holder };
        let (mut seen, mut kind) = (tree.byte_range(scope), ConstantKind::Declared);
        match tree.kind(node) {
            NodeKind::Declaration => {
                let first = tree.main_token(node);
                let keyword = if tree.tokens.kind(first) == TokenKind::Pub {
                    tree.tokens.significant(TokenIndex(first.0 + 1))
                } else {
                    first
                };
                if tree.tokens.kind(keyword) == TokenKind::Const {
                    names.extend(tree.slot(node, 0));
                }
            }
            NodeKind::ScopeLine => {
                let parameters = tree.slot(node, 1).into_iter().flat_map(|list| tree.children(list));
                names.extend(parameters.filter_map(|parameter| tree.slot(parameter, 0)));
            }
            // A type's parameters are known at compile time without a `$`, R-051.
            NodeKind::Parameter if tree.kind(holder) != NodeKind::Function => {
                names.extend(tree.slot(node, 0));
                (seen, kind) = (tree.byte_range(holder), ConstantKind::Expanded);
            }
            // `$name`, a parameter's or one its type binds, `Stack($T, $capacity)`.
            NodeKind::CompileTime => {
                names.extend(tree.slot(node, 0));
                (seen, kind) = (tree.byte_range(holder), ConstantKind::Expanded);
            }
            // `unroll for pattern in ...`: the pattern stands after the two words, and what follows it sees its names.
            NodeKind::Form if tree.tokens.kind(tree.main_token(node)) == TokenKind::Unroll => {
                if let Some(pattern) = tree.children(node).nth(2) {
                    names.push(pattern);
                    (seen, kind) = (tree.byte_range(pattern).end..tree.byte_range(node).end, ConstantKind::Expanded);
                }
            }
            _ => {}
        }
        names_bound(tree, source, &mut names, |text| constants.entry(text).or_default().push((seen.clone(), kind)));
        open.extend(tree.children(node).map(|child| (child, scope, holder)));
    }
    constants
}

/// Nesting deeper than this is an error node, so the parser's recursion and every recursive walk of the tree are
/// bounded. A level is an operand that holds others, `(`, `[`, `{`, `.{`, `fn`, a form and the like, or a suffix, a
/// call, an index, a member or a literal after its type.
pub const NESTING_MAX: u32 = 256;

/// The words other languages write before a field's name, R-028, beside the reserved `pub`.
const VISIBILITY_WORDS: &[&[u8]] = &[b"private", b"protected", b"public"];

/// The node arrays' starting capacity per lexed token, trivia included, measured 2026-12-22: 0.51 nodes and 0.49
/// `extra` words per token over LANGUAGE_SPEC's examples, 0.60 and 0.59 over the property tests' generated programs.
const NODES_PER_TOKEN_NUMERATOR: usize = 3;
const NODES_PER_TOKEN_DENOMINATOR: usize = 5;
const EXTRA_PER_TOKEN_NUMERATOR: usize = 3;
const EXTRA_PER_TOKEN_DENOMINATOR: usize = 5;

/// How a node's two data words hold its children: none, the words themselves, or a `[start, end)` range of `extra`.
/// In both, 0 is an absent child, so a node with optional parts keeps every part at a fixed slot.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Leaf,
    Pair,
    Range,
}

macro_rules! node_kinds {
    ($($kind:ident = $name:literal $shape:ident,)*) => {
        /// What a node is, one byte; its shape says where its children are.
        #[repr(u8)]
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub enum NodeKind {
            $($kind,)*
        }

        impl NodeKind {
            /// The kind's name in dumps, snake case.
            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$kind => $name,)*
                }
            }

            #[inline]
            pub fn shape(self) -> Shape {
                match self {
                    $(Self::$kind => Shape::$shape,)*
                }
            }
        }
    };
}

node_kinds! {
    // The root: the scope line, then the file's declarations and statements.
    File = "file" Range,
    // `scope name(parameters) requires ...;` and the scope's marks below it: name, parameters, requires, annotations.
    ScopeLine = "scope_line" Range,
    // `pub const` or `let mut`: name, type, value, requires, the `else` block.
    Declaration = "declaration" Range,
    // A struct, union or enum member, `name: T = value;`: name, type, value.
    Field = "field" Range,
    // `return value;`: value.
    Return = "return" Pair,
    // `break label value;`, a value only after a label: label, value.
    Break = "break" Pair,
    // `continue label;`: label.
    Continue = "continue" Pair,
    // `defer(arguments) expression;`: arguments, expression.
    Defer = "defer" Pair,
    // An expression and its `;`, or a block's value without one: expression.
    ExpressionStatement = "expression_statement" Pair,
    // `{ statements }`.
    Block = "block" Range,
    // `[captures] { ... }`: captures, block, R-066.
    CaptureBlock = "capture_block" Pair,
    // `block:name { ... }`: label, block.
    LabeledBlock = "labeled_block" Pair,
    // `loop:name limit ... { ... }`: label, limit, block.
    Loop = "loop" Range,
    // `limit depth N`: its words and operands.
    Limit = "limit" Range,
    // `requires condition`: the condition.
    Requires = "requires" Pair,
    // `switch scrutinee { case ... }`: the scrutinee, then the cases.
    Switch = "switch" Range,
    // `case pattern, pattern if guard { ... }`: the patterns, the guard, the block.
    Case = "case" Range,
    // `if a and let p := b`, a case's guard: its conditions.
    Guard = "guard" Range,
    // `let pattern := value` inside a form or guard: pattern, value.
    LetOperand = "let_operand" Pair,
    // A form opened by a leading word, R-270: its words, operands and blocks in order.
    Form = "form" Range,
    // A word of a form, `for:outer` with its label: label.
    Word = "word" Pair,
    // An operator chain kept flat, R-269: operands and operators in order.
    Chain = "chain" Range,
    // An operator of a chain; data word 0 is its `Fixity`.
    Operator = "operator" Leaf,
    // A postfix operator a `.` continues, `x!.bytes()`: operand, operator.
    Postfix = "postfix" Pair,
    Identifier = "identifier" Leaf,
    Number = "number" Leaf,
    String = "string" Leaf,
    PrefixedString = "prefixed_string" Leaf,
    Character = "character" Leaf,
    Boolean = "boolean" Leaf,
    // `.name`.
    EnumLiteral = "enum_literal" Leaf,
    // `.{ items }` or `T.{ items }`: type, items.
    Literal = "literal" Pair,
    // `(expression)`: expression.
    Paren = "paren" Pair,
    // `()`, `(a, b)` or `(a,)`.
    Tuple = "tuple" Range,
    // An operator's name, `(_ + _)`, `(..)`, `(if _ {_} else _)`, kept as its tokens.
    OperatorName = "operator_name" Leaf,
    // `object.field`, the field the last token: object.
    Member = "member" Pair,
    // `Price.(_ + _)`: object, operator name.
    MemberOperator = "member_operator" Pair,
    // `T.(value)`: type, value.
    Convert = "convert" Pair,
    // `callee(arguments)`: callee, arguments.
    Call = "call" Pair,
    // `object[arguments]`: object, arguments.
    Index = "index" Pair,
    // `(a, b)` of a call or `[a]` of an index or `asm`.
    ArgumentList = "argument_list" Range,
    // `(a: T, b: U = d)`.
    ParameterList = "parameter_list" Range,
    // `[a, mut b]`.
    CaptureList = "capture_list" Range,
    // `{ a, b = c }` of a literal or a pattern.
    ItemList = "item_list" Range,
    // `field as name` of a pattern, R-212: the field, its new name.
    Rename = "rename" Pair,
    // `{ fields; declarations; }` of a struct, union or enum.
    Members = "members" Range,
    // `name: T = default`: name, type, default.
    Parameter = "parameter" Range,
    // `name: T`, a named result, tuple field or constraint: name, type.
    Named = "named" Pair,
    // `fn[captures](parameters) -> result requires ... limit ... body`: those six.
    Function = "function" Range,
    // `struct(parameters) head { members } requires ... limit ...`: parameters, head, members, requires, limit.
    Struct = "struct" Range,
    Union = "union" Range,
    Enum = "enum" Range,
    // `distinct(parameters) T requires ... limit ...`: parameters, type, requires, limit.
    Distinct = "distinct" Range,
    // `scope { ... }`: block.
    ScopeBlock = "scope_block" Pair,
    // `scope "path"(arguments)`: path, arguments.
    ScopeImport = "scope_import" Pair,
    // `quote { ... }`: block.
    Quote = "quote" Pair,
    // `asm(arguments)[operands] { ... }`: arguments, operands, block.
    Asm = "asm" Range,
    // `out name: T = register`: name, type, value.
    AsmOperand = "asm_operand" Range,
    // `mut operand`: operand.
    Mut = "mut" Pair,
    // `$operand`: operand.
    CompileTime = "compile_time" Pair,
    // `@name(arguments)`, a mark: operand.
    Mark = "mark" Pair,
    // `#Name.{ ... }`, a tag: operand.
    Tag = "tag" Pair,
    // The marks and tags before an item.
    Annotations = "annotations" Range,
    // An item after its marks and tags: annotations, item.
    Annotated = "annotated" Pair,
    // Tokens the parser skipped, each reported by a diagnostic.
    Error = "error" Leaf,
}

/// How an operator stands by its spacing, R-257, the data word 0 of an `Operator` node.
#[repr(u32)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Fixity {
    Infix = 0,
    Prefix = 1,
    Postfix = 2,
    Nullary = 3,
}

impl Fixity {
    pub fn from_word(word: u32) -> Self {
        match word {
            1 => Self::Prefix,
            2 => Self::Postfix,
            3 => Self::Nullary,
            _ => Self::Infix,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Infix => "infix",
            Self::Prefix => "prefix",
            Self::Postfix => "postfix",
            Self::Nullary => "nullary",
        }
    }
}

/// A node's position in its file's node arrays. Node 0 is the root and never a child, so 0 in a child slot is absent.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct NodeIndex(pub u32);

/// A file's tokens and its flat lossless tree, COMPILER_SPEC, Pipeline and data structures: per node a kind, a first
/// and a last token, and two data words, children in `extra`. Nodes are stored children first, the root at 0. Every
/// token lies in the span of the root, and a node's tokens that no child spans are its own, so the tree gives the
/// source back, `print`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct SyntaxTree {
    pub tokens: Tokens,
    pub kinds: Vec<NodeKind>,
    pub main_token: Vec<u32>,
    pub last_token: Vec<u32>,
    pub data: Vec<[u32; 2]>,
    pub extra: Vec<u32>,
    pub diagnostics: Vec<Diagnostic>,
    /// The items `pattern_names_check` judges, in source order: every `field = name` and `field as name` of a pattern,
    /// and every `field as name` of a literal.
    pub named_items: Vec<NamedItem>,
}

/// Where a `field = name` or `field as name` stands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ItemPlace {
    /// A literal so far, whose holder may still turn out to be a pattern.
    Value,
    /// A literal, which builds.
    Literal,
    /// An operand of a user's form or an argument but a variant's, a pattern or a value only once resolved, R-270.
    Unresolved,
    /// A pattern that may fail, where a constant's name after `=` matches its value.
    Pattern,
    /// A `const` pattern, which binds every name in it.
    Constant,
}

/// A `field = name` or `field as name` with its place.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NamedItem {
    pub node: NodeIndex,
    pub place: ItemPlace,
}

const _: () = assert!(size_of::<NamedItem>() == 8);

impl SyntaxTree {
    pub const ROOT: NodeIndex = NodeIndex(0);

    /// The number of nodes, the root included.
    pub fn count(&self) -> u32 {
        u32::try_from(self.kinds.len()).unwrap_or(u32::MAX)
    }

    pub fn kind(&self, node: NodeIndex) -> NodeKind {
        self.kinds.get(node.0 as usize).copied().unwrap_or(NodeKind::Error)
    }

    /// The node's first token, its main token.
    pub fn main_token(&self, node: NodeIndex) -> TokenIndex {
        TokenIndex(self.main_token.get(node.0 as usize).copied().unwrap_or(0))
    }

    /// The node's last token, which `extra`-free walks need to find its end.
    pub fn last_token(&self, node: NodeIndex) -> TokenIndex {
        TokenIndex(self.last_token.get(node.0 as usize).copied().unwrap_or(0))
    }

    pub fn data(&self, node: NodeIndex) -> [u32; 2] {
        self.data.get(node.0 as usize).copied().unwrap_or_default()
    }

    /// The node's child slots, absent ones as `None`, in source order.
    pub fn slots(&self, node: NodeIndex) -> impl DoubleEndedIterator<Item = Option<NodeIndex>> + '_ {
        let data = self.data(node);
        let (pair_count, range): (usize, &[u32]) = match self.kind(node).shape() {
            Shape::Leaf => (0, &[]),
            Shape::Pair => (2, &[]),
            Shape::Range => (0, self.extra.get(data[0] as usize..data[1] as usize).unwrap_or_default()),
        };
        data.into_iter()
            .take(pair_count)
            .chain(range.iter().copied())
            .map(|slot| (slot != 0).then_some(NodeIndex(slot)))
    }

    /// The child at slot `slot`, if present.
    pub fn slot(&self, node: NodeIndex, slot: usize) -> Option<NodeIndex> {
        self.slot_word(node, slot).filter(|&word| word != 0).map(NodeIndex)
    }

    /// The word at slot `slot`, 0 for an absent child, `None` past the node's last slot.
    fn slot_word(&self, node: NodeIndex, slot: usize) -> Option<u32> {
        let data = self.data(node);
        match self.kind(node).shape() {
            Shape::Leaf => None,
            Shape::Pair => data.get(slot).copied(),
            Shape::Range => {
                let index = (data[0] as usize).checked_add(slot).filter(|&index| index < data[1] as usize)?;
                self.extra.get(index).copied()
            }
        }
    }

    /// A `Range` node's children lie inside `extra`.
    fn range_valid(&self, node: NodeIndex) -> bool {
        let [start, end] = self.data(node);
        self.kind(node).shape() != Shape::Range || (start <= end && end as usize <= self.extra.len())
    }

    /// The node's present children in source order.
    pub fn children(&self, node: NodeIndex) -> impl DoubleEndedIterator<Item = NodeIndex> + '_ {
        self.slots(node).flatten()
    }

    /// Whether the node is a statement's assignment, `=` or a compound one, a chain with one among its operators,
    /// R-116, R-269.
    pub fn is_assignment(&self, node: NodeIndex, source: &[u8]) -> bool {
        self.kind(node) == NodeKind::Chain
            && self.children(node).any(|child| {
                self.kind(child) == NodeKind::Operator
                    && is_assignment(self.tokens.text(self.main_token(child), source))
            })
    }

    /// The node's last present child.
    pub fn child_last(&self, node: NodeIndex) -> Option<NodeIndex> {
        self.children(node).next_back()
    }

    /// The bytes from the node's first token to the end of its last.
    pub fn byte_range(&self, node: NodeIndex) -> Range<u32> {
        self.tokens.range(self.main_token(node)).start..self.tokens.range(self.last_token(node)).end
    }

    /// The field and the name of a `field = name` item, `None` for any other node.
    fn field_named(&self, node: NodeIndex, source: &[u8]) -> Option<(NodeIndex, NodeIndex)> {
        let (field, operator, name) = (self.slot(node, 0)?, self.slot(node, 1)?, self.slot(node, 2)?);
        let named = self.kind(node) == NodeKind::Chain
            && self.kind(field) == NodeKind::Identifier
            && self.kind(name) == NodeKind::Identifier
            && self.tokens.text(self.main_token(operator), source) == b"="
            && self.slot_word(node, 3).is_none();
        named.then_some((field, name))
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
    }

    /// Whether a statement of this expression needs no `;`, since it ends in a block, R-027.
    pub fn ends_in_block(&self, node: NodeIndex) -> bool {
        let mut node = node;
        loop {
            match self.kind(node) {
                NodeKind::Block
                | NodeKind::CaptureBlock
                | NodeKind::Switch
                | NodeKind::Loop
                | NodeKind::LabeledBlock
                | NodeKind::Asm => return true,
                NodeKind::Form | NodeKind::Annotated | NodeKind::ExpressionStatement => match self.child_last(node) {
                    Some(last) => node = last,
                    None => return false,
                },
                _ => return false,
            }
        }
    }

    /// Walks the tree from the root, handing `own` each run of tokens a node owns, in source order, and checks the
    /// structure on the way: each child after its earlier siblings and within its parent, stored before it, never
    /// the root nor covering `Eof`, and every node reached once. Siblings span disjoint tokens in order inside their
    /// parent, so no node is reached twice and the walk takes one step per node at any depth, its stack on the heap.
    /// `format::print` reprints the source through it.
    pub fn spans_walk(&self, mut own: impl FnMut(Range<u32>)) -> Result<(), String> {
        let count = self.count();
        let arrays = [self.main_token.len(), self.last_token.len(), self.data.len()];
        if count == 0 || arrays.iter().any(|&length| length != count as usize) {
            return Err("the node arrays differ in length or hold no root".to_owned());
        }
        let eof = self.tokens.count().saturating_sub(1);
        if self.main_token[0] != 0 || self.last_token[0] != eof || !self.range_valid(Self::ROOT) {
            return Err("the root does not span every token".to_owned());
        }
        struct Frame {
            node: u32,
            slot: usize,
            cursor: u32,
        }
        let mut stack = vec![Frame { node: 0, slot: 0, cursor: 0 }];
        let mut reached: u32 = 1;
        while let Some(frame) = stack.last_mut() {
            let node = NodeIndex(frame.node);
            let last = self.last_token[frame.node as usize];
            let child = loop {
                match self.slot_word(node, frame.slot) {
                    None => break None,
                    Some(word) => {
                        frame.slot += 1;
                        if word != 0 {
                            break Some(word);
                        }
                    }
                }
            };
            let Some(child) = child else {
                own(frame.cursor..last + 1);
                stack.pop();
                continue;
            };
            let stored_before = child != 0 && child < count && (frame.node == 0 || child < frame.node);
            let broken = |first: u32, child_last: u32| {
                format!(
                    "node {child} ({}) at tokens {first}..={child_last} breaks the tree under node {} ({})",
                    self.kind(NodeIndex(child)).name(),
                    frame.node,
                    self.kind(node).name()
                )
            };
            if !stored_before || !self.range_valid(NodeIndex(child)) {
                return Err(broken(0, 0));
            }
            let (first, child_last) = (self.main_token[child as usize], self.last_token[child as usize]);
            if first < frame.cursor || child_last > last || first > child_last || child_last == eof {
                return Err(broken(first, child_last));
            }
            own(frame.cursor..first);
            frame.cursor = child_last + 1;
            stack.push(Frame { node: child, slot: 0, cursor: first });
            reached += 1;
        }
        if reached != count {
            return Err(format!("{reached} of {count} nodes are reached from the root"));
        }
        Ok(())
    }

    /// One item per node but the root, in source order with its depth, for `-compiler_dump syntax`.
    pub fn items<'source>(&self, source: &'source [u8]) -> Vec<NodeItem<'source>> {
        let mut items = Vec::with_capacity(self.kinds.len());
        let mut stack: Vec<(NodeIndex, u32)> = Vec::new();
        let push_children = |stack: &mut Vec<(NodeIndex, u32)>, node: NodeIndex, depth: u32| {
            let start = stack.len();
            stack.extend(self.children(node).map(|child| (child, depth)));
            stack[start..].reverse();
        };
        push_children(&mut stack, Self::ROOT, 0);
        while let Some((node, depth)) = stack.pop() {
            let (first, last) = (self.main_token(node), self.last_token(node));
            let bytes = self.byte_range(node);
            items.push(NodeItem {
                index: node,
                kind: self.kind(node),
                depth,
                token_start: first.0,
                token_end: last.0 + 1,
                byte_start: bytes.start,
                byte_end: bytes.end,
                text: self.tokens.text(first, source),
            });
            push_children(&mut stack, node, depth + 1);
        }
        items
    }
}

/// One node as `-compiler_dump syntax` shows it: kind, depth below the root, token and byte ranges and the text of
/// its main token.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NodeItem<'source> {
    pub index: NodeIndex,
    pub kind: NodeKind,
    pub depth: u32,
    pub token_start: u32,
    pub token_end: u32,
    pub byte_start: u32,
    pub byte_end: u32,
    pub text: &'source [u8],
}

impl NodeItem<'_> {
    /// The fields of the item's `dump` event, R-336.
    pub fn fields(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::Map::new();
        fields.insert("index".to_owned(), self.index.0.into());
        fields.insert("kind".to_owned(), self.kind.name().into());
        fields.insert("depth".to_owned(), self.depth.into());
        fields.insert("token_start".to_owned(), self.token_start.into());
        fields.insert("token_end".to_owned(), self.token_end.into());
        fields.insert("byte_start".to_owned(), self.byte_start.into());
        fields.insert("byte_end".to_owned(), self.byte_end.into());
        fields.insert("text".to_owned(), String::from_utf8_lossy(self.text).into_owned().into());
        fields
    }

    /// The item as one line, indented by its depth: index, kind, byte range and its main token's text escaped.
    pub fn line(&self) -> String {
        let text: String = String::from_utf8_lossy(self.text).escape_debug().collect();
        let indent = "  ".repeat(self.depth as usize);
        format!("{indent}{} {} {}..{} \"{text}\"", self.index.0, self.kind.name(), self.byte_start, self.byte_end)
    }
}

/// Parses one file, the core grammar with chains kept flat and forms by the leading-word rule, R-270, R-027. Never
/// fails: the tree spans every token, and what does not parse is an `Error` node or a missing child, each with a
/// diagnostic. The first line must be the scope line, R-238, else N0001 with its fix naming `stem`.
pub fn parse(source: &[u8], file: FileId, stem: &str) -> SyntaxTree {
    let bytes = source.len() as u64;
    let _span = harness::probe!("parse", bytes);
    let tokens = lex(source);
    let tree = tree_build(tokens, source, file, stem);
    let nodes = u64::from(tree.count());
    let diagnostics = tree.diagnostics.len() as u64;
    harness::log!(Level::Debug, "parse.file", bytes, nodes);
    harness::counter!("parse.nodes", nodes);
    harness::counter!("parse.diagnostics", diagnostics);
    tree
}

/// The per-thread scratch of the parser, reused across files: the significant tokens and the stack lists build on.
#[derive(Default)]
struct Scratch {
    significant: Vec<u32>,
    stack: Vec<u32>,
}

thread_local! {
    static SCRATCH: std::cell::RefCell<Scratch> = std::cell::RefCell::new(Scratch::default());
}

/// The parser behind `parse`, without its probe.
fn tree_build(tokens: Tokens, source: &[u8], file: FileId, stem: &str) -> SyntaxTree {
    let mut scratch = SCRATCH.with(|cell| cell.take());
    scratch.significant.clear();
    scratch.stack.clear();
    let count = tokens.kinds.len();
    scratch.significant.extend((0..count as u32).filter(|&index| !tokens.kinds[index as usize].is_trivia()));
    let missing = scope_line_missing(&tokens, source, file, stem);
    let doc_comment_problem = match missing {
        Some(_) => None,
        None => doc_comment_above_scope_line(&tokens, file),
    };
    let nodes = count * NODES_PER_TOKEN_NUMERATOR / NODES_PER_TOKEN_DENOMINATOR + 1;
    let extra = count * EXTRA_PER_TOKEN_NUMERATOR / EXTRA_PER_TOKEN_DENOMINATOR + 1;
    let mut parser = Parser {
        source,
        file,
        significant: std::mem::take(&mut scratch.significant),
        position: 0,
        tree: SyntaxTree {
            tokens,
            kinds: Vec::with_capacity(nodes),
            main_token: Vec::with_capacity(nodes),
            last_token: Vec::with_capacity(nodes),
            data: Vec::with_capacity(nodes),
            extra: Vec::with_capacity(extra),
            diagnostics: Vec::new(),
            named_items: Vec::new(),
        },
        stack: std::mem::take(&mut scratch.stack),
        depth: 0,
        limit_reached: false,
        deep_reported: false,
        diagnosed_at: usize::MAX,
        operand_missing_at: usize::MAX,
        guessed_end: usize::MAX,
        recovery_pending: false,
        scope_line_reported: missing.is_some(),
        in_operator_name: false,
    };
    parser.tree.diagnostics.extend(missing);
    parser.tree.diagnostics.extend(doc_comment_problem);
    parser.lex_errors_report();
    parser.file_parse();
    parser.items_settle(0);
    scratch.significant = std::mem::take(&mut parser.significant);
    scratch.stack = std::mem::take(&mut parser.stack);
    SCRATCH.with(|cell| cell.replace(scratch));
    parser.tree
}

/// `=` and the compound assignments of R-116, which are a statement's own and never operators, R-269.
fn is_assignment(text: &[u8]) -> bool {
    match *text {
        [b'='] | [b'<', b'<', b'='] | [b'>', b'>', b'='] => true,
        [first, b'='] => matches!(first, b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^'),
        _ => false,
    }
}

/// The expressions that stand whole, never an operand of a chain nor followed by a suffix, which a place takes: a form,
/// a block and the like, R-270, and a function literal, R-219. In an operator chain they stand in parentheses.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Whole {
    None,
    Function,
    /// A function type alone, another's result: the clauses and the body after it are the outer function's, R-240.
    FunctionType,
    /// A form of a reserved leading word, a `switch` and a `loop`, where a `{` ends the expression, R-270.
    Reserved,
    All,
}

/// Where `=` stands in an expression, R-269: nowhere, as a statement's assignment, R-116's compound ones among them,
/// after a literal's field name, or in a form's operand.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Assigns {
    Never,
    Statement,
    Field,
    Form,
}

/// Where an expression stops, R-270. `NORMAL` is a whole value, `STATEMENT` and `FIELD` one that may assign; `OPERAND`
/// is a chain of operands alone; `RESTRICTED`, a scrutinee or a pattern, ends at a `{` and opens only reserved forms;
/// `FORM` is an operand of a form, which also ends at `in`; `GUARD` and `BINDING`, a `let` entry's value, stop at
/// `and`; `REQUIRES` takes `T: Interface` as an operand.
#[derive(Clone, Copy)]
struct Context {
    whole: Whole,
    assigns: Assigns,
    in_ends: bool,
    and_ends: bool,
    bindings: bool,
    interfaces: bool,
    /// The expression is a whole statement, so a form that ends in a block ends the statement, R-027.
    statement: bool,
    /// A type here takes its own `requires` and `limit`, as none in a function's result does, R-240.
    clauses: bool,
}

const OPERAND: Context = Context {
    whole: Whole::None,
    assigns: Assigns::Never,
    in_ends: false,
    and_ends: false,
    bindings: false,
    interfaces: false,
    statement: false,
    clauses: true,
};
const NORMAL: Context = Context { whole: Whole::All, ..OPERAND };
const STATEMENT: Context = Context { assigns: Assigns::Statement, statement: true, ..NORMAL };
const FIELD: Context = Context { assigns: Assigns::Field, ..NORMAL };
const TYPE: Context = Context { whole: Whole::Function, ..OPERAND };
const RESULT: Context = Context { whole: Whole::FunctionType, clauses: false, ..OPERAND };
const RESTRICTED: Context = Context { whole: Whole::Reserved, ..OPERAND };
const FORM: Context = Context { in_ends: true, assigns: Assigns::Form, bindings: true, ..RESTRICTED };
const GUARD: Context = Context { and_ends: true, ..RESTRICTED };
const BINDING: Context = Context { in_ends: true, and_ends: true, ..OPERAND };
const REQUIRES: Context = Context { interfaces: true, ..OPERAND };

/// What a bracketed list holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Argument,
    Parameter,
    Capture,
    Element,
    Initializer,
    Index,
    AsmOperand,
}

/// What a run of statements is: a file's body, a `scope`'s, a block's, or the members of a struct, union or enum.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Statements {
    File,
    Scope,
    Block,
    Quote,
    Members(NodeKind),
}

/// Where an operand began, the node and `extra` lengths and the position, for `nodes_drop` to drop what it built.
#[derive(Clone, Copy)]
struct OperandStart {
    nodes: usize,
    extra: usize,
    position: usize,
}

/// Where the previous element of a form stands, for the word rule of R-270.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Element {
    Word,
    Operand,
    /// An operand that wants another where it stops, or ends at a token of no kind: a block after it may be that one,
    /// `else x = { 1 }`, and not the form's.
    OperandFailed,
    Block,
}

struct Parser<'source> {
    source: &'source [u8],
    file: FileId,
    /// The token indices of the significant tokens, `Eof` last; `position` indexes it.
    significant: Vec<u32>,
    position: usize,
    tree: SyntaxTree,
    /// Children of the lists being built, each list's from its mark to the top.
    stack: Vec<u32>,
    /// The levels of nesting open, R-378's bound, counted by `nest`.
    depth: u32,
    /// `nest` met `NESTING_MAX`, and the innermost operand open turns into one `Error` node.
    limit_reached: bool,
    deep_reported: bool,
    /// The position of the last diagnostic, so one bad token reports once.
    diagnosed_at: usize,
    /// The position of the last operand missing.
    operand_missing_at: usize,
    /// The position after the last block a form took behind an operand that failed, `else x = { 1 }`.
    guessed_end: usize,
    /// A statement ended without its `;` and the rest of its line is to be skipped.
    recovery_pending: bool,
    /// N0001 already reports the scope line, its missing `;` included.
    scope_line_reported: bool,
    /// Within an operator's name, whose holes and not its spacing place its operators, `(_ ..)`, R-192.
    in_operator_name: bool,
}

impl Parser<'_> {
    // Tokens.

    fn token(&self, offset: usize) -> u32 {
        match self.significant.get(self.position + offset) {
            Some(&token) => token,
            // Past the end stands the last token, `Eof`.
            None => self.significant.last().copied().unwrap_or(0),
        }
    }

    fn kind_at(&self, offset: usize) -> TokenKind {
        self.tree.tokens.kind(TokenIndex(self.token(offset)))
    }

    fn peek(&self) -> TokenKind {
        self.kind_at(0)
    }

    fn text_at(&self, offset: usize) -> &[u8] {
        self.tree.tokens.text(TokenIndex(self.token(offset)), self.source)
    }

    fn symbol_at(&self, offset: usize, text: &[u8]) -> bool {
        self.kind_at(offset) == TokenKind::Symbol && self.text_at(offset) == text
    }

    fn advance(&mut self) -> u32 {
        let token = self.token(0);
        if self.peek() != TokenKind::Eof {
            self.position += 1;
        }
        token
    }

    fn eat(&mut self, kind: TokenKind) -> bool {
        let found = self.peek() == kind && kind != TokenKind::Eof;
        if found {
            self.advance();
        }
        found
    }

    /// The last token consumed.
    fn previous(&self) -> u32 {
        self.significant.get(self.position.wrapping_sub(1)).copied().unwrap_or(0)
    }

    /// The token at `offset` touches the token before it, no trivia between.
    fn adjacent(&self, offset: usize) -> bool {
        let token = self.token(offset);
        token > 0 && !self.tree.tokens.kinds[token as usize - 1].is_trivia()
    }

    /// Space on the token's left for fixity, R-257: trivia, `[`, `(` or `,`, or the file's start, where nothing
    /// stands to touch. `{` and `;` are not space while `TODO.md`, Questions, asks the designer whether they join
    /// R-257's list, so `{-x}` is an infix `-`.
    fn spaced_left(&self, offset: usize) -> bool {
        if self.in_operator_name {
            return !self.operand_before(offset) || self.operand_after(offset);
        }
        let token = self.token(offset);
        token == 0
            || matches!(
                self.tree.tokens.kinds[token as usize - 1],
                TokenKind::Whitespace
                    | TokenKind::Comment
                    | TokenKind::DocComment
                    | TokenKind::FileComment
                    | TokenKind::ParenOpen
                    | TokenKind::BracketOpen
                    | TokenKind::Comma
            )
    }

    /// Space on the token's right for fixity, R-257: trivia, `]`, `)`, `,` or `;`, or the file's end, where nothing
    /// stands to touch. `}` is not space while `TODO.md`, Questions, asks the designer whether it joins R-257's list.
    fn spaced_right(&self, offset: usize) -> bool {
        if self.in_operator_name {
            return self.operand_before(offset) || !self.operand_after(offset);
        }
        let next = self.tree.tokens.kind(TokenIndex(self.token(offset) + 1));
        next.is_trivia()
            || matches!(
                next,
                TokenKind::Eof
                    | TokenKind::ParenClose
                    | TokenKind::BracketClose
                    | TokenKind::Comma
                    | TokenKind::Semicolon
            )
    }

    /// Whether an operand of an operator's name ends before the token at `offset`.
    fn operand_before(&self, offset: usize) -> bool {
        let before = (self.position + offset).checked_sub(1).and_then(|index| self.significant.get(index));
        let kind = before.map(|&token| self.tree.tokens.kind(TokenIndex(token)));
        matches!(kind, Some(TokenKind::Identifier | TokenKind::BracketClose | TokenKind::BraceClose))
    }

    /// Whether an operand of an operator's name starts after the operator at `offset`.
    fn operand_after(&self, offset: usize) -> bool {
        let next = offset + self.operator_length(offset);
        match self.kind_at(next) {
            TokenKind::Identifier | TokenKind::Not => true,
            TokenKind::Dot => !self.operator_at(next),
            _ => false,
        }
    }

    /// A line break between the token at `offset` and the significant token before it.
    fn newline_before(&self, offset: usize) -> bool {
        let token = self.token(offset);
        let before = match (self.position + offset).checked_sub(1) {
            Some(position) => self.significant.get(position).copied().unwrap_or(0),
            None => return true,
        };
        (before + 1..token).any(|index| self.tree.tokens.text(TokenIndex(index), self.source).contains(&b'\n'))
    }

    /// Whether the statement before the token here goes on with it: neither the line, the block nor the file ends there.
    fn line_goes_on(&self) -> bool {
        !self.newline_before(0) && !matches!(self.peek(), TokenKind::Eof | TokenKind::BraceClose)
    }

    // Nodes.

    fn node(&mut self, kind: NodeKind, first: u32, data: [u32; 2]) -> u32 {
        let index = self.tree.count();
        self.tree.kinds.push(kind);
        self.tree.main_token.push(first);
        self.tree.last_token.push(self.previous().max(first));
        self.tree.data.push(data);
        index
    }

    fn leaf(&mut self, kind: NodeKind) -> u32 {
        let first = self.advance();
        self.node(kind, first, [0, 0])
    }

    /// A `Range` node of the stack's entries from `mark`, which it pops.
    fn list_node(&mut self, kind: NodeKind, first: u32, mark: usize) -> u32 {
        let start = self.tree.extra.len() as u32;
        self.tree.extra.extend_from_slice(&self.stack[mark..]);
        self.stack.truncate(mark);
        let end = self.tree.extra.len() as u32;
        self.node(kind, first, [start, end])
    }

    fn first_token(&self, node: u32) -> u32 {
        self.tree.main_token.get(node as usize).copied().unwrap_or(0)
    }

    /// One level deeper, false at `NESTING_MAX`, which leaves the limit for the enclosing operand to report.
    fn nest(&mut self) -> bool {
        if self.depth >= NESTING_MAX {
            self.limit_reached = true;
            return false;
        }
        self.depth += 1;
        true
    }

    /// Parses an operand that holds others one level deeper, 0 at the limit.
    fn nested(&mut self, parse: impl FnOnce(&mut Self) -> u32) -> u32 {
        if !self.nest() {
            return 0;
        }
        let node = parse(self);
        self.depth -= 1;
        node
    }

    // Diagnostics.

    fn lex_errors_report(&mut self) {
        // A source is UTF-8 text without a NUL, its strings and comments too, whose tokens hold any byte.
        let text_valid = std::str::from_utf8(self.source).is_ok() && !self.source.contains(&0);
        // Counted and not searched, so the whole pass over the kinds is vector code.
        if text_valid && self.tree.tokens.kinds.iter().filter(|kind| kind.is_lex_error()).count() == 0 {
            return;
        }
        for (index, &kind) in self.tree.tokens.kinds.iter().enumerate() {
            let message = match kind {
                TokenKind::Invalid => "invalid character",
                TokenKind::InvalidUtf8 => "invalid UTF-8",
                TokenKind::TooLarge => "file larger than 4 GiB",
                TokenKind::StringUnterminated | TokenKind::PrefixedStringUnterminated => "unterminated string",
                TokenKind::CharacterUnterminated => "unterminated character literal",
                _ if text_valid => continue,
                _ => match std::str::from_utf8(self.tree.tokens.text(TokenIndex(index as u32), self.source)) {
                    Ok(text) if text.contains('\0') => "a NUL byte in the source",
                    Ok(_) => continue,
                    Err(_) => "invalid UTF-8",
                },
            };
            let range = self.tree.tokens.range(TokenIndex(index as u32));
            let span = Span::new(self.file, range.start, range.end);
            self.tree.diagnostics.push(Diagnostic::error(Code::InvalidToken, message).with_primary(span, message));
        }
    }

    /// Reports the token at the parser's position as not what `what` names, once per position, and never next to a
    /// token the lexer already reported; whether it reported.
    fn expected(&mut self, what: &str) -> bool {
        if !self.report_begins() {
            return false;
        }
        let found = self.found_describe();
        let range = self.tree.tokens.range(TokenIndex(self.token(0)));
        let diagnostic = Diagnostic::error(Code::UnexpectedToken, format!("expected {what}, found {found}"))
            .with_primary(Span::new(self.file, range.start, range.end), format!("expected {what}"));
        self.tree.diagnostics.push(diagnostic);
        true
    }

    /// Reports the operand that is missing at the parser's position, where a block may be the one meant.
    fn operand_expected(&mut self, what: &str) {
        self.operand_missing_at = self.position;
        self.expected(what);
    }

    /// Whether the token here may be reported: once per position, and never next to a token the lexer reported.
    fn report_begins(&mut self) -> bool {
        let before = self.tree.tokens.kind(TokenIndex(self.previous()));
        let reported = self.position == self.diagnosed_at || self.limit_reached;
        if reported || self.peek().is_error() || before.is_error() {
            return false;
        }
        self.diagnosed_at = self.position;
        true
    }

    fn found_describe(&self) -> String {
        match self.peek() {
            TokenKind::Eof => "the end of the file".to_owned(),
            TokenKind::String | TokenKind::PrefixedString => "a string".to_owned(),
            TokenKind::Character => "a character".to_owned(),
            _ => {
                let text = String::from_utf8_lossy(self.text_at(0));
                let short: String = text.chars().take(24).collect();
                format!("`{short}`")
            }
        }
    }

    /// A number where an operand starts, R-262: a `Number` leaf, checked unless it is a plain integer.
    #[inline]
    fn number(&mut self) -> u32 {
        if self.kind_at(1) == TokenKind::Dot {
            return self.number_beside_dot();
        }
        let first = self.token(0);
        let range = self.tree.tokens.range(TokenIndex(first));
        let node = self.leaf(NodeKind::Number);
        if !self.source.get(range.start as usize..range.end as usize).is_some_and(is_integer) {
            self.number_check(first, NumberPlace::Operand { dot_leads: false, dot_trails: false });
        }
        node
    }

    /// A number with a `.` before or after it, taken in where it stands beside no digit, `.5`, `5.` or `0755.`, R-262: a
    /// `Number` leaf, or one `Error` leaf over its tokens where such a `.` stands.
    fn number_beside_dot(&mut self) -> u32 {
        let first = self.token(0);
        let dot_leads = self.eat(TokenKind::Dot);
        let digits = self.advance();
        if dot_leads {
            // After `(` or `,` the digits lex as a member's, so the rest of the literal, `e-3`, is tokens of its own.
            let start = self.tree.tokens.range(TokenIndex(digits)).start;
            let end = number_end(self.source, start as usize, &[]) as u32;
            while self.peek() != TokenKind::Eof && self.tree.tokens.range(TokenIndex(self.token(0))).end <= end {
                self.advance();
            }
        }
        let dot_trails = self.dot_without_digit_at(0);
        if dot_trails {
            self.advance();
        }
        self.number_check(first, NumberPlace::Operand { dot_leads, dot_trails });
        if dot_trails && self.line_goes_on() && self.operand_starts(0, NORMAL) {
            // In `5. y` the `.` is what is wrong, so nothing else is reported at the `y`, R-142; at the end of the line,
            // the block or the file a missing `;` is an error of its own, as a `)` that closes nothing is.
            self.diagnosed_at = self.position;
        }
        self.node(if dot_leads || dot_trails { NodeKind::Error } else { NodeKind::Number }, first, [0, 0])
    }

    /// Whether the token at `offset` is a `.` touching the number before it that opens no suffix: what opens one, a
    /// field, a conversion or a literal, touches its `.`, so in `x > 5. and y` the `.` is the number's.
    #[inline]
    fn dot_without_digit_at(&self, offset: usize) -> bool {
        if self.kind_at(offset) != TokenKind::Dot {
            return false;
        }
        let next = self.kind_at(offset + 1);
        let suffix =
            matches!(next, TokenKind::BraceOpen | TokenKind::ParenOpen | TokenKind::Identifier | TokenKind::Number)
                || next.is_keyword();
        self.adjacent(offset) && !(suffix && self.adjacent(offset + 1))
    }

    /// Whether the last token is a `.` and what follows it, on the next line too, could be its field, conversion or
    /// literal, `5. abs()`: the author may have meant a member of the number, so no edit there is certain.
    fn member_may_follow(&self) -> bool {
        self.tree.tokens.kind(TokenIndex(self.previous())) == TokenKind::Dot
            && matches!(self.peek(), TokenKind::Identifier | TokenKind::Number | TokenKind::ParenOpen)
    }

    /// Reports the number from the token `first` to the last one consumed when it is no literal of R-262.
    fn number_check(&mut self, first: u32, place: NumberPlace) {
        let start = self.tree.tokens.range(TokenIndex(first)).start;
        let end = self.tree.tokens.range(TokenIndex(self.previous())).end;
        let text = self.source.get(start as usize..end as usize).unwrap_or_default();
        let dotted = matches!(place, NumberPlace::Operand { dot_leads, dot_trails } if dot_leads || dot_trails);
        if dotted || number_fault(text).is_some() {
            self.number_refuse(start, end, place);
        }
    }

    /// Reports the malformed number from the byte `start` to `end`, once, at its first wrong byte or at the `.` that
    /// misses a digit, with its fix. The number is judged with that digit, a `0`, in place, so an edit always writes a
    /// literal or a conversion of one.
    #[cold]
    fn number_refuse(&mut self, start: u32, end: u32, place: NumberPlace) {
        let text = self.source.get(start as usize..end as usize).unwrap_or_default();
        let (dot_leads, dot_trails) = match place {
            NumberPlace::Operand { dot_leads, dot_trails } => (dot_leads, dot_trails),
            NumberPlace::Member => (false, false),
        };
        let zero = |missing: bool| if missing { "0" } else { "" };
        let text = format!("{}{}{}", zero(dot_leads), String::from_utf8_lossy(text), zero(dot_trails));
        let span = |start: u32, end: u32| Span::new(self.file, start, end);
        let literal = span(start, end);
        let completed = if self.member_may_follow() { Applicability::Suggested } else { Applicability::Certain };
        let error = |message: &str, label: &str, primary: Span| {
            Diagnostic::error(Code::LiteralInvalid, message).with_primary(primary, label)
        };
        let dot_error = |dot: u32| {
            let message = "a float has a digit on both sides of its `.`";
            error(message, "a digit is missing beside this", span(dot, dot + 1))
        };
        let conversion = |diagnostic: Diagnostic, fix: String| {
            let help = format!("convert the number, `{fix}`");
            diagnostic.with_help(help).with_edit(Applicability::Suggested, literal, fix)
        };
        let diagnostic = match number_fault(text.as_bytes()) {
            None => {
                let (dot, at) = if dot_leads { (start, start) } else { (end - 1, end) };
                dot_error(dot).with_help("write the `0`").with_edit(completed, span(at, at), "0")
            }
            Some(fault) if dot_leads => {
                let fix = match fault {
                    NumberFault::WrongByte(offset) => suffix_fix(&text, offset),
                    _ => None,
                };
                let diagnostic = dot_error(start);
                match fix {
                    Some(fix) => conversion(diagnostic, fix),
                    None => diagnostic,
                }
            }
            Some(NumberFault::LeadingZero) => {
                let message = "a decimal literal starts with no `0`; `0o` starts an octal one";
                let decimal = leading_zeros_strip(&text);
                let octal = format!("0o{decimal}");
                // `00x10` without its zeros would be the hexadecimal `0x10`, which is no decimal.
                let decimal_reads =
                    number_radix(decimal.as_bytes()).0 == 10 && number_fault(decimal.as_bytes()).is_none();
                // A tuple's field is a decimal integer, so an octal is no reading of one.
                let octal_reads = !matches!(place, NumberPlace::Member) && number_fault(octal.as_bytes()).is_none();
                let mut diagnostic = error(message, "a leading `0`", span(start, start + 1));
                // The author may have meant either base, so each reading is a fix of its own and none is certain.
                if decimal_reads {
                    let help = format!("write the decimal `{decimal}`");
                    diagnostic = diagnostic.with_help(help).with_edit(Applicability::Suggested, literal, decimal);
                }
                if octal_reads {
                    let help = format!("write the octal `{octal}`");
                    diagnostic = diagnostic.with_help(help).with_edit(Applicability::Suggested, literal, octal);
                }
                diagnostic
            }
            Some(NumberFault::ExponentMissing) => {
                let message = "a hexadecimal float ends in its binary exponent, `p` and a decimal integer";
                let fix = format!("{}p0", zero(dot_trails));
                error(message, "no `p` exponent", literal).with_help(format!("append `{fix}`")).with_edit(
                    completed,
                    span(end, end),
                    fix,
                )
            }
            Some(NumberFault::DigitMissing) => {
                let message = match number_radix(text.as_bytes()) {
                    (_, prefix) if prefix == text.len() => format!("`{text}` has no digits after its prefix"),
                    _ => "this number ends where a digit must follow".to_owned(),
                };
                error(&message, "no digit at its end", literal)
            }
            Some(NumberFault::WrongByte(offset)) => {
                let message = wrong_byte_describe(&text, offset as usize);
                let at = start + offset;
                match suffix_fix(&text, offset) {
                    Some(fix) => conversion(error(&message, "a number takes no suffix", span(at, at + 1)), fix),
                    None => error(&message, "the first wrong byte", span(at, at + 1)),
                }
            }
        };
        self.tree.diagnostics.push(diagnostic);
    }

    /// Whether a reserved word stands at `offset` as a declared name, followed by what follows one, R-122.
    fn reserved_name_at(&self, offset: usize) -> bool {
        let follows = matches!(
            self.kind_at(offset + 1),
            TokenKind::Colon | TokenKind::ColonEqual | TokenKind::Semicolon | TokenKind::Comma | TokenKind::ParenClose
        );
        self.kind_at(offset).is_keyword() && (follows || self.symbol_at(offset + 1, b"="))
    }

    /// Whether the token here is its statement's last, a `;` or `}` after it.
    fn statement_ends_after(&self) -> bool {
        matches!(self.kind_at(1), TokenKind::Semicolon | TokenKind::BraceClose)
    }

    /// Whether a statement can open here, so a `;` before it separates two. A reserved word that ends its statement
    /// opens one only where it is a whole one, `break;`, and an operator may be a misspaced infix one.
    fn statement_starts(&self) -> bool {
        match self.peek() {
            TokenKind::Return | TokenKind::Break | TokenKind::Continue | TokenKind::True | TokenKind::False => true,
            TokenKind::Symbol => false,
            kind if kind.is_keyword() && self.statement_ends_after() => false,
            TokenKind::Pub | TokenKind::Const | TokenKind::Let | TokenKind::Defer => true,
            _ => self.whole_starts(0, NORMAL) || self.operand_starts(0, NORMAL),
        }
    }

    /// Reports a reserved word standing where a jump's label does, on its line, R-122: one that
    /// ends the statement or opens none. It stays for `semicolon_expect` to skip with the rest of its line, and any
    /// other word opens the next statement, after a missing `;`.
    fn reserved_word_refuse(&mut self, what: &str) {
        let stands = self.statement_ends_after() || !self.statement_starts();
        if self.peek().is_keyword() && !self.newline_before(0) && stands {
            self.name_expected(what);
        }
    }

    /// Reports the token here, which stands where a name does, as `expected` does, a reserved word as one, R-122.
    fn name_expected(&mut self, what: &str) {
        let word = self.peek().is_keyword().then(|| self.found_describe());
        if self.expected(what)
            && let (Some(word), Some(diagnostic)) = (word, self.tree.diagnostics.last_mut())
        {
            diagnostic.message = format!("expected {what}, found the reserved word {word}");
        }
    }

    /// The error node of a reserved word standing as a declared name, after `$` or `mut` too, reported once and passed
    /// over so what follows it still parses, R-122; 0 where none stands. `let true := f() else` matches the value
    /// `true`, R-276, and names nothing.
    #[inline]
    fn reserved_name(&mut self, what: &str) -> u32 {
        let opens = self.peek();
        if opens == TokenKind::Dollar || opens.is_keyword() { self.reserved_name_refuse(what) } else { 0 }
    }

    /// `reserved_name` where a reserved word, `$` or `mut` stands.
    fn reserved_name_refuse(&mut self, what: &str) -> u32 {
        let modifier = match self.peek() {
            TokenKind::Dollar => Some(NodeKind::CompileTime),
            TokenKind::Mut => Some(NodeKind::Mut),
            _ => None,
        };
        let value_pattern = matches!(self.peek(), TokenKind::True | TokenKind::False)
            && self.kind_at(1) == TokenKind::ColonEqual
            && self.tree.tokens.kind(TokenIndex(self.previous())) == TokenKind::Let;
        let modifier = modifier.filter(|_| self.reserved_name_at(1));
        if modifier.is_none() && (value_pattern || !self.reserved_name_at(0)) {
            return 0;
        }
        let first = self.token(0);
        if modifier.is_some() {
            self.advance();
        }
        self.name_expected(what);
        let word = self.leaf(NodeKind::Error);
        modifier.map_or(word, |kind| self.node(kind, first, [word, 0]))
    }

    /// A statement's `;`; when it is missing, the diagnostic stands at the empty span after the statement, where its fix
    /// inserts it, R-141. The fix is certain where the line, the block or the file ends there; a statement that goes on
    /// on the same line may lack an operator or a comma instead, so its fix is suggested and it is skipped to its end.
    /// A `limit` it goes on with starts no statement, so no `;` before it helps: the error is the reserved word, R-122.
    /// Any other reserved word that opens no statement, `1 else;`, is what is wrong too and stands in the error.
    fn semicolon_expect(&mut self) {
        // A `;` the statement ends in already went to the recovery from an error in it, which is the one to report,
        // R-142; a second `;` behind it would mend nothing.
        let found = self.eat(TokenKind::Semicolon);
        if found || self.tree.tokens.kind(TokenIndex(self.previous())) == TokenKind::Semicolon {
            return;
        }
        let goes_on = self.line_goes_on();
        if goes_on && self.peek() == TokenKind::Limit {
            self.limit_misplaced();
        } else if goes_on && self.peek().is_keyword() && !self.statement_starts() {
            self.name_expected("`;`");
        } else if self.expected("`;`") {
            let applicability =
                if goes_on || self.member_may_follow() { Applicability::Suggested } else { Applicability::Certain };
            let end = self.tree.tokens.range(TokenIndex(self.previous())).end;
            let after = Span::new(self.file, end, end);
            if let Some(mut diagnostic) = self.tree.diagnostics.pop() {
                diagnostic.labels.iter_mut().for_each(|label| label.span = after);
                let fixed = diagnostic.with_help("insert the missing `;`").with_edit(applicability, after, ";");
                self.tree.diagnostics.push(fixed);
            }
        }
        if goes_on {
            self.recovery_pending = true;
        }
    }

    /// Reports the `limit` here, which stands as a name or opens no clause, as the reserved word it is, R-122.
    fn limit_misplaced(&mut self) {
        if self.report_begins() {
            let range = self.tree.tokens.range(TokenIndex(self.token(0)));
            let message = "`limit` is a reserved word, here neither a name nor the start of a clause";
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(Span::new(self.file, range.start, range.end), "a reserved word");
            self.tree.diagnostics.push(diagnostic);
        }
    }

    /// The `;` after a block that ends a statement, which is no empty statement but an error, R-027, whose fix writes
    /// `replacement` for it; the statement keeps the token. Where a form took that block only because an operand before
    /// it failed, `guessed_end`, the `;` may be right and goes unreported, R-142; no other error of the statement, nor
    /// any inside its blocks, excuses it.
    fn semicolon_reject(&mut self, replacement: &str) {
        if self.guessed_end != self.position && self.report_begins() {
            let range = self.tree.tokens.range(TokenIndex(self.token(0)));
            let span = Span::new(self.file, range.start, range.end);
            let message = "a statement that ends in a block takes no `;`";
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(span, "the statement ends before this")
                .with_help("delete the `;`")
                .with_edit(Applicability::Certain, span, replacement);
            self.tree.diagnostics.push(diagnostic);
        }
        self.advance();
    }

    /// What follows the `;`s here on their line, `None` when a line break comes first.
    fn after_semicolons(&self) -> Option<TokenKind> {
        let next = (0..).find(|&offset| self.newline_before(offset) || self.kind_at(offset) != TokenKind::Semicolon)?;
        (!self.newline_before(next)).then(|| self.kind_at(next))
    }

    /// Whether an `else` or `in` after the `;`s here goes on with the form whose block ends before them.
    fn form_resumes(&self) -> bool {
        self.guessed_end != self.position && matches!(self.after_semicolons(), Some(TokenKind::Else | TokenKind::In))
    }

    /// Recovers when a statement left the rest of its line to skip, the `Error` node pushed on the stack.
    fn recovery_push(&mut self) {
        if self.recovery_pending {
            let skipped = self.recover();
            if skipped != 0 {
                self.stack.push(skipped);
            }
        }
    }

    /// Skips to the end of the statement's line, balanced over brackets: past a `;`, or before a `}`, the end, or a
    /// token on a later line outside any bracket, so the next line's statement survives. The skipped tokens are one
    /// `Error` node, 0 when none were.
    fn recover(&mut self) -> u32 {
        self.recovery_pending = false;
        let first = self.token(0);
        let start = self.position;
        let mut depth: u32 = 0;
        loop {
            if depth == 0 && self.position > start && self.newline_before(0) {
                break;
            }
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::Semicolon if depth == 0 => {
                    self.advance();
                    break;
                }
                TokenKind::BraceClose if depth == 0 => break,
                TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => depth += 1,
                TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => {
                    depth = depth.saturating_sub(1)
                }
                _ => {}
            }
            self.advance();
        }
        if self.position == start { 0 } else { self.node(NodeKind::Error, first, [0, 0]) }
    }

    /// Skips one token or one balanced bracket group as an `Error` node, 0 at a closer or the end.
    fn skip_group(&mut self) -> u32 {
        let first = self.token(0);
        if self.group_pass() { self.node(NodeKind::Error, first, [0, 0]) } else { 0 }
    }

    /// Passes one token or one balanced bracket group; false at a closer or the end, which it leaves.
    fn group_pass(&mut self) -> bool {
        let opener = matches!(self.peek(), TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen);
        if !opener {
            let closer = matches!(
                self.peek(),
                TokenKind::Eof | TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose
            );
            if !closer {
                self.advance();
            }
            return !closer;
        }
        let mut depth: u32 = 0;
        loop {
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => depth += 1,
                TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => {
                    depth -= 1;
                    if depth == 0 {
                        self.advance();
                        break;
                    }
                }
                _ => {}
            }
            self.advance();
        }
        true
    }

    /// Past `NESTING_MAX`: one diagnostic per file, and the operand from `start` with the rest of its enclosing group,
    /// up to that group's closer or a `;`, becomes one `Error` node, the operand's nodes so far dropped.
    fn too_deep(&mut self, start: OperandStart) -> u32 {
        self.limit_reached = false;
        let first = self.significant.get(start.position).copied().unwrap_or(0);
        if !self.deep_reported {
            self.deep_reported = true;
            let range = self.tree.tokens.range(TokenIndex(self.token(0)));
            let message = format!("nesting deeper than {NESTING_MAX}");
            let diagnostic = Diagnostic::error(Code::NestingTooDeep, &message)
                .with_primary(Span::new(self.file, range.start, range.end), message)
                .with_help("move the inner part into a constant or function of its own");
            self.tree.diagnostics.push(diagnostic);
        }
        self.nodes_drop(start);
        let mut depth: u32 = 0;
        loop {
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::Semicolon if depth == 0 => break,
                TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose if depth == 0 => break,
                TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => depth += 1,
                TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => depth -= 1,
                _ => {}
            }
            self.advance();
        }
        if self.position == start.position { 0 } else { self.node(NodeKind::Error, first, [0, 0]) }
    }

    fn operand_start(&self) -> OperandStart {
        OperandStart { nodes: self.tree.kinds.len(), extra: self.tree.extra.len(), position: self.position }
    }

    /// Drops the nodes built since `start`.
    fn nodes_drop(&mut self, start: OperandStart) {
        for column in [&mut self.tree.main_token, &mut self.tree.last_token] {
            column.truncate(start.nodes);
        }
        self.tree.kinds.truncate(start.nodes);
        self.tree.data.truncate(start.nodes);
        self.tree.extra.truncate(start.extra);
        let kept = self.tree.named_items.partition_point(|item| (item.node.0 as usize) < start.nodes);
        self.tree.named_items.truncate(kept);
    }

    // The file and statements.

    fn file_parse(&mut self) {
        let root = self.node(NodeKind::File, 0, [0, 0]);
        let mark = self.stack.len();
        // Where N0001 reports nothing the file opens with its scope line, a reserved word as its name included.
        let named = self.kind_at(1) == TokenKind::Identifier || !self.scope_line_reported;
        if self.peek() == TokenKind::Scope && named {
            let line = self.scope_line(self.scope_line_reported);
            self.stack.push(line);
            self.recovery_push();
        }
        self.statements(Statements::File);
        let start = self.tree.extra.len() as u32;
        self.tree.extra.extend_from_slice(&self.stack[mark..]);
        self.stack.truncate(mark);
        let end = self.tree.extra.len() as u32;
        self.tree.data[root as usize] = [start, end];
        self.tree.last_token[root as usize] = self.tree.tokens.count().saturating_sub(1);
    }

    /// `scope name(parameters) requires ...;`, then `@single` and `@override_syntax` on the lines after, R-238, R-073;
    /// `semicolon_reported` when N0001 already names its missing `;`.
    fn scope_line(&mut self, semicolon_reported: bool) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        let name = if self.name_at(0) {
            self.leaf(NodeKind::Identifier)
        } else {
            self.name_expected("a name");
            self.leaf(NodeKind::Error)
        };
        self.stack.push(name);
        let parameters = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            self.list(NodeKind::ParameterList, TokenKind::ParenClose, Item::Parameter).0
        } else {
            0
        };
        self.stack.push(parameters);
        let requires = if self.peek() == TokenKind::Requires { self.requires() } else { 0 };
        self.stack.push(requires);
        if semicolon_reported {
            // What follows a reported line's name is the rest of a mistyped one, unless a declaration starts there.
            let rest = !self.eat(TokenKind::Semicolon) && !self.newline_before(0) && !self.peek().starts_declaration();
            self.recovery_pending |= rest;
        } else {
            self.semicolon_expect();
        }
        let marks_first = self.token(0);
        let marks_mark = self.stack.len();
        while self.peek() == TokenKind::At
            && self.adjacent(1)
            && matches!(self.text_at(1), b"single" | b"override_syntax")
        {
            let mark_first = self.advance();
            let operand = self.leaf(NodeKind::Identifier);
            let mark_node = self.node(NodeKind::Mark, mark_first, [operand, 0]);
            self.stack.push(mark_node);
        }
        let marks = if self.stack.len() > marks_mark {
            self.list_node(NodeKind::Annotations, marks_first, marks_mark)
        } else {
            0
        };
        self.stack.push(marks);
        self.list_node(NodeKind::ScopeLine, first, mark)
    }

    /// Statements up to a `}` or the end, pushed on the stack; a stray token is skipped as an `Error` node.
    fn statements(&mut self, mode: Statements) {
        loop {
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::BraceClose if mode != Statements::File => break,
                _ => {}
            }
            let start = self.position;
            let statement = match mode {
                Statements::Members(aggregate) => self.member(aggregate),
                Statements::File | Statements::Scope => self.scope_statement(mode),
                Statements::Block | Statements::Quote => self.statement(mode),
            };
            if statement != 0 {
                self.stack.push(statement);
            }
            self.recovery_push();
            if self.position == start {
                let skipped = self.skip_group();
                if skipped == 0 {
                    let first = self.advance();
                    let error = self.node(NodeKind::Error, first, [0, 0]);
                    self.stack.push(error);
                } else {
                    self.stack.push(skipped);
                }
            }
        }
    }

    /// A statement of a scope, which holds `const` declarations alone, R-210: any other is parsed whole and is one error
    /// at its first token, unless it reported one of its own or the lexer reported one of its tokens or the next. A
    /// malformed number in it is another mistake, which hides none, R-142.
    fn scope_statement(&mut self, mode: Statements) -> u32 {
        let start = self.position;
        let reported = self.tree.diagnostics.len();
        let statement = self.statement(mode);
        let item = match self.tree.kinds.get(statement as usize) {
            Some(NodeKind::Annotated) => self.tree.data[statement as usize][1],
            _ => statement,
        };
        let holds = match self.tree.kinds.get(item as usize) {
            Some(NodeKind::ScopeLine) => true,
            Some(NodeKind::Declaration) => self.tree.tokens.kind(TokenIndex(self.first_token(item))) != TokenKind::Let,
            _ => false,
        };
        let silent = self.tree.diagnostics[reported..].iter().all(|error| error.code == Code::LiteralInvalid)
            && !(start..=self.position).any(|position| {
                self.significant.get(position).is_some_and(|&token| self.tree.tokens.kind(TokenIndex(token)).is_error())
            });
        if statement != 0 && !holds && silent {
            let end = std::mem::replace(&mut self.position, start);
            self.expected("a `const` declaration");
            self.position = end;
        }
        statement
    }

    /// One statement of a run of `mode`. A scope line below the file's start, which N0001 already reports, is a
    /// `ScopeLine` here and reported no further.
    fn statement(&mut self, mode: Statements) -> u32 {
        let first = self.token(0);
        match self.peek() {
            TokenKind::Scope if self.scope_line_misplaced() => self.scope_line(false),
            TokenKind::At | TokenKind::Hash => self.statement_annotated(),
            TokenKind::Pub | TokenKind::Const | TokenKind::Let if !self.distinct_starts(0) => self.declaration(),
            TokenKind::Return => {
                self.advance();
                let value = if self.statement_ends() { 0 } else { self.chain(NORMAL) };
                let next_opens = self.newline_before(0)
                    || self.peek().is_keyword() && !self.statement_ends_after() && self.statement_starts();
                if value == 0 && !self.statement_ends() && !next_opens {
                    self.name_expected("a value");
                }
                self.semicolon_expect();
                self.node(NodeKind::Return, first, [value, 0])
            }
            TokenKind::Break | TokenKind::Continue => {
                let kind = if self.peek() == TokenKind::Break { NodeKind::Break } else { NodeKind::Continue };
                self.advance();
                let label = if self.name_at(0) {
                    self.leaf(NodeKind::Identifier)
                } else {
                    self.reserved_word_refuse("a label");
                    0
                };
                let value = if kind == NodeKind::Break && label != 0 && !self.statement_ends() {
                    self.value_expect()
                } else {
                    0
                };
                self.semicolon_expect();
                self.node(kind, first, [label, value])
            }
            TokenKind::Defer => {
                self.advance();
                let arguments = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
                    self.list(NodeKind::ArgumentList, TokenKind::ParenClose, Item::Argument).0
                } else {
                    0
                };
                let expression = self.chain(STATEMENT);
                if expression == 0 {
                    self.expected("an expression to defer");
                }
                self.statement_end(expression, Statements::Scope);
                self.node(NodeKind::Defer, first, [arguments, expression])
            }
            TokenKind::Semicolon => {
                if self.expected("a statement")
                    && let Some(diagnostic) = self.tree.diagnostics.pop()
                {
                    // nya has no empty statement, so the `;` goes, R-027.
                    let range = self.tree.tokens.range(TokenIndex(first));
                    let span = Span::new(self.file, range.start, range.end);
                    let fixed = diagnostic.with_help("delete the `;`").with_edit(Applicability::Certain, span, "");
                    self.tree.diagnostics.push(fixed);
                }
                self.leaf(NodeKind::Error)
            }
            _ => {
                let expression = self.chain(STATEMENT);
                if expression == 0 {
                    self.expected("a statement");
                    // A reserved word standing as a name, `limit = 3;`, takes the rest of its line with it.
                    self.recovery_pending =
                        self.peek().is_keyword() && self.kind_at(1) == TokenKind::Symbol || self.reserved_name_at(0);
                    return 0;
                }
                // A label after the clause, `loop limit none :outer {`, is one error, its line skipped with it.
                let slots = self.tree.data[expression as usize];
                if self.tree.kinds[expression as usize] == NodeKind::Loop
                    && self.tree.extra[slots[1] as usize - 1] == 0
                    && !self.statement_ends()
                    && !self.newline_before(0)
                {
                    self.recovery_pending = true;
                }
                self.statement_end(expression, mode);
                self.node(NodeKind::ExpressionStatement, first, [expression, 0])
            }
        }
    }

    /// Whether the `scope` here opens a scope line below the file's start.
    fn scope_line_misplaced(&self) -> bool {
        self.peek() == TokenKind::Scope && self.scope_line_reported && self.kind_at(1) == TokenKind::Identifier
    }

    /// The `;` after a statement's `expression` in a run of `mode`: none after one that ends in a block, R-027, nor
    /// after a block's value, which an assignment is not, R-269, but in a `quote`, whose code may be one, R-255.
    fn statement_end(&mut self, expression: u32, mode: Statements) {
        let value = self.peek() == TokenKind::BraceClose
            && (mode == Statements::Quote
                || (mode == Statements::Block && !self.tree.is_assignment(NodeIndex(expression), self.source)));
        if expression != 0 && self.tree.ends_in_block(NodeIndex(expression)) {
            if self.peek() == TokenKind::Semicolon {
                // Without the `;` a name on the `}`'s line would go on with the form, R-270: `if a { }; go();`.
                let next = self.after_semicolons();
                let joins = self.tree.kind(NodeIndex(expression)) == NodeKind::Form
                    && matches!(next, Some(TokenKind::Identifier | TokenKind::PrefixedString | TokenKind::With));
                self.semicolon_reject(if joins { "\n" } else { "" });
            }
        } else if expression == 0 || !value {
            self.semicolon_expect();
        }
    }

    /// Marks and tags, then what they stand before, R-073: a declaration, or a block after marks alone, `@trace`'s.
    fn statement_annotated(&mut self) -> u32 {
        let first = self.token(0);
        let (annotations, marks_only) = self.annotations();
        let item = match self.peek() {
            TokenKind::Pub | TokenKind::Const | TokenKind::Let if !self.distinct_starts(0) => self.declaration(),
            TokenKind::BraceOpen if marks_only => self.statement(Statements::Block),
            TokenKind::Scope if self.scope_line_misplaced() => self.scope_line(false),
            _ => {
                self.expected("a declaration or a marked block");
                self.recovery_pending = !self.newline_before(0);
                0
            }
        };
        self.node(NodeKind::Annotated, first, [annotations, item])
    }

    fn statement_ends(&self) -> bool {
        matches!(self.peek(), TokenKind::Semicolon | TokenKind::BraceClose | TokenKind::Eof)
    }

    /// `pub const name: T := value requires ... ;` or `let mut name := value requires ... else { ... };`, R-027, R-210:
    /// name, type, value, requires and `else` block, an `=` standing only after a type.
    fn declaration(&mut self) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        let is_let = !self.eat(TokenKind::Pub) && self.eat(TokenKind::Let);
        if is_let {
            if !self.reserved_name_at(0) {
                self.eat(TokenKind::Mut);
            }
        } else if !self.eat(TokenKind::Const) {
            self.expected("`const`");
            self.eat(TokenKind::Let);
        }
        let name = self.pattern("a name", is_let, |parser| parser.operand(OPERAND));
        self.stack.push(name);
        let declared_type = if self.eat(TokenKind::Colon) { self.type_expect() } else { 0 };
        self.stack.push(declared_type);
        if declared_type == 0 && self.peek() != TokenKind::ColonEqual {
            self.expected("`:=`, or `:` and a type");
        }
        let valued = if declared_type == 0 {
            self.eat(TokenKind::ColonEqual) || self.symbol_eat(b"=")
        } else {
            self.symbol_eat(b"=")
        };
        let value = if valued { self.value_expect() } else { 0 };
        self.stack.push(value);
        let requires = if self.peek() == TokenKind::Requires { self.requires() } else { 0 };
        self.stack.push(requires);
        let otherwise = if is_let && self.eat(TokenKind::Else) { self.block_expect() } else { 0 };
        self.stack.push(otherwise);
        self.semicolon_expect();
        self.list_node(NodeKind::Declaration, first, mark)
    }

    /// What a declaration names or takes apart: an operand, but no type's own expression, whose word is no name, R-122.
    /// A `const` names what it declares, so no literal stands there as one does in a `let` that takes a value apart.
    fn pattern(&mut self, what: &str, is_let: bool, read: fn(&mut Self) -> u32) -> u32 {
        let word = self.reserved_name(what);
        if word != 0 {
            return word;
        }
        let unnamed = match self.peek() {
            TokenKind::Scope | TokenKind::Struct | TokenKind::Union | TokenKind::Enum => true,
            TokenKind::Pub | TokenKind::Distinct => self.distinct_starts(0),
            TokenKind::Number
            | TokenKind::String
            | TokenKind::PrefixedString
            | TokenKind::Character
            | TokenKind::True
            | TokenKind::False => {
                let suffixed =
                    matches!(self.kind_at(1), TokenKind::Dot | TokenKind::ParenOpen | TokenKind::BracketOpen)
                        && self.adjacent(1);
                !is_let && !suffixed
            }
            _ => false,
        };
        if unnamed {
            self.expected(what);
        }
        let items = self.tree.named_items.len();
        let node = read(self);
        if node == 0 {
            self.expected(what);
        }
        self.items_place(items, if is_let { ItemPlace::Pattern } else { ItemPlace::Constant });
        node
    }

    /// Gives the literals since `from` their place, once what holds them is known: a variant's payload is what the
    /// variant is, `.circle(.{ radius as r })`.
    fn items_place(&mut self, from: usize, place: ItemPlace) {
        for item in &mut self.tree.named_items[from..] {
            if item.place == ItemPlace::Value {
                item.place = place;
            }
        }
    }

    /// Ends the open places since `from` where no pattern reaches out: a function, a block, a type's members and the
    /// file. What is a literal still is one, and `pattern_names_check` has nothing to say about its `field = value`,
    /// nor about what only resolution reads.
    fn items_settle(&mut self, from: usize) {
        if self.tree.named_items.len() == from {
            return;
        }
        self.items_place(from, ItemPlace::Literal);
        let tree = &mut self.tree;
        let mut kept = from;
        for index in from..tree.named_items.len() {
            let item = tree.named_items[index];
            let is_dropped = match item.place {
                ItemPlace::Unresolved => true,
                ItemPlace::Literal => tree.kinds[item.node.0 as usize] != NodeKind::Rename,
                ItemPlace::Value | ItemPlace::Pattern | ItemPlace::Constant => false,
            };
            if !is_dropped {
                tree.named_items[kept] = item;
                kept += 1;
            }
        }
        tree.named_items.truncate(kept);
    }

    /// An item of a `.{ }`: a value, `field = value`, or a pattern's `field as name`, R-212. One that gives a field a
    /// plain name is kept in `named_items`.
    fn initializer(&mut self) -> u32 {
        let node = self.chain(FIELD);
        let kind = self.tree.kinds.get(node as usize).copied();
        if kind == Some(NodeKind::Identifier) && self.peek() == TokenKind::As {
            let first = self.first_token(node);
            self.advance();
            let name = if self.peek() == TokenKind::Identifier {
                self.leaf(NodeKind::Identifier)
            } else {
                self.name_expected("a new name after `as`");
                0
            };
            let rename = self.node(NodeKind::Rename, first, [node, name]);
            if name != 0 {
                self.tree.named_items.push(NamedItem { node: NodeIndex(rename), place: ItemPlace::Value });
            }
            return rename;
        }
        if kind == Some(NodeKind::Chain) && self.tree.field_named(NodeIndex(node), self.source).is_some() {
            self.tree.named_items.push(NamedItem { node: NodeIndex(node), place: ItemPlace::Value });
        }
        node
    }

    /// A chain of operands, as `-1` is one in `let -1 := value`.
    fn operand_chain(&mut self) -> u32 {
        self.chain(OPERAND)
    }

    fn symbol_eat(&mut self, text: &[u8]) -> bool {
        let found = self.symbol_at(0, text);
        if found {
            self.advance();
        }
        found
    }

    fn type_expect(&mut self) -> u32 {
        let node = self.chain(TYPE);
        if node == 0 {
            self.expected("a type");
        }
        node
    }

    fn value_expect(&mut self) -> u32 {
        let node = self.chain(NORMAL);
        if node == 0 {
            self.expected("a value");
        }
        node
    }

    fn block_expect(&mut self) -> u32 {
        if self.peek() == TokenKind::BraceOpen {
            return self.block(Statements::Block);
        }
        self.expected("`{`");
        0
    }

    /// A member with its marks and tags: a struct's `name: T = value;`, a union's `name: T;` or `name;`, or an enum's
    /// `name = value;` or `name;`.
    fn member(&mut self, aggregate: NodeKind) -> u32 {
        self.visibility_refuse();
        let first = self.token(0);
        if matches!(self.peek(), TokenKind::At | TokenKind::Hash) {
            let annotations = self.annotations().0;
            let item = self.member(aggregate);
            return self.node(NodeKind::Annotated, first, [annotations, item]);
        }
        if self.peek() != TokenKind::Identifier {
            self.name_expected("a field");
            self.recovery_pending = true;
            return 0;
        }
        let mark = self.stack.len();
        let name = self.leaf(NodeKind::Identifier);
        self.stack.push(name);
        let field_type = if aggregate != NodeKind::Enum && self.eat(TokenKind::Colon) { self.type_expect() } else { 0 };
        if aggregate == NodeKind::Struct && field_type == 0 {
            self.expected("`:` and the field's type");
        }
        self.stack.push(field_type);
        let value = if aggregate != NodeKind::Union && self.symbol_eat(b"=") { self.value_expect() } else { 0 };
        self.stack.push(value);
        self.semicolon_expect();
        self.list_node(NodeKind::Field, first, mark)
    }

    /// How many visibility words stand before a member's name: one in `pub x: u32;`, two in `private pub x: u32;` and
    /// none in `private: u32;`, a field of that name.
    fn visibility_count(&self) -> usize {
        let is_word = |offset: usize| match self.kind_at(offset) {
            TokenKind::Pub => true,
            TokenKind::Identifier => VISIBILITY_WORDS.contains(&self.text_at(offset)),
            _ => false,
        };
        let mut words = 0;
        while is_word(words) {
            words += 1;
        }
        // The last word is the name where no other name follows.
        while words > 0 && self.kind_at(words) != TokenKind::Identifier {
            words -= 1;
        }
        words
    }

    /// Refuses the visibility words before a member, R-028, one error for all of them, and passes over them.
    fn visibility_refuse(&mut self) {
        let words = self.visibility_count();
        if words == 0 {
            return;
        }
        let range = |parser: &Self, offset| parser.tree.tokens.range(TokenIndex(parser.token(offset)));
        let (start, end, name) = (range(self, 0).start, range(self, words - 1).end, range(self, words).start);
        let written: Vec<_> = (0..words).map(|offset| String::from_utf8_lossy(self.text_at(offset))).collect();
        let written = written.join(" ");
        let message = format!("a field has no visibility, and `{written}` goes");
        let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
            .with_primary(Span::new(self.file, start, end), "no word stands before a field")
            .with_note("every field is readable wherever its type is")
            .with_help(format!("remove `{written}`"))
            .with_edit(Applicability::Certain, Span::new(self.file, start, name), "");
        self.tree.diagnostics.push(diagnostic);
        for _ in 0..words {
            self.advance();
        }
    }

    /// Marks and tags, `@name(arguments)` and `#Name.{ ... }`, R-073, and whether they are marks alone.
    fn annotations(&mut self) -> (u32, bool) {
        let first = self.token(0);
        let stack_mark = self.stack.len();
        let mut marks_only = true;
        while matches!(self.peek(), TokenKind::At | TokenKind::Hash) {
            let annotation = if self.peek() == TokenKind::At {
                self.mark()
            } else {
                marks_only = false;
                let tag_first = self.advance();
                let value = self.operand(OPERAND);
                if value == 0 {
                    self.expected("a tag's value");
                }
                self.node(NodeKind::Tag, tag_first, [value, 0])
            };
            self.stack.push(annotation);
        }
        (self.list_node(NodeKind::Annotations, first, stack_mark), marks_only)
    }

    /// `@name.name(arguments)`: each name any word, `@not` included, and touching its `@` or `.`, the arguments
    /// touching the name.
    fn mark(&mut self) -> u32 {
        let mark_first = self.advance();
        let word_touches = |parser: &Self| {
            parser.adjacent(0) && (parser.peek() == TokenKind::Identifier || parser.peek().is_keyword())
        };
        if !word_touches(self) {
            self.expected("a mark's name");
            return self.node(NodeKind::Mark, mark_first, [0, 0]);
        }
        let name_first = self.token(0);
        let mut name = self.leaf(NodeKind::Identifier);
        while self.peek() == TokenKind::Dot && self.adjacent(0) {
            self.advance();
            if word_touches(self) {
                self.advance();
            } else {
                self.expected("a mark's name");
            }
            name = self.node(NodeKind::Member, name_first, [name, 0]);
        }
        if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            let arguments = self.list(NodeKind::ArgumentList, TokenKind::ParenClose, Item::Argument).0;
            name = self.node(NodeKind::Call, name_first, [name, arguments]);
        }
        self.node(NodeKind::Mark, mark_first, [name, 0])
    }

    /// The `requires` and `limit` clauses of a function or a type, 0 for one it lacks. R-067 puts `limit` after
    /// `requires`, so a `requires` after a `limit` ends the clauses and is unexpected.
    fn clauses(&mut self) -> (u32, u32) {
        let requires = if self.peek() == TokenKind::Requires { self.requires() } else { 0 };
        let limit = if self.peek() == TokenKind::Limit { self.limit() } else { 0 };
        (requires, limit)
    }

    /// `requires` and its entries, joined by `and`, `T: Interface` among them, R-240.
    fn requires(&mut self) -> u32 {
        let first = self.advance();
        let condition = self.chain(REQUIRES);
        if condition == 0 {
            self.expected("a condition");
        }
        self.node(NodeKind::Requires, first, [condition, 0])
    }

    /// `limit depth N and calls N`, `limit iterations N` or `limit none`, R-067: entries joined by `and`, each a word
    /// before its bound, or a name alone. A `limit` that neither an entry
    /// nor a bound follows, `return count limit;`, is misplaced; `limit 8` is a clause that lacks its word.
    fn limit(&mut self) -> u32 {
        if !self.operand_starts(1, BINDING) {
            self.limit_misplaced();
        }
        // `count < limit { }` is one error, reported at the `limit` that stands where an operand should.
        let misplaced = self.position == self.diagnosed_at;
        let first = self.advance();
        if misplaced {
            self.diagnosed_at = self.position;
        }
        let mark = self.stack.len();
        loop {
            if self.peek() != TokenKind::Identifier {
                self.expected("`depth`, `calls`, `iterations` or `none`");
                break;
            }
            let bounded = self.operand_starts(1, BINDING);
            let entry = self.leaf(if bounded { NodeKind::Word } else { NodeKind::Identifier });
            self.stack.push(entry);
            if bounded {
                let bound = self.chain(BINDING);
                self.stack.push(bound);
            }
            if !self.eat(TokenKind::And) {
                break;
            }
        }
        self.list_node(NodeKind::Limit, first, mark)
    }

    // Expressions.

    /// An operator chain, flat: operands and the operators between them, R-269, fixity by spacing, R-257. One
    /// operand alone is returned as itself, and so is an expression that stands whole.
    fn chain(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        let mut place = context;
        let is_type = matches!(context.whole, Whole::Function | Whole::FunctionType);
        let functions = is_type || context.whole == Whole::All;
        let depth = self.depth;
        // The named items before the pattern after an `is`.
        let mut tested = None;
        loop {
            self.depth = depth;
            if place.whole != Whole::None && self.whole_starts(0, place) {
                let context = Context { statement: place.statement, ..context };
                let whole =
                    if is_type { self.function_operand(context) } else { self.bounded(|parser| parser.whole(context)) };
                if whole != 0 {
                    self.stack.push(whole);
                }
                break;
            }
            place.whole = Whole::None;
            let may_operate = matches!(self.peek(), TokenKind::Symbol | TokenKind::Dot | TokenKind::Not);
            let (start, operand_mark) = (self.operand_start(), self.stack.len());
            while may_operate && (self.peek() == TokenKind::Not || (self.operator_at(0) && !self.spaced_right(0))) {
                self.prefix_operator();
            }
            if self.limit_reached {
                self.stack.truncate(operand_mark);
                let deep = self.too_deep(start);
                if deep != 0 {
                    self.stack.push(deep);
                }
                break;
            }
            if may_operate && self.operator_at(0) {
                let operator = self.operator(Fixity::Nullary);
                self.stack.push(operator);
            } else if functions && self.peek() == TokenKind::Fn && self.stack.len() > mark {
                let function = self.function_operand(if is_type { context } else { TYPE });
                if function != 0 {
                    self.stack.push(function);
                }
                break;
            } else if self.operand_starts(0, place) || self.mutable_starts(mark) {
                let operand = self.chain_operand(place);
                if let Some(items) = tested.take() {
                    self.items_place(items, ItemPlace::Pattern);
                }
                if operand == 0 {
                    break;
                }
                self.stack.push(operand);
            } else {
                if self.stack.len() > mark {
                    self.operand_expected("an operand");
                }
                break;
            }
            // Most chains are one operand, which none of these follows.
            if !matches!(
                self.peek(),
                TokenKind::Symbol | TokenKind::Dot | TokenKind::And | TokenKind::Or | TokenKind::Is | TokenKind::In
            ) {
                break;
            }
            while !self.spaced_left(0) && self.spaced_right(0) && self.operator_at(0) {
                let operator = self.operator(Fixity::Postfix);
                self.stack.push(operator);
            }
            if place.assigns != Assigns::Never && self.assignment_starts(place, mark) {
                place.whole = if place.assigns == Assigns::Form { Whole::None } else { Whole::All };
                place.assigns = Assigns::Never;
                // The assignment ends the statement with its own `;`, not the form that is its value.
                place.statement = false;
            } else {
                let infix = match self.peek() {
                    TokenKind::And => !place.and_ends,
                    TokenKind::Or | TokenKind::Is => true,
                    TokenKind::In => !place.in_ends,
                    TokenKind::Symbol | TokenKind::Dot => {
                        self.spaced_left(0) == self.spaced_right(0) && self.operator_at(0)
                    }
                    _ => false,
                };
                if !infix {
                    break;
                }
            }
            if self.peek() == TokenKind::Is {
                tested = Some(self.tree.named_items.len());
            }
            let operator = self.operator(Fixity::Infix);
            self.stack.push(operator);
        }
        self.depth = depth;
        match self.stack.len() - mark {
            0 => 0,
            1 if self.tree.kinds.get(self.stack[mark] as usize) != Some(&NodeKind::Operator) => {
                self.stack.pop().unwrap_or(0)
            }
            _ => self.list_node(NodeKind::Chain, first, mark),
        }
    }

    /// Pushes a prefix operator. Touching on both sides makes it infix, R-257, and an infix operator here has no left
    /// operand. Joined `*` and `&` are one token of an operator each, so each is a level of nesting, as is any other
    /// operator; the level of `&mut` is its `mut`'s.
    fn prefix_operator(&mut self) {
        if self.peek() == TokenKind::Symbol && !self.spaced_left(0) {
            self.expected("an operand");
        }
        let symbol = self.text_at(0);
        let joined = symbol.iter().all(|byte| matches!(byte, b'*' | b'&'));
        let symbols = if joined { symbol.len() } else { 1 };
        let operator = self.operator(Fixity::Prefix);
        self.stack.push(operator);
        let levels = symbols - usize::from(self.peek() == TokenKind::Mut);
        for _ in 0..levels {
            if !self.nest() {
                return;
            }
        }
    }

    /// An operand of a chain with what its place adds: a `let` entry, a `T: Interface`, or `mut` after an operator.
    fn chain_operand(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        match self.peek() {
            TokenKind::Let => self.binding(),
            TokenKind::Mut => self.bounded(|parser| parser.nested(|parser| parser.mutable(context))),
            _ => {
                let operand = self.operand(context);
                if !context.interfaces || operand == 0 || !self.eat(TokenKind::Colon) {
                    return operand;
                }
                let interface = self.chain(BINDING);
                if interface == 0 {
                    self.expected("an interface");
                }
                self.node(NodeKind::Named, first, [operand, interface])
            }
        }
    }

    /// `mut` right after a symbol operator of the chain from `mark`, `&mut x` and `*mut T`.
    fn mutable_starts(&self, mark: usize) -> bool {
        self.peek() == TokenKind::Mut && self.previous_is_operator() && self.stack.len() > mark
    }

    /// `mut` and what it stands before, `x` or, in `*mut *T`, a chain of prefix operators and their operand.
    fn mutable(&mut self, context: Context) -> u32 {
        let first = self.advance();
        let inner = self.prefixed("an operand after `mut`", context);
        self.node(NodeKind::Mut, first, [inner, 0])
    }

    /// An operand or a chain of prefix operators before one, `*mut u8`, which no infix operator goes on.
    fn prefixed(&mut self, what: &str, context: Context) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        while self.operator_at(0) && !self.spaced_right(0) {
            self.prefix_operator();
        }
        let context = Context { clauses: context.clauses, ..OPERAND };
        let operand = if self.mutable_starts(mark) {
            self.nested(|parser| parser.mutable(context))
        } else {
            self.operand(context)
        };
        if operand == 0 {
            self.operand_expected(what);
        }
        if self.stack.len() == mark {
            return operand;
        }
        if operand != 0 {
            self.stack.push(operand);
        }
        self.list_node(NodeKind::Chain, first, mark)
    }

    /// A function literal after an operator, the last operand of its chain: one without braces stands in parentheses
    /// there, R-219.
    fn function_operand(&mut self, context: Context) -> u32 {
        let function = self.operand(context);
        let body = match self.tree.kinds.get(function as usize) {
            Some(NodeKind::Function) => self.tree.extra[self.tree.data[function as usize][1] as usize - 1],
            _ => 0,
        };
        if body != 0 && self.tree.kind(NodeIndex(body)) != NodeKind::Block {
            let range = self.tree.byte_range(NodeIndex(function));
            let message = "a function literal without braces is no operand";
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(Span::new(self.file, range.start, range.end), message)
                .with_help("write it in parentheses, or its body in braces");
            self.tree.diagnostics.push(diagnostic);
        }
        function
    }

    /// Whether the token here assigns in this place, the chain so far from `mark` its left side. `=` and R-116's
    /// compound assignments are the statement's own, never operators, so R-257's spacing does not read them.
    fn assignment_starts(&self, context: Context, mark: usize) -> bool {
        let text = self.text_at(0);
        if self.peek() != TokenKind::Symbol || !is_assignment(text) {
            return false;
        }
        match context.assigns {
            Assigns::Never => false,
            Assigns::Statement => true,
            Assigns::Form => {
                let left = self.stack.get(mark).map(|&node| self.tree.kind(NodeIndex(node)));
                text == b"=" && left != Some(NodeKind::LetOperand)
            }
            Assigns::Field => {
                let left = self.stack.get(mark).map(|&node| self.tree.kind(NodeIndex(node)));
                let named = matches!(left, Some(NodeKind::Identifier | NodeKind::EnumLiteral));
                text == b"=" && named && self.stack.len() == mark + 1
            }
        }
    }

    /// A symbol run at `offset` that is an operator: an assignment is none, R-116, R-269.
    #[inline]
    fn operator_at(&self, offset: usize) -> bool {
        match self.kind_at(offset) {
            TokenKind::Symbol => !is_assignment(self.text_at(offset)),
            TokenKind::Dot => self.in_operator_name && self.operator_length(offset) == 2,
            _ => false,
        }
    }

    /// The tokens of the operator at `offset`: two for a name's `.+`, which the checker reports, R-192.
    fn operator_length(&self, offset: usize) -> usize {
        let dotted = self.in_operator_name
            && self.kind_at(offset) == TokenKind::Dot
            && self.kind_at(offset + 1) == TokenKind::Symbol
            && self.adjacent(offset + 1);
        1 + usize::from(dotted)
    }

    fn previous_is_operator(&self) -> bool {
        let previous = TokenIndex(self.previous());
        self.tree.tokens.kind(previous) == TokenKind::Symbol
            && !is_assignment(self.tree.tokens.text(previous, self.source))
    }

    fn operator(&mut self, fixity: Fixity) -> u32 {
        let length = self.operator_length(0);
        let first = self.advance();
        if length == 2 {
            self.advance();
        }
        self.node(NodeKind::Operator, first, [fixity as u32, 0])
    }

    /// A hole of an operator's name, an operand and never a form's word.
    fn hole_at(&self, offset: usize) -> bool {
        self.in_operator_name && self.text_at(offset) == b"_"
    }

    /// A name, which no reserved word of R-122 is.
    fn name_at(&self, offset: usize) -> bool {
        self.kind_at(offset) == TokenKind::Identifier
    }

    /// The token at `offset` is spaced from the one before and starts what a form's word stands before: an operand, a
    /// `let`, a `limit` clause, or a `{` where blocks may stand.
    fn form_goes_on(&self, offset: usize, context: Context) -> bool {
        !self.adjacent(offset)
            && match self.kind_at(offset) {
                TokenKind::Let | TokenKind::Limit => true,
                // A word of the form, as `in` and `else`, which start no expression, are.
                TokenKind::With => false,
                TokenKind::Symbol => !self.spaced_right(offset) && self.operator_at(offset) && !self.postfix_at(offset),
                _ => self.operand_starts(offset, context) || self.whole_starts(offset, context),
            }
    }

    /// Whether an expression that stands whole starts at `offset` where `context` takes one.
    fn whole_starts(&self, offset: usize, context: Context) -> bool {
        let all = context.whole == Whole::All;
        match self.kind_at(offset) {
            // A leading word, R-270: a name where a statement or a value starts that a form goes on after.
            TokenKind::Identifier => all && !self.hole_at(offset) && self.form_goes_on(offset + 1, NORMAL),
            TokenKind::If
            | TokenKind::For
            | TokenKind::While
            | TokenKind::Unroll
            | TokenKind::Tail
            | TokenKind::With
            | TokenKind::Switch
            | TokenKind::Loop => all || context.whole == Whole::Reserved,
            TokenKind::Fn => all || matches!(context.whole, Whole::Function | Whole::FunctionType),
            TokenKind::Block
            | TokenKind::Quote
            | TokenKind::Asm
            | TokenKind::At
            | TokenKind::BraceOpen
            | TokenKind::BracketOpen => all,
            _ => false,
        }
    }

    /// Whether an operand of a chain starts at `offset`, a prefix operator before it included.
    fn operand_starts(&self, offset: usize, context: Context) -> bool {
        match self.kind_at(offset) {
            TokenKind::Identifier
            | TokenKind::Number
            | TokenKind::String
            | TokenKind::StringUnterminated
            | TokenKind::PrefixedString
            | TokenKind::PrefixedStringUnterminated
            | TokenKind::Character
            | TokenKind::CharacterUnterminated
            | TokenKind::True
            | TokenKind::False
            | TokenKind::ParenOpen
            | TokenKind::Dollar
            | TokenKind::Struct
            | TokenKind::Union
            | TokenKind::Enum
            | TokenKind::Scope
            | TokenKind::Not
            | TokenKind::Invalid
            | TokenKind::InvalidUtf8
            | TokenKind::TooLarge => true,
            TokenKind::Pub | TokenKind::Distinct => self.distinct_starts(offset),
            TokenKind::Let => context.bindings,
            TokenKind::Dot if !self.operator_at(offset) => {
                let next = self.kind_at(offset + 1);
                next == TokenKind::BraceOpen
                    || next == TokenKind::Identifier
                    || next.is_keyword()
                    || next == TokenKind::Number && self.adjacent(offset + 1)
            }
            TokenKind::Symbol | TokenKind::Dot => self.operator_at(offset) && !self.spaced_right(offset),
            _ => false,
        }
    }

    /// An operand: a primary and what follows it touching, members, calls, indexes and literals, or, where `context`
    /// takes one, an expression that stands whole and so takes no suffix. A primary that holds others is one level of
    /// nesting and each suffix one more, R-378's bound; past it the operand is `too_deep`.
    fn operand(&mut self, context: Context) -> u32 {
        self.bounded(|parser| {
            let whole = context.whole != Whole::None && parser.whole_starts(0, context);
            let primary = if whole { parser.whole(context) } else { parser.primary(context) };
            if whole || primary == 0 || parser.limit_reached { primary } else { parser.suffixes(primary) }
        })
    }

    /// Parses an operand, its levels of nesting closed after it, or `too_deep` where they pass the bound.
    fn bounded(&mut self, parse: impl FnOnce(&mut Self) -> u32) -> u32 {
        let start = self.operand_start();
        let depth = self.depth;
        let node = parse(self);
        self.depth = depth;
        if self.limit_reached { self.too_deep(start) } else { node }
    }

    /// Whether a suffix touches the operand before it: `.`, `(`, `[`, or a postfix operator a `.` continues.
    fn suffix_starts(&self) -> bool {
        match self.peek() {
            TokenKind::Dot => self.adjacent(0) && !self.operator_at(0),
            TokenKind::ParenOpen | TokenKind::BracketOpen => self.adjacent(0),
            TokenKind::Symbol => self.postfix_at(0),
            _ => false,
        }
    }

    /// An operator a `.` touches, postfix after an operand whatever stands on its left, R-257.
    fn postfix_at(&self, offset: usize) -> bool {
        self.kind_at(offset + 1) == TokenKind::Dot && self.adjacent(offset + 1) && self.operator_at(offset)
    }

    /// The suffixes after `node`, each one level deeper, kept for `operand` to restore.
    fn suffixes(&mut self, mut node: u32) -> u32 {
        let first = self.first_token(node);
        loop {
            if !self.suffix_starts() || !self.nest() {
                return node;
            }
            match self.peek() {
                TokenKind::Dot => match self.kind_at(1) {
                    TokenKind::BraceOpen => {
                        self.advance();
                        let items = self.literal_items();
                        node = self.node(NodeKind::Literal, first, [node, items]);
                    }
                    TokenKind::ParenOpen if self.operator_name_at(1) => {
                        self.advance();
                        let name = self.operator_name();
                        node = self.node(NodeKind::MemberOperator, first, [node, name]);
                    }
                    TokenKind::ParenOpen => {
                        self.advance();
                        self.advance();
                        let value = self.chain(NORMAL);
                        if value == 0 {
                            self.expected("a value to convert");
                        }
                        self.close_expect(TokenKind::ParenClose, "`)`");
                        node = self.node(NodeKind::Convert, first, [node, value]);
                    }
                    kind if kind == TokenKind::Identifier || kind == TokenKind::Number || kind.is_keyword() => {
                        self.advance();
                        let name = self.advance();
                        if kind == TokenKind::Number {
                            self.number_check(name, NumberPlace::Member);
                        }
                        node = self.node(NodeKind::Member, first, [node, 0]);
                    }
                    _ => {
                        self.advance();
                        self.expected("a field name");
                        node = self.node(NodeKind::Member, first, [node, 0]);
                    }
                },
                TokenKind::ParenOpen => {
                    let items = self.tree.named_items.len();
                    let arguments = self.list(NodeKind::ArgumentList, TokenKind::ParenClose, Item::Argument).0;
                    if self.tree.kind(NodeIndex(node)) != NodeKind::EnumLiteral {
                        self.items_place(items, ItemPlace::Unresolved);
                    }
                    node = self.node(NodeKind::Call, first, [node, arguments]);
                }
                TokenKind::BracketOpen => {
                    let items = self.tree.named_items.len();
                    let arguments = self.list(NodeKind::ArgumentList, TokenKind::BracketClose, Item::Index).0;
                    self.items_place(items, ItemPlace::Unresolved);
                    node = self.node(NodeKind::Index, first, [node, arguments]);
                }
                _ => {
                    let operator = self.operator(Fixity::Postfix);
                    node = self.node(NodeKind::Postfix, first, [node, operator]);
                }
            }
        }
    }

    fn close_expect(&mut self, close: TokenKind, what: &str) {
        if !self.eat(close) {
            self.expected(what);
        }
    }

    /// An expression that stands whole, `whole_starts` having found one.
    fn whole(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        match self.peek() {
            TokenKind::BracketOpen => self.nested(|parser| {
                let captures = parser.list(NodeKind::CaptureList, TokenKind::BracketClose, Item::Capture).0;
                let block = parser.block_expect();
                parser.node(NodeKind::CaptureBlock, first, [captures, block])
            }),
            TokenKind::BraceOpen => self.nested(|parser| parser.block(Statements::Block)),
            TokenKind::At => self.nested(|parser| {
                let (annotations, marks_only) = parser.annotations();
                if !marks_only {
                    parser.expected("a block the marks alone stand before");
                }
                let block = parser.block_expect();
                parser.node(NodeKind::Annotated, first, [annotations, block])
            }),
            TokenKind::Fn => self.nested(|parser| parser.function(context.whole != Whole::FunctionType)),
            TokenKind::Switch => self.nested(Self::switch),
            TokenKind::Loop => self.nested(Self::loop_parse),
            TokenKind::Block => self.nested(|parser| {
                parser.advance();
                let label = parser.label();
                if label == 0 {
                    parser.expected("`:` and the block's label");
                }
                let block = parser.block_expect();
                parser.node(NodeKind::LabeledBlock, first, [label, block])
            }),
            TokenKind::Quote => self.nested(|parser| {
                parser.advance();
                let block = if parser.peek() == TokenKind::BraceOpen {
                    parser.block(Statements::Quote)
                } else {
                    parser.block_expect()
                };
                parser.node(NodeKind::Quote, first, [block, 0])
            }),
            TokenKind::Asm => self.nested(Self::asm),
            _ => self.nested(|parser| parser.form(context)),
        }
    }

    fn primary(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        match self.peek() {
            TokenKind::Identifier => self.leaf(NodeKind::Identifier),
            TokenKind::Number => self.number(),
            TokenKind::String | TokenKind::StringUnterminated => self.leaf(NodeKind::String),
            TokenKind::PrefixedString | TokenKind::PrefixedStringUnterminated => self.leaf(NodeKind::PrefixedString),
            TokenKind::Character | TokenKind::CharacterUnterminated => self.leaf(NodeKind::Character),
            TokenKind::True | TokenKind::False => self.leaf(NodeKind::Boolean),
            TokenKind::Invalid | TokenKind::InvalidUtf8 | TokenKind::TooLarge => self.leaf(NodeKind::Error),
            TokenKind::Dot if self.kind_at(1) == TokenKind::BraceOpen => self.nested(|parser| {
                parser.advance();
                let items = parser.literal_items();
                parser.node(NodeKind::Literal, first, [0, items])
            }),
            TokenKind::Dot if self.kind_at(1) == TokenKind::Number && self.adjacent(1) => self.number_beside_dot(),
            TokenKind::Dot => {
                self.advance();
                if self.peek() == TokenKind::Identifier || self.peek().is_keyword() {
                    self.advance();
                } else {
                    self.expected("a name or `{`");
                }
                self.node(NodeKind::EnumLiteral, first, [0, 0])
            }
            TokenKind::ParenOpen => self.nested(Self::paren),
            TokenKind::Dollar => {
                self.advance();
                let name = if self.peek() == TokenKind::Identifier && self.adjacent(0) {
                    self.leaf(NodeKind::Identifier)
                } else {
                    self.expected("a name touching the `$`");
                    0
                };
                self.node(NodeKind::CompileTime, first, [name, 0])
            }
            TokenKind::Struct | TokenKind::Union | TokenKind::Enum => self.nested(|parser| parser.aggregate(context)),
            _ if self.distinct_starts(0) => self.nested(|parser| parser.distinct(context)),
            TokenKind::Scope => self.nested(Self::scope_value),
            _ => {
                self.expected("an expression");
                0
            }
        }
    }

    /// `:name` touching a `loop`, `block` or form's word; a reserved word there is an error and passed over.
    fn label(&mut self) -> u32 {
        let touching = self.peek() == TokenKind::Colon && self.adjacent(0) && self.adjacent(1);
        if !touching || !(self.name_at(1) || self.kind_at(1).is_keyword()) {
            return 0;
        }
        self.advance();
        if self.name_at(0) {
            return self.leaf(NodeKind::Identifier);
        }
        self.expected("a label");
        self.advance();
        0
    }

    /// `(expression)`, a tuple, or an operator's name.
    fn paren(&mut self) -> u32 {
        if self.operator_name_at(0) {
            return self.operator_name();
        }
        if self.kind_at(1) == TokenKind::ParenClose {
            // `void`'s value is `.{}`, R-213: `()` is no value and no type.
            let first = self.advance();
            self.expected("an expression");
            self.advance();
            return self.node(NodeKind::Tuple, first, [0, 0]);
        }
        let (tuple, commas) = self.list(NodeKind::Tuple, TokenKind::ParenClose, Item::Element);
        let data = self.tree.data[tuple as usize];
        if commas == 0 && data[1] - data[0] == 1 {
            let inner = self.tree.extra[data[0] as usize];
            if inner != 0 && self.tree.kinds[inner as usize] != NodeKind::Error {
                self.tree.kinds[tuple as usize] = NodeKind::Paren;
                self.tree.data[tuple as usize] = [inner, 0];
                self.tree.extra.truncate(data[0] as usize);
            }
        }
        tuple
    }

    /// Whether the `(` at `offset` opens an operator's name: holes `_`, symbols, words and brackets, never a
    /// literal, a `,` or a `(`, with a hole beside something that is not a name, or one symbol alone, `(..)`.
    fn operator_name_at(&self, offset: usize) -> bool {
        let mut depth: u32 = 0;
        let mut hole = false;
        let mut other = false;
        let mut symbols: u32 = 0;
        let mut count: u32 = 0;
        let mut position = offset + 1;
        loop {
            let kind = self.kind_at(position);
            match kind {
                TokenKind::ParenClose if depth == 0 => break,
                TokenKind::Identifier if self.text_at(position) == b"_" => hole = true,
                TokenKind::Identifier => {}
                TokenKind::Symbol => {
                    symbols += 1;
                    other = true;
                }
                TokenKind::BraceOpen | TokenKind::BracketOpen => {
                    depth += 1;
                    other = true;
                }
                TokenKind::BraceClose | TokenKind::BracketClose => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                TokenKind::Dot => other = true,
                // The words of `std/core`'s operators and forms, R-122.
                TokenKind::If
                | TokenKind::Else
                | TokenKind::While
                | TokenKind::For
                | TokenKind::In
                | TokenKind::Unroll
                | TokenKind::And
                | TokenKind::Or
                | TokenKind::Not
                | TokenKind::Is
                | TokenKind::With
                | TokenKind::Tail
                | TokenKind::Limit => other = true,
                _ => return false,
            }
            count += 1;
            position += 1;
        }
        (hole && other) || (count == 1 && symbols == 1)
    }

    /// An operator's name, the expression or assignment its use would be with holes for operands, `(_[_] = _)`, R-192:
    /// read as one, so what no use could match is reported, and kept as one leaf.
    fn operator_name(&mut self) -> u32 {
        let first = self.advance();
        let start = self.operand_start();
        let outer = std::mem::replace(&mut self.in_operator_name, true);
        let mut pattern = self.chain(NORMAL);
        let assigns = pattern != 0 && self.tree.kind(NodeIndex(pattern)) != NodeKind::Form;
        if assigns && self.symbol_eat(b"=") {
            pattern = self.chain(NORMAL);
        }
        if pattern == 0 {
            self.expected("an operator's operand");
        } else if self.peek() != TokenKind::ParenClose {
            self.expected("`)`");
        }
        self.in_operator_name = outer;
        self.list_skip(TokenKind::ParenClose);
        self.eat(TokenKind::ParenClose);
        self.nodes_drop(start);
        self.node(NodeKind::OperatorName, first, [0, 0])
    }

    /// The items of a `.{ }`. A `..base` beside a named field is no item: a struct names its fields, R-118, and takes
    /// none from another value. A `..` alone is a pattern's rest, R-212.
    fn literal_items(&mut self) -> u32 {
        let list = self.list(NodeKind::ItemList, TokenKind::BraceClose, Item::Initializer).0;
        let spread = self.tree.children(NodeIndex(list)).map(|item| self.tree.byte_range(item)).find(|range| {
            let text = self.source.get(range.start as usize..range.end as usize).unwrap_or_default();
            text.starts_with(b"..") && text != b".."
        });
        if let Some(range) = spread
            && self.tree.children(NodeIndex(list)).any(|item| self.tree.is_assignment(item, self.source))
        {
            let message = "a struct literal takes no fields from another value";
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(Span::new(self.file, range.start, range.end), "no field of this literal")
                .with_help("copy the value into a `let mut` and assign the fields that differ");
            self.tree.diagnostics.push(diagnostic);
        }
        list
    }

    /// A bracketed list from its opener to `close`, items split by `,`, a trailing one allowed; returns the node and
    /// its comma count. A bad item is skipped to the next `,` or the closer as an `Error` node.
    fn list(&mut self, kind: NodeKind, close: TokenKind, item: Item) -> (u32, u32) {
        let first = self.advance();
        let mark = self.stack.len();
        let mut commas: u32 = 0;
        let closer = match close {
            TokenKind::ParenClose => "`)`",
            TokenKind::BracketClose => "`]`",
            _ => "`}`",
        };
        loop {
            if self.eat(close) {
                break;
            }
            let start = self.position;
            let node = match item {
                Item::Argument | Item::Index => self.chain(NORMAL),
                Item::Element => self.element(commas),
                Item::Initializer => self.initializer(),
                Item::Parameter => self.parameter(),
                Item::Capture => self.capture(),
                Item::AsmOperand => self.asm_operand(),
            };
            if node != 0 {
                self.stack.push(node);
            } else if self.peek() == TokenKind::Comma {
                self.expected(match item {
                    Item::Argument | Item::Index | Item::Element | Item::Initializer => "an expression",
                    Item::Parameter => "a parameter",
                    Item::Capture => "a capture",
                    Item::AsmOperand => "an operand",
                });
            }
            if item == Item::Index && self.peek() == TokenKind::Comma {
                // One index: a composite is `cube[i][j]`, R-270.
                self.expected("`]`");
            }
            if self.eat(TokenKind::Comma) {
                commas += 1;
                continue;
            }
            if self.eat(close) {
                break;
            }
            self.expected(&if item == Item::Index { closer.to_owned() } else { format!("`,` or {closer}") });
            let skipped = self.list_skip(close);
            if skipped != 0 {
                self.stack.push(skipped);
            }
            if self.eat(TokenKind::Comma) {
                commas += 1;
                continue;
            }
            if self.eat(close) || self.position == start {
                break;
            }
            if matches!(self.peek(), TokenKind::Semicolon | TokenKind::BraceClose | TokenKind::Eof) {
                break;
            }
        }
        (self.list_node(kind, first, mark), commas)
    }

    /// Skips a bad list item, balanced, to the next `,`, the closer, or a `;` or `}` the list does not hold.
    fn list_skip(&mut self, close: TokenKind) -> u32 {
        let first = self.token(0);
        let start = self.position;
        let mut depth: u32 = 0;
        loop {
            let kind = self.peek();
            if depth == 0 && (kind == close || kind == TokenKind::Comma) {
                break;
            }
            match kind {
                TokenKind::Eof => break,
                TokenKind::Semicolon if depth == 0 => break,
                TokenKind::BraceClose if depth == 0 => break,
                TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => depth += 1,
                TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => {
                    if depth == 0 {
                        break;
                    }
                    depth -= 1;
                }
                _ => {}
            }
            self.advance();
        }
        if self.position == start { 0 } else { self.node(NodeKind::Error, first, [0, 0]) }
    }

    /// An element of a tuple, `name: T` naming it; one alone is a tuple only with its `,`.
    fn element(&mut self, commas: u32) -> u32 {
        let value = self.chain(NORMAL);
        if value == 0 {
            self.expected("an expression");
            return 0;
        }
        if self.tree.kind(NodeIndex(value)) != NodeKind::Identifier || !self.eat(TokenKind::Colon) {
            return value;
        }
        let element_type = self.type_expect();
        if commas == 0 && self.peek() == TokenKind::ParenClose {
            self.expected("`,`");
        }
        let first = self.first_token(value);
        self.node(NodeKind::Named, first, [value, element_type])
    }

    /// `name` or `mut name`, 0 for anything else.
    fn capture(&mut self) -> u32 {
        let first = self.token(0);
        let mutable = self.peek() == TokenKind::Mut;
        if self.kind_at(usize::from(mutable)) != TokenKind::Identifier {
            return 0;
        }
        self.eat(TokenKind::Mut);
        let name = self.leaf(NodeKind::Identifier);
        if mutable { self.node(NodeKind::Mut, first, [name, 0]) } else { name }
    }

    /// `@mark $name: T = default`, or a function type's bare `*mut T`, R-050.
    fn parameter(&mut self) -> u32 {
        let first = self.token(0);
        if matches!(self.peek(), TokenKind::At | TokenKind::Hash) {
            let annotations = self.annotations().0;
            let item = self.parameter();
            return self.node(NodeKind::Annotated, first, [annotations, item]);
        }
        let mark = self.stack.len();
        let items = self.tree.named_items.len();
        let name = match self.reserved_name("a parameter") {
            0 => self.chain(OPERAND),
            word => word,
        };
        self.items_place(items, ItemPlace::Pattern);
        if name == 0 {
            self.expected("a parameter");
            return 0;
        }
        self.stack.push(name);
        let parameter_type = if self.eat(TokenKind::Colon) { self.type_expect() } else { 0 };
        self.stack.push(parameter_type);
        let default = if self.symbol_eat(b"=") { self.value_expect() } else { 0 };
        self.stack.push(default);
        self.list_node(NodeKind::Parameter, first, mark)
    }

    /// `out name: T = register` of an `asm` operand list, R-241.
    fn asm_operand(&mut self) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        let directed =
            matches!(self.peek(), TokenKind::Identifier | TokenKind::In) && self.kind_at(1) == TokenKind::Identifier;
        let binds = directed && matches!(self.text_at(0), b"in" | b"out" | b"inout");
        if directed {
            if !binds && self.text_at(0) != b"clobber" {
                self.expected("`in`, `out`, `inout` or `clobber`");
            }
            self.advance();
        }
        let name = if self.peek() == TokenKind::Identifier { self.leaf(NodeKind::Identifier) } else { 0 };
        if name == 0 {
            self.expected("an operand");
            return 0;
        }
        self.stack.push(name);
        let operand_type = if binds && self.eat(TokenKind::Colon) { self.type_expect() } else { 0 };
        self.stack.push(operand_type);
        let value = if binds && self.symbol_eat(b"=") { self.value_expect() } else { 0 };
        self.stack.push(value);
        self.list_node(NodeKind::AsmOperand, first, mark)
    }

    /// `{ statements }`.
    fn block(&mut self, mode: Statements) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        let items = self.tree.named_items.len();
        self.statements(mode);
        self.items_settle(items);
        self.close_expect(TokenKind::BraceClose, "`}`");
        self.list_node(NodeKind::Block, first, mark)
    }

    /// `fn[captures](parameters) -> result requires ... limit ... body`, R-050; a body without braces is an
    /// expression, and only a function with no result or clause takes one. A function type that is another's result is
    /// no `literal`: the clauses and the body after it are the outer function's.
    fn function(&mut self, literal: bool) -> u32 {
        let first = self.advance();
        let items = self.tree.named_items.len();
        let mark = self.stack.len();
        let captures = if self.peek() == TokenKind::BracketOpen && self.adjacent(0) {
            self.list(NodeKind::CaptureList, TokenKind::BracketClose, Item::Capture).0
        } else {
            0
        };
        self.stack.push(captures);
        let parameters = if self.peek() == TokenKind::ParenOpen {
            self.list(NodeKind::ParameterList, TokenKind::ParenClose, Item::Parameter).0
        } else {
            self.expected("`(`");
            0
        };
        self.stack.push(parameters);
        let result = if self.symbol_eat(b"->") { self.function_result() } else { 0 };
        self.stack.push(result);
        let (requires, limit) = if literal { self.clauses() } else { (0, 0) };
        self.stack.push(requires);
        self.stack.push(limit);
        let bare = literal && result == 0 && requires == 0 && limit == 0;
        let body = if literal && self.peek() == TokenKind::BraceOpen {
            self.block(Statements::Block)
        } else if bare && (self.operand_starts(0, NORMAL) || self.whole_starts(0, NORMAL) || self.operator_at(0)) {
            self.chain(NORMAL)
        } else {
            0
        };
        self.stack.push(body);
        self.items_settle(items);
        self.list_node(NodeKind::Function, first, mark)
    }

    /// A result type with the name a clause reads it by, R-319, and its marks and tags, R-073.
    fn function_result(&mut self) -> u32 {
        let first = self.token(0);
        if self.peek() == TokenKind::Identifier && self.kind_at(1) == TokenKind::Colon {
            let name = self.leaf(NodeKind::Identifier);
            self.advance();
            let result = self.result_type();
            return self.node(NodeKind::Named, first, [name, result]);
        }
        self.result_type()
    }

    fn result_type(&mut self) -> u32 {
        let first = self.token(0);
        let annotated = matches!(self.peek(), TokenKind::At | TokenKind::Hash);
        let annotations = if annotated { self.annotations().0 } else { 0 };
        let result = self.chain(RESULT);
        if result == 0 {
            self.expected("a result type");
        }
        if annotations == 0 { result } else { self.node(NodeKind::Annotated, first, [annotations, result]) }
    }

    /// `struct(parameters) { members } requires ...`, and `union` and `enum` with a head type, `enum u8 { ... }` or
    /// `enum open u8 { ... }`, R-037.
    fn aggregate(&mut self, context: Context) -> u32 {
        let kind = match self.peek() {
            TokenKind::Struct => NodeKind::Struct,
            TokenKind::Union => NodeKind::Union,
            _ => NodeKind::Enum,
        };
        let first = self.advance();
        let items = self.tree.named_items.len();
        let mark = self.stack.len();
        // An enum takes no parameters, so a `(` there is no `{`.
        let parameters = if kind != NodeKind::Enum && self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            self.list(NodeKind::ParameterList, TokenKind::ParenClose, Item::Parameter).0
        } else {
            0
        };
        self.stack.push(parameters);
        let open = kind == NodeKind::Enum
            && self.text_at(0) == b"open"
            && matches!(self.kind_at(1), TokenKind::Identifier | TokenKind::BraceOpen);
        if open {
            self.advance();
            if self.peek() == TokenKind::BraceOpen {
                self.expected("the open enum's backing type");
            }
        }
        let head = if kind != NodeKind::Struct && self.peek() == TokenKind::Identifier {
            self.leaf(NodeKind::Identifier)
        } else {
            0
        };
        self.stack.push(head);
        let members = if self.peek() == TokenKind::BraceOpen {
            let members_first = self.advance();
            let members_mark = self.stack.len();
            self.statements(Statements::Members(kind));
            self.close_expect(TokenKind::BraceClose, "`}`");
            self.list_node(NodeKind::Members, members_first, members_mark)
        } else {
            self.expected("`{`");
            0
        };
        self.stack.push(members);
        let (requires, limit) = if context.clauses { self.clauses() } else { (0, 0) };
        self.stack.push(requires);
        self.stack.push(limit);
        self.items_settle(items);
        self.list_node(kind, first, mark)
    }

    /// Whether a distinct type starts at `offset`, `distinct u32` or `pub distinct u32`, R-044.
    fn distinct_starts(&self, offset: usize) -> bool {
        let public = usize::from(self.kind_at(offset) == TokenKind::Pub);
        self.kind_at(offset + public) == TokenKind::Distinct
    }

    /// `pub distinct(parameters) T requires ...`, the `pub` making its conversions public, R-044; it is the node's first
    /// token.
    fn distinct(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        self.eat(TokenKind::Pub);
        self.advance();
        let mark = self.stack.len();
        let parameters = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            self.list(NodeKind::ParameterList, TokenKind::ParenClose, Item::Parameter).0
        } else {
            0
        };
        self.stack.push(parameters);
        let base = self.prefixed("a type", context);
        if self.operator_at(0) {
            self.expected("no operator after a distinct type");
        }
        self.stack.push(base);
        let (requires, limit) = if context.clauses { self.clauses() } else { (0, 0) };
        self.stack.push(requires);
        self.stack.push(limit);
        self.list_node(NodeKind::Distinct, first, mark)
    }

    /// `scope { ... }`, `scope "path"(arguments)` or the type `scope` itself, R-238.
    fn scope_value(&mut self) -> u32 {
        let first = self.advance();
        match self.peek() {
            TokenKind::BraceOpen => {
                let block = self.block(Statements::Scope);
                self.node(NodeKind::ScopeBlock, first, [block, 0])
            }
            TokenKind::String | TokenKind::StringUnterminated => {
                let path = self.leaf(NodeKind::String);
                let arguments = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
                    self.list(NodeKind::ArgumentList, TokenKind::ParenClose, Item::Argument).0
                } else {
                    0
                };
                self.node(NodeKind::ScopeImport, first, [path, arguments])
            }
            _ => self.node(NodeKind::ScopeImport, first, [0, 0]),
        }
    }

    /// `switch scrutinee { case ... }`, R-210.
    fn switch(&mut self) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        let scrutinee = self.chain(RESTRICTED);
        if scrutinee == 0 {
            self.expected("a value to switch on");
        }
        self.stack.push(scrutinee);
        if self.eat(TokenKind::BraceOpen) {
            loop {
                match self.peek() {
                    TokenKind::Eof => break,
                    TokenKind::BraceClose => break,
                    TokenKind::Case => {
                        let case = self.case();
                        self.stack.push(case);
                    }
                    _ => {
                        self.expected("`case`");
                        let skipped = self.case_skip();
                        if skipped == 0 {
                            break;
                        }
                        self.stack.push(skipped);
                    }
                }
            }
            self.close_expect(TokenKind::BraceClose, "`}`");
        } else {
            self.expected("`{`");
        }
        self.list_node(NodeKind::Switch, first, mark)
    }

    /// Skips, balanced, to the next `case` or the switch's `}`.
    fn case_skip(&mut self) -> u32 {
        let first = self.token(0);
        let start = self.position;
        while !matches!(self.peek(), TokenKind::Case | TokenKind::BraceClose | TokenKind::Eof) && self.group_pass() {}
        if self.position == start { 0 } else { self.node(NodeKind::Error, first, [0, 0]) }
    }

    /// `case pattern, pattern if guard { ... }`.
    fn case(&mut self) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        loop {
            let items = self.tree.named_items.len();
            let pattern = self.chain(RESTRICTED);
            self.items_place(items, ItemPlace::Pattern);
            if pattern == 0 {
                self.expected("a pattern");
                break;
            }
            self.stack.push(pattern);
            if !self.eat(TokenKind::Comma) {
                break;
            }
        }
        if self.peek() == TokenKind::If {
            let guard_first = self.advance();
            let guard_mark = self.stack.len();
            loop {
                let condition = if self.peek() == TokenKind::Let { self.binding() } else { self.chain(GUARD) };
                if condition == 0 {
                    self.expected("a condition");
                    break;
                }
                self.stack.push(condition);
                if !self.eat(TokenKind::And) {
                    break;
                }
            }
            let guard = self.list_node(NodeKind::Guard, guard_first, guard_mark);
            self.stack.push(guard);
        }
        let block = self.block_expect();
        if block != 0 {
            self.stack.push(block);
        }
        self.list_node(NodeKind::Case, first, mark)
    }

    /// `let pattern := value`, an entry of a form or a guard, R-276, its value ending at the `and` that joins the next.
    fn binding(&mut self) -> u32 {
        let first = self.advance();
        let pattern = self.pattern("a pattern", true, Self::operand_chain);
        if !self.eat(TokenKind::ColonEqual) {
            self.expected("`:=`");
        }
        let value = self.chain(BINDING);
        if value == 0 {
            self.operand_expected("a value");
        }
        self.node(NodeKind::LetOperand, first, [pattern, value])
    }

    /// `loop:name limit ... { ... }`, R-067.
    fn loop_parse(&mut self) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        let label = self.label();
        self.stack.push(label);
        let limit = if self.peek() == TokenKind::Limit { self.limit() } else { 0 };
        self.stack.push(limit);
        let block = self.block_expect();
        self.stack.push(block);
        self.list_node(NodeKind::Loop, first, mark)
    }

    /// `asm(arguments)[operands] { ... }`, R-241.
    fn asm(&mut self) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        let arguments = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            self.list(NodeKind::ArgumentList, TokenKind::ParenClose, Item::Argument).0
        } else {
            self.expected("`(` and the architecture");
            0
        };
        self.stack.push(arguments);
        let operands = if self.peek() == TokenKind::BracketOpen && self.adjacent(0) {
            self.list(NodeKind::ArgumentList, TokenKind::BracketClose, Item::AsmOperand).0
        } else {
            0
        };
        self.stack.push(operands);
        let block = self.block_expect();
        self.stack.push(block);
        self.list_node(NodeKind::Asm, first, mark)
    }

    /// A form from its leading word, R-270: words, operands, `limit` clauses and blocks, `unroll for` one skeleton. An
    /// operand ends at a `{`, at `in`, at `with` and at a name, which is then a word, and two never stand side by side; after a
    /// block only a word on the `}`'s line goes on; and only a reserved word after a word opens a nested form, which
    /// takes the rest of this one, so `else if` nests.
    fn form(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        let unrolls = self.peek() == TokenKind::Unroll;
        let walks = unrolls || self.peek() == TokenKind::For;
        let user_word = self.peek() == TokenKind::Identifier;
        let word = self.word(true);
        self.stack.push(word);
        if unrolls && self.peek() == TokenKind::For {
            let word = self.word(false);
            self.stack.push(word);
        }
        let opening = self.stack.len();
        let mut previous = Element::Word;
        let mut assigns = false;
        // The named items before the last operand.
        let mut items = self.tree.named_items.len();
        loop {
            let after_word = previous == Element::Word;
            let (element, next) = match self.peek() {
                // `if a { }; else { }`: the form goes on once the `;` is gone, so its word is no second error, R-142.
                TokenKind::Semicolon if context.statement && previous == Element::Block && self.form_resumes() => {
                    while self.peek() == TokenKind::Semicolon {
                        self.semicolon_reject("");
                    }
                    continue;
                }
                _ if previous == Element::Block && self.newline_before(0) => break,
                TokenKind::In | TokenKind::Else | TokenKind::With => {
                    if walks && self.peek() == TokenKind::In {
                        self.items_place(items, ItemPlace::Pattern);
                    }
                    (self.word(false), Element::Word)
                }
                // `if a { } c = 1;`: a form that assigns itself, `with x = 1 { }`, may have meant another assignment.
                TokenKind::Identifier if previous == Element::Block && !assigns && self.assignment_follows() => {
                    if context.statement {
                        self.statement_joined();
                    }
                    break;
                }
                TokenKind::Identifier if !self.hole_at(0) && self.word_at(previous) => {
                    (self.word(false), Element::Word)
                }
                // The name after a block goes on with the form, R-270, and `f"x"` is that name touching a string.
                TokenKind::PrefixedString if previous == Element::Block => {
                    self.expected("a space between the form's word and its operand");
                    break;
                }
                _ if previous == Element::Block => break,
                TokenKind::BraceOpen => (self.block(Statements::Block), Element::Block),
                // `if ready [total] { }`: a `[` after a space opens the block's captures, R-066, never an index.
                TokenKind::BracketOpen => {
                    if self.adjacent(0) && self.tree.tokens.kind(TokenIndex(self.previous())) == TokenKind::Identifier {
                        self.expected("a space between the form's word and its block");
                    }
                    (self.whole(NORMAL), Element::Block)
                }
                // `for x in limit { }`: a clause bounds what stands before it, and `in` and `else` still lack that.
                TokenKind::Limit if after_word && self.tree.tokens.kind(TokenIndex(self.previous())).is_keyword() => {
                    self.expected("an operand");
                    (self.limit(), Element::Operand)
                }
                TokenKind::Limit => (self.limit(), Element::Operand),
                TokenKind::If | TokenKind::For | TokenKind::While | TokenKind::Unroll | TokenKind::Tail
                    if after_word =>
                {
                    let nested = self.operand(Context { statement: context.statement, ..FORM });
                    self.stack.push(nested);
                    break;
                }
                TokenKind::Switch | TokenKind::Loop if after_word => (self.operand(FORM), Element::Block),
                _ if after_word && self.operand_starts(0, FORM) => {
                    // A name is a word only before a spaced operand, R-270.
                    let word_is_name = self.tree.tokens.kind(TokenIndex(self.previous())) == TokenKind::Identifier;
                    if word_is_name && self.adjacent(0) {
                        self.expected("a space between the form's word and its operand");
                    }
                    items = self.tree.named_items.len();
                    let operand = self.chain(FORM);
                    if user_word {
                        self.items_place(items, ItemPlace::Unresolved);
                    }
                    (operand, Element::Operand)
                }
                _ => break,
            };
            if element == 0 {
                break;
            }
            self.stack.push(element);
            assigns |= next == Element::Operand && self.tree.is_assignment(NodeIndex(element), self.source);
            if next == Element::Block && previous == Element::OperandFailed {
                self.guessed_end = self.position;
            }
            let last = self.tree.tokens.kind(TokenIndex(self.previous()));
            let failed = next == Element::Operand && (self.operand_missing_at == self.position || last.is_error());
            previous = if failed { Element::OperandFailed } else { next };
        }
        if self.stack.len() == opening {
            self.expected("an operand or a block of the form");
        }
        self.list_node(NodeKind::Form, first, mark)
    }

    /// Whether the name here is a word of the form: any after an operand; after another word one that cannot be an
    /// operand, since what follows it is an operand and no word; and any on the closing `}`'s line, R-270.
    fn word_at(&self, previous: Element) -> bool {
        match previous {
            Element::Operand | Element::OperandFailed | Element::Block => true,
            Element::Word => {
                let suffixed = self.postfix_at(2)
                    || matches!(self.kind_at(2), TokenKind::Dot | TokenKind::ParenOpen | TokenKind::BracketOpen)
                        && self.adjacent(2);
                let next = self.kind_at(1);
                let next_is_word = next == TokenKind::Limit || (next == TokenKind::Identifier && !suffixed);
                !next_is_word && self.form_goes_on(1, FORM)
            }
        }
    }

    fn assignment_follows(&self) -> bool {
        self.kind_at(1) == TokenKind::Symbol && is_assignment(self.text_at(1))
    }

    /// Reports the name an assignment follows for standing on the line of the closing `}` before it, where it goes on
    /// with the form, R-270; it starts the statement that a line break before it makes it.
    fn statement_joined(&mut self) {
        if self.report_begins() {
            let range = self.tree.tokens.range(TokenIndex(self.token(0)));
            let found = self.found_describe();
            let message = format!("{found} goes on with the form before it, being on the line of its `}}`");
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(Span::new(self.file, range.start, range.end), "a word of the form, not a new statement")
                .with_help("start the statement on a line of its own")
                .with_edit(Applicability::Certain, Span::new(self.file, range.start, range.start), "\n");
            self.tree.diagnostics.push(diagnostic);
        }
    }

    /// A form's word, the leading one with its label, `for:outer`.
    fn word(&mut self, leads: bool) -> u32 {
        let first = self.advance();
        let label = if leads { self.label() } else { 0 };
        self.node(NodeKind::Word, first, [label, 0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic::{Applicability, Edit};

    fn kinds(source: &str) -> Vec<TokenKind> {
        tokens_scan(source.as_bytes()).kinds.into_iter().filter(|kind| !kind.is_trivia()).collect()
    }

    fn texts(source: &str) -> Vec<String> {
        let tokens = tokens_scan(source.as_bytes());
        tokens
            .items(source.as_bytes())
            .filter(|item| !item.kind.is_trivia() && item.kind != TokenKind::Eof)
            .map(|item| String::from_utf8_lossy(item.text).into_owned())
            .collect()
    }

    fn concatenated(source: &[u8]) -> Vec<u8> {
        let tokens = tokens_scan(source);
        tokens.items(source).flat_map(|item| item.text.to_vec()).collect()
    }

    #[test]
    fn scan_ends_with_eof_at_length() {
        let tokens = tokens_scan(b"");
        assert_eq!((tokens.kinds, tokens.starts), (vec![TokenKind::Eof], vec![0]));
        let tokens = tokens_scan(b"scope main;");
        assert_eq!(tokens.kinds.last(), Some(&TokenKind::Eof));
        assert_eq!(tokens.starts.last(), Some(&11));
    }

    #[test]
    fn scan_keeps_trivia_and_comment_kinds() {
        let source = "//! file\n/// item\n// plain\nscope main;";
        let tokens = tokens_scan(source.as_bytes());
        let expected = [
            TokenKind::FileComment,
            TokenKind::Whitespace,
            TokenKind::DocComment,
            TokenKind::Whitespace,
            TokenKind::Comment,
            TokenKind::Whitespace,
            TokenKind::Scope,
            TokenKind::Whitespace,
            TokenKind::Identifier,
            TokenKind::Semicolon,
            TokenKind::Eof,
        ];
        assert_eq!(tokens.kinds, expected);
        assert_eq!(concatenated(source.as_bytes()), source.as_bytes());
    }

    #[test]
    fn scan_reserves_every_word_of_r122() {
        let words = "scope const let mut pub fn struct union distinct switch case loop limit break continue \
                     return defer asm quote requires block enum as if else while for in unroll and or not is \
                     with tail true false";
        let scanned = kinds(words);
        assert_eq!(scanned.len(), 38);
        assert!(scanned[..37].iter().all(|kind| kind.is_keyword()), "{scanned:?}");
        assert_eq!(
            kinds("iterations calls _x x1"),
            vec![TokenKind::Identifier; 4].into_iter().chain([TokenKind::Eof]).collect::<Vec<_>>()
        );
    }

    #[test]
    fn scan_lexes_number_as_one_wide_token() {
        let cases = [
            "0",
            "1_000_000",
            "0xFF_FF",
            "0o755",
            "0b1010",
            "1.5",
            "1e9",
            "2.5e-3",
            "0x1.8p3",
            "0x1p-126",
            "0x1.FFFFFEp127",
            "12km",
            "1.5f32",
            "0755",
            "1E+5",
        ];
        for case in cases {
            assert_eq!(texts(case), vec![case], "{case}");
        }
        assert_eq!(texts("0..5"), vec!["0", "..", "5"]);
        assert_eq!(texts("5."), vec!["5", "."]);
        assert_eq!(texts(".5"), vec![".", "5"]);
        assert_eq!(texts("1.5.3"), vec!["1.5", ".", "3"]);
        assert_eq!(texts("0x1e+5"), vec!["0x1e", "+", "5"]);
        assert_eq!(texts("0x1.5"), vec!["0x1.5"]);
    }

    #[test]
    fn scan_joins_hexadecimal_dot_only_before_float_fraction() {
        assert_eq!(texts("0x1.FFFFFEp127"), vec!["0x1.FFFFFEp127"]);
        assert_eq!(texts("0x1.8P-3"), vec!["0x1.8P-3"]);
        assert_eq!(texts("0xFF.abs()"), vec!["0xFF", ".", "abs", "(", ")"]);
        assert_eq!(texts("0x10.bytes()"), vec!["0x10", ".", "bytes", "(", ")"]);
        assert_eq!(texts("0x1F.count()"), vec!["0x1F", ".", "count", "(", ")"]);
        assert_eq!(texts("0xA.p"), vec!["0xA", ".", "p"]);
    }

    #[test]
    fn scan_lexes_decimal_digits_only_after_member_dot() {
        assert_eq!(texts("pair.1.2"), vec!["pair", ".", "1", ".", "2"]);
        assert_eq!(texts("x.0"), vec!["x", ".", "0"]);
        assert_eq!(texts("x.1e3"), vec!["x", ".", "1", "e3"]);
        assert_eq!(texts("case .5"), vec!["case", ".", "5"]);
    }

    #[test]
    fn scan_lexes_string_with_escapes_as_one_token() {
        let source = r#""\n\t\0\\\"\'\u{1F600}" "a\q""#;
        assert_eq!(texts(source), vec![r#""\n\t\0\\\"\'\u{1F600}""#, r#""a\q""#]);
        assert_eq!(kinds("\"abc"), vec![TokenKind::StringUnterminated, TokenKind::Eof]);
        let invalid = b"\"\xff\"";
        assert_eq!(tokens_scan(invalid).kinds, vec![TokenKind::String, TokenKind::Eof]);
    }

    #[test]
    fn scan_lexes_prefixed_literal_raw() {
        assert_eq!(texts(r#"re"\d+\"x" f"{a}""#), vec![r#"re"\d+\"x""#, r#"f"{a}""#]);
        assert_eq!(kinds(r#"re"a""#), vec![TokenKind::PrefixedString, TokenKind::Eof]);
        assert_eq!(kinds(r#"scope"std/io""#), vec![TokenKind::Scope, TokenKind::String, TokenKind::Eof]);
    }

    #[test]
    fn scan_lexes_character_literals() {
        assert_eq!(texts(r"'a' '\'' '\u{1F600}' 'ab'"), vec!["'a'", r"'\''", r"'\u{1F600}'", "'ab'"]);
        assert_eq!(kinds("'a\nb"), vec![TokenKind::CharacterUnterminated, TokenKind::Identifier, TokenKind::Eof]);
    }

    #[test]
    fn scan_lexes_symbol_runs_by_r257() {
        assert_eq!(texts("x=-1"), vec!["x", "=-", "1"]);
        assert_eq!(texts("x := y: T"), vec!["x", ":=", "y", ":", "T"]);
        assert_eq!(texts("a :> b"), vec!["a", ":>", "b"]);
        assert_eq!(texts("[..] [1..=3] a...b"), vec!["[", "..", "]", "[", "1", "..=", "3", "]", "a", "...", "b"]);
        assert_eq!(texts("x!.bytes()"), vec!["x", "!", ".", "bytes", "(", ")"]);
        assert_eq!(texts("a+// note"), vec!["a", "+"]);
        assert_eq!(texts("-> |> @lang #test $T"), vec!["->", "|>", "@", "lang", "#", "test", "$", "T"]);
    }

    #[test]
    fn scan_turns_unknown_and_invalid_bytes_into_error_tokens() {
        assert_eq!(kinds("`\\"), vec![TokenKind::Invalid, TokenKind::Invalid, TokenKind::Eof]);
        assert_eq!(kinds("é"), vec![TokenKind::Invalid, TokenKind::Eof]);
        let invalid = [0xFF, 0xC3, b'a', 0xE2, 0x82];
        let expected = [
            TokenKind::InvalidUtf8,
            TokenKind::InvalidUtf8,
            TokenKind::Identifier,
            TokenKind::InvalidUtf8,
            TokenKind::InvalidUtf8,
            TokenKind::Eof,
        ];
        assert_eq!(tokens_scan(&invalid).kinds, expected);
        assert_eq!(concatenated(&invalid), invalid);
    }

    #[test]
    fn scan_is_lossless_over_every_byte_pair() {
        for first in 0..=255u8 {
            for second in [0u8, b'.', b'/', b'"', b'\'', b'\\', b'e', b'1', b'+', b'\n', 0x80, 0xBF, 0xC3, 0xFF] {
                let source = [first, second, first];
                let tokens = tokens_scan(&source);
                assert_eq!(concatenated(&source), source);
                assert!(tokens.starts.windows(2).all(|pair| pair[0] <= pair[1]));
            }
        }
    }

    #[test]
    fn scan_presizes_arrays_from_byte_count() {
        let source = vec![b'a'; 1000];
        let tokens = tokens_scan(&source);
        assert!(tokens.kinds.capacity() >= 400 && tokens.starts.capacity() >= 400);
    }

    #[test]
    fn significant_skips_trivia_and_stops_at_eof() {
        let tokens = tokens_scan(b"// a\n  x");
        assert_eq!(tokens.kind(tokens.significant(TokenIndex(0))), TokenKind::Identifier);
        let tokens = tokens_scan(b"// a\n");
        assert_eq!(tokens.kind(tokens.significant(TokenIndex(0))), TokenKind::Eof);
        assert_eq!(tokens.kind(tokens.significant(TokenIndex(99))), TokenKind::Eof);
    }

    #[test]
    fn items_dump_one_line_per_token() {
        let tokens = tokens_scan(b"x\n");
        let lines: Vec<String> = tokens.items(b"x\n").map(|item| item.line()).collect();
        assert_eq!(lines, vec!["0 identifier 0..1 \"x\"", "1 whitespace 1..2 \"\\n\"", "2 eof 2..2 \"\""]);
        let fields = tokens.items(b"x\n").next().map(|item| item.fields());
        assert_eq!(fields.and_then(|fields| fields.get("kind").cloned()), Some("identifier".into()));
    }

    fn missing(source: &str, stem: &str) -> Option<Diagnostic> {
        scope_line_missing(&tokens_scan(source.as_bytes()), source.as_bytes(), FileId(0), stem)
    }

    #[test]
    fn scope_line_present_reports_nothing() {
        assert!(missing("scope main;\n", "main").is_none());
        assert!(missing("//! the file\n// note\n\nscope main;\nconst x := 1;\n", "main").is_none());
        assert!(missing("scope job(workers_max: u64 = 8) requires workers_max > 0;\n", "job").is_none());
        assert!(missing("scope job\nrequires true;\n", "job").is_none());
    }

    #[test]
    fn scope_line_missing_inserts_scope_stem_before_first_token() {
        let diagnostic = missing("//! doc\nconst x := 1;\n", "main");
        let diagnostic = diagnostic.as_ref();
        assert_eq!(diagnostic.map(|diagnostic| diagnostic.code), Some(Code::MissingScopeLine));
        let edit = diagnostic.and_then(|diagnostic| diagnostic.edits.first());
        assert_eq!(edit.map(|edit| (edit.span.start, edit.span.end)), Some((8, 8)));
        assert_eq!(edit.map(|edit| edit.text.as_str()), Some("scope main;\n\n"));
        assert_eq!(edit.map(|edit| edit.applicability), Some(Applicability::Certain));
        let primary = diagnostic.and_then(|diagnostic| diagnostic.labels.first());
        assert_eq!(primary.map(|label| (label.span.start, label.span.end, label.primary)), Some((8, 13, true)));
    }

    #[test]
    fn scope_line_missing_in_empty_file_inserts_at_end() {
        let edit = missing("// only", "main").and_then(|diagnostic| diagnostic.edits.into_iter().next());
        assert_eq!(edit.map(|edit| (edit.span.start, edit.text)), Some((7, "\nscope main;\n".to_owned())));
        let edit = missing("", "main").and_then(|diagnostic| diagnostic.edits.into_iter().next());
        assert_eq!(edit.map(|edit| (edit.span.start, edit.text)), Some((0, "scope main;\n".to_owned())));
    }

    #[test]
    fn scope_line_without_semicolon_gets_one() {
        let edit =
            missing("scope main\nconst x := 1;", "main").and_then(|diagnostic| diagnostic.edits.into_iter().next());
        assert_eq!(edit.map(|edit| (edit.span.start, edit.span.end, edit.text)), Some((10, 10, ";".to_owned())));
    }

    #[test]
    fn scope_line_missing_for_marks_values_and_bad_stems() {
        assert!(missing("@single\nscope main;", "main").is_some());
        assert!(missing("scope \"std/io\";", "main").is_some());
        let edit = missing("const x := 1;", "my-file").and_then(|diagnostic| diagnostic.edits.into_iter().next());
        assert_eq!(edit.map(|edit| edit.applicability), Some(Applicability::Suggested));
    }

    /// The tree under `node` as nested kinds, a leaf with its text, an operator as its fixity and symbol.
    fn sexp(tree: &SyntaxTree, source: &[u8], node: NodeIndex) -> String {
        let kind = tree.kind(node);
        let text = String::from_utf8_lossy(tree.tokens.text(tree.main_token(node), source)).into_owned();
        match kind {
            NodeKind::Operator => format!("{}:{text}", Fixity::from_word(tree.data(node)[0]).name()),
            NodeKind::Word if tree.children(node).next().is_none() => format!("word:{text}"),
            _ if kind.shape() == Shape::Leaf => format!("{}:{text}", kind.name()),
            _ => {
                let children: Vec<String> = tree.children(node).map(|child| sexp(tree, source, child)).collect();
                if children.is_empty() {
                    format!("({})", kind.name())
                } else {
                    format!("({} {})", kind.name(), children.join(" "))
                }
            }
        }
    }

    /// `body` as a function's, whose block holds any statement, R-210.
    fn body_source(body: &str) -> String {
        format!("scope main;\nconst body := fn() {{\n{body}\n}};\n")
    }

    /// The statements of a function's `body`, each as `sexp`, and the diagnostics' codes.
    fn statements(body: &str) -> (Vec<String>, Vec<Code>) {
        let source = body_source(body);
        let tree = parse(source.as_bytes(), FileId(0), "main");
        // The function is the declaration's last child, its block the function's.
        let last = |node| tree.children(node).last().expect("the declaration holds a function, it a block");
        let declaration = tree.children(SyntaxTree::ROOT).nth(1).expect("a declaration follows the scope line");
        let block = last(last(declaration));
        let statements = tree.children(block).map(|node| sexp(&tree, source.as_bytes(), node));
        (statements.collect(), tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect())
    }

    /// The one statement of `body`, which parses without a diagnostic.
    fn statement(body: &str) -> String {
        let (statements, codes) = statements(body);
        assert!(codes.is_empty(), "{body:?} reports {codes:?}");
        assert_eq!(statements.len(), 1, "{body:?} gives {statements:?}");
        statements.into_iter().next().unwrap_or_default()
    }

    /// The value of `const x := <text>;`.
    fn expression(text: &str) -> String {
        let declaration = statement(&format!("const x := {text};"));
        let inner = declaration.strip_prefix("(declaration identifier:x ").and_then(|rest| rest.strip_suffix(')'));
        inner.unwrap_or(&declaration).to_owned()
    }

    #[test]
    fn chain_stays_flat_without_precedence() {
        assert_eq!(
            expression("a + b * c - d"),
            "(chain identifier:a infix:+ identifier:b infix:* identifier:c infix:- identifier:d)"
        );
        assert_eq!(expression("a and not b or c is .some(_)").matches("infix:").count(), 3);
        assert_eq!(expression("(x)"), "(paren identifier:x)");
        assert_eq!(expression("(x,)"), "(tuple identifier:x)");
        assert_eq!(statements("const x := ();").1, [Code::UnexpectedToken], "`void`'s value is `.{{}}`, R-213");
        assert_eq!(statements("const x := (a: u32);").1, [Code::UnexpectedToken], "a tuple of one keeps its `,`");
    }

    #[test]
    fn fixity_follows_spacing() {
        assert_eq!(expression("x!.bytes()"), "(call (member (postfix identifier:x postfix:!)) (argument_list))");
        assert_eq!(statement("x = -1;"), "(expression_statement (chain identifier:x infix:= prefix:- number:1))");
        assert_eq!(expression("s[..]"), "(index identifier:s (argument_list (chain nullary:..)))");
        assert_eq!(expression("s[1..]"), "(index identifier:s (argument_list (chain number:1 postfix:..)))");
        assert_eq!(expression("s[..3]"), "(index identifier:s (argument_list (chain prefix:.. number:3)))");
        assert_eq!(expression("s[1..3]"), "(index identifier:s (argument_list (chain number:1 infix:.. number:3)))");
        assert_eq!(expression("a+b"), "(chain identifier:a infix:+ identifier:b)");
        assert_eq!(
            expression("first()? + x!"),
            "(chain (call identifier:first (argument_list)) postfix:? infix:+ identifier:x postfix:!)"
        );
    }

    #[test]
    fn leading_word_opens_a_form() {
        assert_eq!(
            statement("retry 3 { send() }"),
            "(expression_statement (form word:retry number:3 (block (expression_statement (call identifier:send \
             (argument_list))))))"
        );
        assert_eq!(
            statement("assert x == 3;"),
            "(expression_statement (form word:assert (chain identifier:x infix:== number:3)))"
        );
        assert_eq!(
            statement("io.print(x);"),
            "(expression_statement (call (member identifier:io) (argument_list identifier:x)))"
        );
    }

    #[test]
    fn else_if_nests_and_unroll_for_is_one_form() {
        assert_eq!(
            statement("if a { } else if b { } else { }"),
            "(expression_statement (form word:if identifier:a (block) word:else (form word:if identifier:b (block) \
             word:else (block))))"
        );
        assert_eq!(
            statement("unroll for f in fields { }"),
            "(expression_statement (form word:unroll word:for identifier:f word:in identifier:fields (block)))"
        );
        assert_eq!(
            statement("for:outer _ in 0..4 { break outer; }"),
            "(expression_statement (form (word identifier:outer) identifier:_ word:in (chain number:0 infix:.. \
             number:4) (block (break identifier:outer))))"
        );
    }

    #[test]
    fn limit_is_reserved_and_opens_its_clause() {
        assert_eq!(
            statement("while count < bound { }"),
            "(expression_statement (form word:while (chain identifier:count infix:< identifier:bound) (block)))"
        );
        assert_eq!(
            statement("while running limit iterations 8 { }"),
            "(expression_statement (form word:while identifier:running (limit word:iterations number:8) (block)))"
        );
        assert_eq!(
            statement("retry limit iterations 3 { send(); }"),
            "(expression_statement (form word:retry (limit word:iterations number:3) (block (expression_statement \
             (call identifier:send (argument_list))))))"
        );
        assert_eq!(
            statement("while x > 0 limit iterations 8 { }"),
            "(expression_statement (form word:while (chain identifier:x infix:> number:0) (limit word:iterations \
             number:8) (block)))"
        );
        assert_eq!(
            statement("loop limit iterations N * 2 and calls 3 { }"),
            "(expression_statement (loop (limit word:iterations (chain identifier:N infix:* number:2) word:calls \
             number:3) (block)))"
        );
        assert_eq!(expression("account.limit"), "(member identifier:account)");
        assert_eq!(expression("f(.limit)"), "(call identifier:f (argument_list enum_literal:.))");
        for body in [
            "let limit: u32 = 3;",
            "const limit := 3;",
            "let total := limit;",
            "let total := count + limit;",
            "f(limit);",
            "let apply := fn(limit: u32) { };",
            "const Pair := struct { limit: u32; };",
            "let pair := .{ limit = 3 };",
            "while count < limit { }",
            "for x in limit { }",
            "[limit] { }",
            "loop:limit { }",
            "limit = 3;",
            "break limit;",
            "loop { continue limit; }",
        ] {
            let source = format!("scope main;\n{body}\n");
            let diagnostics = parse(source.as_bytes(), FileId(0), "main").diagnostics;
            let at = source.find("limit").map(|at| at as u32);
            let starts: Vec<u32> =
                diagnostics.iter().filter_map(|diagnostic| Some(diagnostic.labels.first()?.span.start)).collect();
            assert_eq!((starts.len(), starts.first().copied()), (1, at), "{body} is one error at its `limit`");
        }
    }

    #[test]
    fn loop_label_after_the_limit_is_one_error_and_skips_its_line() {
        let (parsed, codes) = statements("loop limit none :outer { break outer; }\nstop();\n");
        assert_eq!(codes, [Code::UnexpectedToken]);
        assert_eq!(parsed.len(), 3, "the loop, its skipped line and the next statement: {parsed:?}");
        assert!(parsed[1].contains("error") && parsed[2].contains("stop"), "{parsed:?}");
        for nested in ["f(loop limit none :outer { });", "f(loop);", "let x := loop;"] {
            let (parsed, codes) = statements(&format!("{nested}\nstop();\n"));
            assert_eq!(codes, [Code::UnexpectedToken], "{nested}");
            assert!(parsed.last().is_some_and(|last| last.contains("stop")), "{nested} keeps the next: {parsed:?}");
        }
    }

    #[test]
    fn a_declaration_states_a_type_or_a_value_and_names_no_type() {
        let refused = ["let x = 1;", "const x;", "pub let x := 1;", "const mut x := 1;", "const scope: u32 = 1;"];
        for body in refused.into_iter().chain(["const struct := 1;", "const x := 1 else { };", "#tag f();", "@m f();"])
        {
            assert!(statements(body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        assert_eq!(statement("const f: fn(*u8, *mut T) -> T;").matches("(parameter ").count(), 2);
        assert_eq!(statement("const f: fn($s: scope);").matches("scope_import").count(), 1);
    }

    #[test]
    fn what_stands_whole_is_no_operand_and_takes_no_suffix() {
        for value in ["switch a { case _ { 1 } } + 2", "1 + retry 3 { }", "{ a }-b", "fn() { }(1)", "{ a }.b"] {
            let body = format!("const x := {value};");
            assert!(statements(&body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        assert_eq!(expression("(switch a { case _ { 1 } }) + 2").matches("(chain (paren (switch").count(), 1);
    }

    #[test]
    fn an_assignment_is_a_statement_whatever_its_spacing_and_never_a_value() {
        let assigned = "(expression_statement (chain identifier:x infix:= number:1))";
        for body in ["x = 1;", "x =1;", "x= 1;", "x=1;"] {
            assert_eq!(statement(body), assigned, "{body:?}");
        }
        for body in ["f(a = 1);", "return a = 1;", "let x := (a = 1);", "{ x = 1 }", "x = y = 1;", "f a += 1 { }"] {
            assert!(statements(body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        assert!(statement("with a.b = 1 { }").contains("infix:="));
    }

    #[test]
    fn mut_follows_a_symbol_operator() {
        assert_eq!(expression("&mut x"), "(chain prefix:& (mut identifier:x))");
        assert_eq!(expression("&mut *x"), "(chain prefix:& (mut (chain prefix:* identifier:x)))");
        assert!(statements("let x := mut y;").1.contains(&Code::UnexpectedToken));
    }

    #[test]
    fn a_mark_touches_its_names_and_a_source_is_text() {
        assert_eq!(statement("@not const x := 1;").matches("mark identifier:not").count(), 1);
        for body in ["@ a const x := 1;", "@a. b const x := 1;", "@.{} const x := 1;"] {
            assert!(statements(body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        for source in [b"scope main;\nconst x := \"\xff\";\n".as_slice(), b"scope main;\n// \0\n"] {
            let codes: Vec<Code> = parse(source, FileId(0), "main").diagnostics.iter().map(|item| item.code).collect();
            assert_eq!(codes, [Code::InvalidToken]);
        }
    }

    #[test]
    fn a_forms_words_and_operands_alternate() {
        assert_eq!(
            statement("retry work up 3 { }"),
            "(expression_statement (form word:retry identifier:work word:up number:3 (block)))"
        );
        for body in ["f 1 2;", "f a(1) b(2);", "if;", "let x := if;"] {
            assert!(statements(body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        assert_eq!(texts("a:// b"), vec!["a", ":"], "a comment is no part of a run");
    }

    #[test]
    fn a_function_literal_is_the_last_operand_of_a_chain_in_braces_only() {
        assert_eq!(expression("xs |> fn(x) { return x; }").matches("(function ").count(), 1);
        for body in ["let y := xs |> fn(x) x + 1;", "let y := xs |> fn(x) { return x; } + 1;", "f(&mut fn() { });"] {
            assert!(statements(body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        assert_eq!(expression("(fn(x) x + 1)").matches("(paren (function ").count(), 1, "R-219");
        assert_eq!(statement("const f: fn() -> fn(u8) -> u8;").matches("(function ").count(), 2);
    }

    #[test]
    fn a_distinct_type_takes_prefix_operators_and_no_infix_one() {
        assert_eq!(expression("distinct *mut u8"), "(distinct (chain prefix:* (mut identifier:u8)))");
        assert!(statements("let x := distinct T + 3;").1.contains(&Code::UnexpectedToken));
        assert_eq!(expression("distinct(T: type) T limit depth 3").matches("(limit word:depth number:3)").count(), 1);
        assert_eq!(
            statement("const S := struct { a: u32; } requires a > 0 limit depth 3;").matches("(limit ").count(),
            1,
            "a type constructor's nesting, R-067"
        );
    }

    #[test]
    fn a_quote_ends_in_an_assignment_and_a_block_does_not() {
        assert!(statements("let code := quote { a = b };").1.is_empty(), "R-255");
        assert!(statements("{ a = b }").1.contains(&Code::UnexpectedToken), "R-269");
    }

    #[test]
    fn a_const_names_no_literal_and_an_open_enum_has_a_backing_type() {
        for body in ["const 1 := f;", "const \"a\" := f;", "const E := enum open { a; };", "let mut x := = mut y;"] {
            assert!(statements(body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        assert!(statements("let (0, x) := pair else { return; };\nconst E := enum open u8 { a; };").1.is_empty());
    }

    #[test]
    fn an_operators_name_is_the_shape_of_its_use() {
        let names =
            ["(_ ..)", "(.. _)", "(..)", "(_ .+ _)", "(_ <$> _)", "(_ or not _)", "(retry _ {_})", "(_[_] = _)"];
        for name in names.into_iter().chain(["(.{ _ })", "(if _ {_} else _)", "(_?)", "(T[_])"]) {
            let declared = statement(&format!("const {name} := f;"));
            assert_eq!(declared, "(declaration operator_name:( identifier:f)", "{name:?}");
        }
        for name in ["( or _)", "(_ + -> _)", "(_[_] shape _ =)", "(= _)", "(_ ? ?)", "(_[_]if)"] {
            assert!(statements(&format!("const {name} := f;")).1.contains(&Code::UnexpectedToken), "{name:?}");
        }
    }

    #[test]
    fn an_asm_operand_binds_a_register_after_its_direction() {
        assert!(
            statements("asm(.x86_64)[in rcx = counter, out low: u32 = eax, clobber rdx] { \"rdpmc\" }").1.is_empty()
        );
        for body in ["asm(.x86_64)[low: u32 = eax] { }", "asm(.x86_64)[clobber rdx = eax] { }", "asm(.x)[to a] { }"] {
            assert!(statements(body).1.contains(&Code::UnexpectedToken), "{body:?}, R-241");
        }
    }

    #[test]
    fn after_a_block_only_a_word_on_its_line_goes_on() {
        for (body, expected) in [("if a { b }\nc = 1;", &[][..]), ("if a { b } c = 1;", &[Code::UnexpectedToken])] {
            let (statements, codes) = statements(body);
            assert_eq!(codes, expected, "{body:?}");
            assert_eq!(statements.len(), 2, "{body:?}: {statements:?}");
        }
        assert_eq!(statement("if a { b } else { c }").matches("word:").count(), 2);
        assert_eq!(statement("retry { } catch { }").matches("word:").count(), 2);
    }

    #[test]
    fn switch_scrutinee_and_patterns_end_at_a_brace() {
        assert_eq!(
            statement("switch shape { case .a(x), .b if x > 1 and let .some(y) := f(x) { y } case _ {} }"),
            "(expression_statement (switch identifier:shape (case (call enum_literal:. (argument_list identifier:x)) \
             enum_literal:. (guard (chain identifier:x infix:> number:1) (let_operand (call enum_literal:. \
             (argument_list identifier:y)) (call identifier:f (argument_list identifier:x)))) (block \
             (expression_statement identifier:y))) (case identifier:_ (block))))"
        );
    }

    #[test]
    fn function_signature_clauses_and_bodies() {
        assert_eq!(
            expression("fn[a, mut b](x: u32 = 1, $T: type) -> r: u32 requires x > 0 limit depth 8 { return r; }"),
            "(function (capture_list identifier:a (mut identifier:b)) (parameter_list (parameter identifier:x \
             identifier:u32 number:1) (parameter (compile_time identifier:T) identifier:type)) (named identifier:r \
             identifier:u32) (requires (chain identifier:x infix:> number:0)) (limit word:depth number:8) (block \
             (return identifier:r)))"
        );
        assert_eq!(
            expression("fn(item) item.weight()"),
            "(function (parameter_list (parameter identifier:item)) (call (member identifier:item) (argument_list)))"
        );
        assert_eq!(
            statement("const step: fn(x: f32);"),
            "(declaration identifier:step (function (parameter_list (parameter identifier:x identifier:f32))))"
        );
        assert_eq!(expression("fn() -> Result(u32, union { empty; }) { }").matches("(union").count(), 1);
    }

    #[test]
    fn a_function_type_as_a_result_leaves_the_clauses_and_the_body_to_the_outermost_function() {
        assert_eq!(
            expression("fn(p: u8) -> fn(a: u32) -> u32 { return g; }"),
            "(function (parameter_list (parameter identifier:p identifier:u8)) (function (parameter_list (parameter \
             identifier:a identifier:u32)) identifier:u32) (block (return identifier:g)))"
        );
        assert_eq!(
            expression("fn() -> f: fn() -> fn() limit depth 8 { }"),
            "(function (parameter_list) (named identifier:f (function (parameter_list) (function (parameter_list)))) \
             (limit word:depth number:8) (block))"
        );
    }

    #[test]
    fn operator_names_members_and_conversions() {
        assert_eq!(statement("pub const (_ + _) := f;"), "(declaration operator_name:( identifier:f)");
        assert_eq!(
            statement("const Price.(_ + _) := f;"),
            "(declaration (member_operator identifier:Price operator_name:() identifier:f)"
        );
        assert_eq!(statement("const (if _ {_} else _) := f;"), "(declaration operator_name:( identifier:f)");
        assert_eq!(expression("T.(x)"), "(convert identifier:T identifier:x)");
        assert_eq!(expression("(..)"), "operator_name:(");
        assert_eq!(
            expression("sort(xs, (_ < _))"),
            "(call identifier:sort (argument_list identifier:xs operator_name:())"
        );
        assert_eq!(expression("(a + b)"), "(paren (chain identifier:a infix:+ identifier:b))");
        assert_eq!(
            expression("T.{ a, b = c }"),
            "(literal identifier:T (item_list identifier:a (chain identifier:b infix:= identifier:c)))"
        );
    }

    #[test]
    fn types_values_and_blocks() {
        assert_eq!(
            statement("const S := struct(T: type) { @implicit a: T = 1; b: T; } requires a > 0;"),
            "(declaration identifier:S (struct (parameter_list (parameter identifier:T identifier:type)) (members \
             (annotated (annotations (mark identifier:implicit)) (field identifier:a identifier:T number:1)) (field \
             identifier:b identifier:T)) (requires (chain identifier:a infix:> number:0))))"
        );
        assert_eq!(expression("enum u8 { a = 1; }"), "(enum identifier:u8 (members (field identifier:a number:1)))");
        assert_eq!(expression("distinct(C: type) s64 requires value > 0").matches("(requires").count(), 1);
        assert_eq!(expression("scope \"std/job\"(.{ n = 3 })").matches("(scope_import string:").count(), 1);
        assert_eq!(
            expression("[items, mut total] { total }"),
            "(capture_block (capture_list identifier:items (mut identifier:total)) (block (expression_statement \
             identifier:total)))"
        );
        assert_eq!(
            statement("block:found { break found 1; }"),
            "(expression_statement (labeled_block identifier:found (block (break identifier:found number:1))))"
        );
        assert_eq!(statement("loop limit none { }"), "(expression_statement (loop (limit identifier:none) (block)))");
        assert_eq!(
            statement("defer(.error) f();"),
            "(defer (argument_list enum_literal:.) (call identifier:f (argument_list)))"
        );
        assert_eq!(
            expression("asm(.x86_64)[out low: u32 = eax] { \"rdtsc\" }"),
            "(asm (argument_list enum_literal:.) (argument_list (asm_operand identifier:low identifier:u32 \
             identifier:eax)) (block (expression_statement string:\"rdtsc\")))"
        );
        assert_eq!(
            statement("@trace(\"sum\") { }"),
            "(annotated (annotations (mark (call identifier:trace (argument_list string:\"sum\")))) \
             (expression_statement (block)))"
        );
        assert_eq!(
            statement("let .some(x) := f() else { return; };"),
            "(declaration (call enum_literal:. (argument_list identifier:x)) (call identifier:f (argument_list)) \
             (block (return)))"
        );
        assert_eq!(
            expression("quote { $body; }"),
            "(quote (block (expression_statement (compile_time identifier:body))))"
        );
    }

    #[test]
    fn scope_line_takes_parameters_requires_and_marks() {
        let source = b"scope job(workers: u64 = 8) requires workers > 0;\n@single\nconst x := 1;\n";
        let tree = parse(source, FileId(0), "job");
        assert!(tree.diagnostics.is_empty(), "{:?}", tree.diagnostics);
        let line = tree.children(SyntaxTree::ROOT).next().map(|node| sexp(&tree, source, node));
        assert_eq!(
            line.as_deref(),
            Some(
                "(scope_line identifier:job (parameter_list (parameter identifier:workers identifier:u64 number:8)) \
                 (requires (chain identifier:workers infix:> number:0)) (annotations (mark identifier:single)))"
            )
        );
    }

    #[test]
    fn missing_scope_line_is_n0001_once() {
        let codes = |source: &[u8]| -> Vec<Code> {
            parse(source, FileId(0), "main").diagnostics.iter().map(|diagnostic| diagnostic.code).collect()
        };
        assert_eq!(codes(b"const x := 1;\n"), [Code::MissingScopeLine]);
        assert_eq!(codes(b"scope main\nconst x := 1;\n"), [Code::MissingScopeLine], "the `;` is reported once");
    }

    #[test]
    fn a_scope_line_naming_a_reserved_word_is_one_error_at_the_word() {
        for word in TokenKind::KEYWORD_TEXTS {
            for rest in [";", "(size: u32 = 1);"] {
                let source = format!("// c\nscope {word}{rest}\nconst x := 1;\n");
                assert_eq!(one_fix(&source), (Code::UnexpectedToken, 11, vec![], source.clone()));
                let tree = parse(source.as_bytes(), FileId(0), "main");
                assert_eq!(tree.diagnostics[0].message, format!("expected a name, found the reserved word `{word}`"));
                let kinds: Vec<NodeKind> = tree.children(SyntaxTree::ROOT).map(|node| tree.kind(node)).collect();
                assert_eq!(kinds, [NodeKind::ScopeLine, NodeKind::Declaration], "{source:?}");
            }
        }
    }

    #[test]
    fn a_reserved_word_as_a_returned_value_is_one_error_at_it() {
        for word in ["limit", "in", "case", "else", "and", "requires", "pub", "const", "defer", "break"] {
            let source = format!("scope main;\nconst f := fn() {{\n    return {word};\n    stop();\n}};\n");
            let at = source.find(&format!(" {word};")).unwrap_or_default() + 1;
            assert_eq!(one_fix(&source), (Code::UnexpectedToken, at, vec![], source.clone()));
            let message = &parse(source.as_bytes(), FileId(0), "main").diagnostics[0].message;
            assert_eq!(*message, format!("expected a value, found the reserved word `{word}`"));
        }
        for next in ["let b := 2;", "defer f();"] {
            for space in [" ", "\n"] {
                let source = format!("scope main;\n{{ return{space}{next} }}\n");
                assert_eq!(one_fix(&source).3, source.replace("return", "return;"));
            }
        }
    }

    #[test]
    fn a_reserved_word_as_a_pattern_new_name_is_one_error_at_it() {
        let source = body_source("let .{ size as limit } := f();\nstop();");
        let at = source.find("limit").expect("the word");
        assert_eq!(one_fix(&source), (Code::UnexpectedToken, at, vec![], source.clone()));
        let message = &parse(source.as_bytes(), FileId(0), "main").diagnostics[0].message;
        assert_eq!(*message, "expected a new name after `as`, found the reserved word `limit`");
    }

    #[test]
    fn a_token_that_opens_no_statement_gets_no_semicolon() {
        for (body, wrong) in [("let x := 1 limit;", "limit"), ("return 3 limit;", "limit"), ("let x := 1 if;", "if")] {
            let source = body_source(&format!("{body}\nstop();"));
            let at = source.find(wrong).unwrap_or_default();
            assert_eq!(one_fix(&source), (Code::UnexpectedToken, at, vec![], source.clone()), "{body}");
        }
    }

    #[test]
    fn a_reserved_word_opening_a_statement_as_a_name_is_one_error_at_it() {
        for word in ["limit", "else", "in", "case", "and", "requires"] {
            for rest in [";", " := 3;", ": u32 = 3;", " = 3;"] {
                let body = format!("{word}{rest}\nstop();");
                let source = body_source(&body);
                let at = source.find(&body).expect("the body");
                assert_eq!(one_fix(&source), (Code::UnexpectedToken, at, vec![], source.clone()));
                let (statements, _) = statements(&body);
                assert_eq!(statements.len(), 2, "the word's line and the next statement: {statements:?}");
            }
        }
    }

    #[test]
    fn a_semicolon_the_recovery_took_is_not_missing() {
        let source = "scope main;\nconst f := fn(value -> u64 {\n    return value + f(value);\n};\n";
        assert_eq!(codes_of(source), [Code::UnexpectedToken], "the parameter list that never closes");
    }

    #[test]
    fn missing_semicolon_is_an_error_after_its_statement_and_parses_on() {
        let body = "let a := 1\nlet b := 2;";
        let (statements, codes) = statements(body);
        assert_eq!(codes, [Code::UnexpectedToken]);
        assert_eq!(statements, ["(declaration identifier:a number:1)", "(declaration identifier:b number:2)"]);
        let source = format!("scope main;\n{body}");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let edit = tree.diagnostics.first().and_then(|diagnostic| diagnostic.edits.first());
        let certain = Applicability::Certain;
        assert_eq!(
            edit.map(|edit| (edit.span.start, edit.text.as_str(), edit.applicability)),
            Some((22, ";", certain))
        );
        let primary = tree.diagnostics[0].labels[0].span;
        assert_eq!((primary.start, primary.end), (22, 22), "the empty span after the statement's last token, R-141");
    }

    #[test]
    fn bad_input_becomes_error_nodes_with_diagnostics() {
        let bodies =
            ["const x := (1 2;\n}", "}}}", "fn ( { [ ;", "switch x { 1 2 case _ {} }", "const := ;", "@", "x.;"];
        for body in bodies.into_iter().chain(["a + ;", "f(a b, c)", "struct { a }", "switch x ) case"]) {
            let source = format!("scope main;\n{body}");
            let tree = parse(source.as_bytes(), FileId(0), "main");
            assert!(tree.has_errors(), "{body:?} reports an error");
            assert!(tree.spans_walk(|_| {}).is_ok(), "{body:?} keeps a tree");
            let eof = tree.tokens.count() - 1;
            assert!(tree.last_token.iter().skip(1).all(|&last| last < eof), "{body:?}: no node covers Eof");
        }
    }

    #[test]
    fn invalid_tokens_report_n0005_once_each() {
        let tree = parse("scope main;\nconst x := \"open\n".as_bytes(), FileId(0), "main");
        let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
        assert_eq!(codes, [Code::InvalidToken]);
        let tree = parse("scope main;\nconst x := 1 \u{e9};\n".as_bytes(), FileId(0), "main");
        assert_eq!(tree.diagnostics.iter().filter(|diagnostic| diagnostic.code == Code::InvalidToken).count(), 1);
    }

    /// The one diagnostic of `source`: its code, start, and the source with its edits applied.
    fn one_fix(source: &str) -> (Code, usize, Vec<Applicability>, String) {
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert!(tree.spans_walk(|_| {}).is_ok(), "{source:?} keeps a tree");
        assert_eq!(tree.diagnostics.len(), 1, "{source:?} is one error: {:?}", tree.diagnostics);
        let diagnostic = &tree.diagnostics[0];
        let mut fixed = source.to_owned();
        for edit in diagnostic.edits.iter().rev() {
            fixed.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
        }
        let applicabilities = diagnostic.edits.iter().map(|edit| edit.applicability).collect();
        (diagnostic.code, diagnostic.labels[0].span.start as usize, applicabilities, fixed)
    }

    #[test]
    fn is_integer_takes_only_what_number_fault_takes() {
        const BYTES: &[u8] = b"019_xXafFe.";
        let mut integers = 0;
        for length in 1..=5 {
            for index in 0..BYTES.len().pow(length) {
                let text: Vec<u8> =
                    (0..length).map(|place| BYTES[index / BYTES.len().pow(place) % BYTES.len()]).collect();
                if is_integer(&text) {
                    integers += 1;
                    assert_eq!(number_fault(&text), None, "{}", String::from_utf8_lossy(&text));
                }
            }
        }
        assert!(integers > 100, "{integers}");
    }

    #[test]
    fn number_fault_names_the_first_wrong_byte() {
        for literal in [
            "0",
            "7",
            "10",
            "1_000_000",
            "0xFF_FF",
            "0XfF",
            "0o755",
            "0b10",
            "1.5",
            "0.5",
            "1e9",
            "2.5e-3",
            "1E+5",
            "0x1p-126",
            "0x1.8p3",
            "0x1.FFFFFEp127",
            "0x1e5",
            "1_0.2_0e1_0",
        ] {
            assert_eq!(number_fault(literal.as_bytes()), None, "{literal}");
        }
        for (text, fault) in [
            ("12km", NumberFault::WrongByte(2)),
            ("1.5f32", NumberFault::WrongByte(3)),
            ("0b102", NumberFault::WrongByte(4)),
            ("0b1.0", NumberFault::WrongByte(3)),
            ("0o78", NumberFault::WrongByte(3)),
            ("0xFG", NumberFault::WrongByte(3)),
            ("1__0", NumberFault::WrongByte(1)),
            ("1_", NumberFault::WrongByte(1)),
            ("0x_F", NumberFault::WrongByte(2)),
            ("12_e3", NumberFault::WrongByte(2)),
            ("1e_5", NumberFault::WrongByte(2)),
            ("1e5x", NumberFault::WrongByte(3)),
            ("0x1p2F", NumberFault::WrongByte(5)),
            ("1p3", NumberFault::WrongByte(1)),
            ("0755", NumberFault::LeadingZero),
            ("0_1", NumberFault::LeadingZero),
            ("0_", NumberFault::WrongByte(1)),
            ("0_km", NumberFault::WrongByte(1)),
            ("01.5", NumberFault::LeadingZero),
            ("0x1.8", NumberFault::ExponentMissing),
            ("0x", NumberFault::DigitMissing),
            ("1e", NumberFault::DigitMissing),
            ("0x1p-", NumberFault::DigitMissing),
        ] {
            assert_eq!(number_fault(text.as_bytes()), Some(fault), "{text}");
        }
    }

    #[test]
    fn leading_zero_suggests_each_reading_that_is_a_literal() {
        let cases: &[(&str, &str, &[&str])] = &[
            ("", "0755", &["755", "0o755"]),
            ("", "0_755", &["755", "0o755"]),
            ("", "0010", &["10", "0o10"]),
            ("", "00", &["0", "0o0"]),
            ("", "0089", &["89"]),
            ("", "00.5", &["0.5"]),
            ("", "01e5", &["1e5"]),
            ("", "0755.", &["755.0"]),
            ("", "00x10", &[]),
            ("", "00b11", &[]),
            ("", "0_0o17", &[]),
            ("pair.", "01", &["1"]),
        ];
        for &(before, wrong, readings) in cases {
            let source = format!("scope main;\nconst x := {before}{wrong};\n");
            let tree = parse(source.as_bytes(), FileId(0), "main");
            let [diagnostic] = tree.diagnostics.as_slice() else { panic!("{wrong} is one error") };
            assert_eq!(diagnostic.code, Code::LiteralInvalid, "{wrong}");
            let texts: Vec<&str> = diagnostic.edits.iter().map(|edit| edit.text.as_str()).collect();
            assert_eq!(texts, readings, "{wrong}");
            assert_eq!(diagnostic.notes.len(), readings.len(), "each reading of {wrong} has its help");
            for edit in &diagnostic.edits {
                assert_eq!(edit.applicability, Applicability::Suggested, "{wrong}");
                let mut fixed = source.clone();
                fixed.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
                assert_eq!(fixed, format!("scope main;\nconst x := {before}{};\n", edit.text), "{wrong}");
                assert_eq!(codes_of(&fixed), [], "`{}` parses", edit.text);
            }
        }
    }

    #[test]
    fn malformed_number_is_one_error_whose_fix_writes_a_literal() {
        let certain = Applicability::Certain;
        let suggested = Applicability::Suggested;
        for (wrong, offset, applicability, fixed) in [
            ("12km", 2, suggested, "km.(12)"),
            ("1.5f32", 3, suggested, "f32.(1.5)"),
            ("0xFFu32", 4, suggested, "u32.(0xFF)"),
            ("0x1.8", 0, certain, "0x1.8p0"),
            ("5.", 1, certain, "5.0"),
            (".5", 0, certain, "0.5"),
            ("(.5)", 1, certain, "(0.5)"),
            ("(.5e3)", 1, certain, "(0.5e3)"),
            ("f(5., 1)", 3, certain, "f(5.0, 1)"),
            ("-.5", 1, certain, "-0.5"),
            ("1 + 5.", 5, certain, "1 + 5.0"),
            ("x > 5. and y", 5, certain, "x > 5.0 and y"),
            ("x > 5. or y", 5, certain, "x > 5.0 or y"),
            ("5. in y", 1, certain, "5.0 in y"),
            ("(5. , 1)", 2, certain, "(5.0 , 1)"),
            ("5.\n", 1, certain, "5.0\n"),
            ("0xFF.", 0, certain, "0xFF.0p0"),
            (".5f32", 0, suggested, "f32.(0.5)"),
            (".5km", 0, suggested, "km.(0.5)"),
            ("(.5km)", 1, suggested, "(km.(0.5))"),
            ("(.5e-3)", 1, certain, "(0.5e-3)"),
        ] {
            let source = |value: &str| format!("scope main;\nconst x := {value};\n");
            let start = source(wrong).find(wrong).unwrap_or_default();
            let expected = (Code::LiteralInvalid, start + offset, vec![applicability], source(fixed));
            assert_eq!(one_fix(&source(wrong)), expected, "{wrong}");
            assert_eq!(codes_of(&source(fixed)), [], "the fix of {wrong} parses");
        }
        for (wrong, offset) in [
            ("0b102", 4),
            ("0xFG", 3),
            ("1__0", 1),
            ("0755km", 0),
            ("12in", 2),
            ("0x", 0),
            (".5__0", 0),
            (".5e", 0),
            (".5.", 0),
            (".5.6", 0),
            ("1.5.", 3),
            ("1e5.", 3),
            ("12km.", 2),
            ("1__0.", 1),
        ] {
            let source = format!("scope main;\nconst x := {wrong};\n");
            assert_eq!(one_fix(&source), (Code::LiteralInvalid, 23 + offset, vec![], source.clone()), "{wrong}");
        }
        for (wrong, fixed) in [
            ("if x == 5. { f(); }", "if x == 5.0 { f(); }"),
            ("if x > 5. {}", "if x > 5.0 {}"),
            ("while x < 5. limit iterations 3 {}", "while x < 5.0 limit iterations 3 {}"),
            ("loop limit iterations 5. { }", "loop limit iterations 5.0 { }"),
            ("switch 5. { }", "switch 5.0 { }"),
            ("switch x { case 5. { } }", "switch x { case 5.0 { } }"),
        ] {
            let source = body_source;
            let dot = source(wrong).find("5.").unwrap_or_default() + 1;
            let expected = (Code::LiteralInvalid, dot, vec![certain], source(fixed));
            assert_eq!(one_fix(&source(wrong)), expected, "{wrong}");
            assert_eq!(codes_of(&source(fixed)), [], "the fix of {wrong} parses");
        }
        let broken = body_source("let a := 5.\nf();");
        let dot = broken.find("5.").expect("the number") as u32 + 1;
        let found: Vec<(Code, u32)> = parse(broken.as_bytes(), FileId(0), "main")
            .diagnostics
            .iter()
            .map(|error| (error.code, error.labels[0].span.start))
            .collect();
        let expected = [(Code::LiteralInvalid, dot), (Code::UnexpectedToken, dot + 1)];
        assert_eq!(found, expected, "the `5.` and the missing `;`");
        for body in ["let a := 5. y;", "let a := f(5. y);", "let a := 5. u8.(3);"] {
            assert_eq!(codes_of(&body_source(body)), [Code::LiteralInvalid], "{body}");
        }
        for source in ["scope main;\nconst a := 5.", "scope main;\nconst f := fn() { let a := 5. };\n"] {
            assert_eq!(
                codes_of(source),
                [Code::LiteralInvalid, Code::UnexpectedToken],
                "{source:?} ends its statement"
            );
        }
        // What follows the `.` could be its member, so nothing there is certain; after it nothing else could.
        for (body, applicabilities) in [
            ("let a := 5. abs();", vec![suggested]),
            ("let a := 5.\n    abs();", vec![suggested, suggested]),
            ("let a := 5. (y);", vec![suggested]),
            ("let a := 0x1. y;", vec![suggested]),
            ("let a := 5.\nlet b := 2;", vec![certain, certain]),
        ] {
            let tree = parse(body_source(body).as_bytes(), FileId(0), "main");
            let found: Vec<Applicability> =
                tree.diagnostics.iter().flat_map(|error| &error.edits).map(|edit| edit.applicability).collect();
            assert_eq!(found, applicabilities, "{body:?}");
        }
        assert_eq!(codes_of(&body_source("let a := 5. );")), [Code::LiteralInvalid, Code::UnexpectedToken]);
        for statement in ["let a := 0755;", "0755 = b;"] {
            let codes = codes_of(&format!("scope main;\n{statement}\n"));
            assert_eq!(codes, [Code::LiteralInvalid, Code::UnexpectedToken], "a scope holds no {statement}");
        }
        for body in ["const x := 5.abs();", "const x := 0..5;", "const x := pair.1.2;", "const x := s[5..];"] {
            assert_eq!(codes_of(&format!("scope main;\n{body}\n")), [], "{body}");
        }
    }

    #[test]
    fn wrong_byte_message_names_the_part_it_stands_in() {
        for (text, message) in [
            ("0o78", "`8` is no octal digit"),
            ("0b102", "`2` is no binary digit"),
            ("0xFG", "`G` is no hexadecimal digit"),
            ("12km", "`k` is no decimal digit"),
            ("0x1p2F", "`F` is no decimal digit"),
            ("1e5x", "`x` is no decimal digit"),
            ("0xEG", "`G` is no hexadecimal digit"),
            ("1__0", "`_` stands only between two digits"),
        ] {
            let tree = parse(format!("scope main;\nconst x := {text};\n").as_bytes(), FileId(0), "main");
            let messages: Vec<&str> = tree.diagnostics.iter().map(|error| error.message.as_str()).collect();
            assert_eq!(messages, [message], "{text}");
        }
    }

    /// Statements that open with a reserved word and hold no jump.
    const WHOLE_STATEMENTS: &[&str] = &[
        "if x { }",
        "for y in z { }",
        "while x { }",
        "switch x { case 1 { } }",
        "loop { }",
        "block:a { }",
        "return x;",
        "defer f();",
    ];

    #[test]
    fn a_missing_semicolon_before_a_statement_on_its_line_is_suggested() {
        for next in WHOLE_STATEMENTS {
            let source = body_source(&format!("let y: u32 = 1 {next}"));
            let after = source.find("= 1").expect("the value") + 3;
            let fixed = source.replacen("= 1", "= 1;", 1);
            assert_eq!(codes_of(&fixed), [], "the fix of {source:?} parses");
            assert_eq!(one_fix(&source), (Code::UnexpectedToken, after, vec![Applicability::Suggested], fixed));
        }
    }

    #[test]
    fn a_parameter_of_marks_alone_is_an_error() {
        for parameters in ["@noalias", "@noalias, a: u32", "a: u32, @noalias", "#tag"] {
            let source = format!("scope main;\nconst f := fn({parameters}) {{ }};\n");
            let messages: Vec<String> = parse(source.as_bytes(), FileId(0), "main")
                .diagnostics
                .into_iter()
                .map(|error| error.message)
                .collect();
            assert_eq!(messages.len(), 1, "{source:?}: {messages:?}");
            assert!(messages[0].starts_with("expected a parameter, found "), "{source:?}: {messages:?}");
        }
    }

    #[test]
    fn a_missing_semicolon_after_a_jump_keeps_the_next_statement() {
        for jump in ["break", "continue"] {
            for next in ["let b := 2;", "if x { }", "return;", "break;", "limit = 3;"] {
                let source = format!("scope main;\nloop {{ {jump}\n{next} }}\n");
                let tree = parse(source.as_bytes(), FileId(0), "main");
                let error = &tree.diagnostics[0];
                let after = source.find(jump).unwrap_or_default() + jump.len();
                assert_eq!(error.labels[0].span.start as usize, after, "{source:?}: {:?}", tree.diagnostics);
                let edits: Vec<(u32, &str)> =
                    error.edits.iter().map(|edit| (edit.span.start, edit.text.as_str())).collect();
                assert_eq!(edits, [(after as u32, ";")], "{source:?}");
                assert_eq!(tree.diagnostics.len(), 1, "{source:?}: {:?}", tree.diagnostics);
            }
            for next in ["let b := 2;"].iter().chain(WHOLE_STATEMENTS) {
                let on_line = format!("scope main;\nloop {{ {jump} {next} }}\n");
                assert_eq!(one_fix(&on_line).3, on_line.replacen(jump, &format!("{jump};"), 1));
            }
            for label in ["if", "limit", "loop"] {
                let source = format!("scope main;\nloop {{ {jump} {label}; }}\n");
                let at = source.find(&format!(" {label};")).unwrap_or_default() + 1;
                assert_eq!(one_fix(&source), (Code::UnexpectedToken, at, vec![], source.clone()), "a bad label");
            }
        }
    }

    #[test]
    fn a_reserved_word_standing_as_a_name_is_one_error_at_it() {
        for word in TokenKind::KEYWORD_TEXTS {
            for (before, after) in [
                ("const ", ": u32 = 1;"),
                ("const ", " := 1;"),
                ("const Pair := struct { ", ": u32; };"),
                ("const Shape := union { ", "; };"),
                ("const f := fn(", ": u32) { };"),
                ("const f := fn(a: u32, ", ") { };"),
                ("const f := fn($", ": type) { };"),
                ("const f := fn(mut ", ": u32) { };"),
                ("let mut ", ": u32 = 1;"),
            ] {
                let source = format!("scope main;\n{before}{word}{after}\nconst next := 2;\n");
                let tree = parse(source.as_bytes(), FileId(0), "main");
                let starts: Vec<u32> =
                    tree.diagnostics.iter().map(|diagnostic| diagnostic.labels[0].span.start).collect();
                assert_eq!(starts, [12 + before.len() as u32], "{source:?}: {:?}", tree.diagnostics);
                let last = tree.child_last(SyntaxTree::ROOT).map(|node| sexp(&tree, source.as_bytes(), node));
                assert_eq!(last.as_deref(), Some("(declaration identifier:next number:2)"), "{source:?}");
            }
        }
        for body in ["let x := if;", "f(while);", "return tail;", "let true := f() else { return; };"] {
            let expected = usize::from(!body.contains("else"));
            assert_eq!(codes_of(&body_source(body)).len(), expected, "{body}");
        }
    }

    fn codes_of(source: &str) -> Vec<Code> {
        let tree = parse(source.as_bytes(), FileId(0), "main");
        assert!(tree.spans_walk(|_| {}).is_ok(), "the tree of a {} byte source walks", source.len());
        tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect()
    }

    /// Each shape nested `levels` deep: its opening, the innermost operand, its closing.
    fn nested_source(shape: &str, levels: usize) -> String {
        let (open, inner, close) = match shape {
            "(" => ("(", "1", ")"),
            "{" => ("{ ", "1", " }"),
            ".{" => (".{ ", "1", " }"),
            "f(" => ("f(", "1", ")"),
            "x[" => ("x[", "1", "]"),
            "[" => ("[a] { ", "1", " }"),
            "mut" => ("&mut ", "x", ""),
            ".b" => ("", "a", ".b"),
            "()" => ("", "f", "()"),
            _ => panic!("no shape {shape}"),
        };
        format!("scope main;\nconst v := {}{inner}{};\n", open.repeat(levels), close.repeat(levels))
    }

    #[test]
    fn nesting_holds_256_levels_of_each_shape_and_reports_the_257th_once() {
        for shape in ["(", "{", ".{", "f(", "x[", "[", "mut", ".b", "()"] {
            let levels = NESTING_MAX as usize;
            assert_eq!(codes_of(&nested_source(shape, levels)), [], "{levels} levels of {shape}");
            assert_eq!(codes_of(&nested_source(shape, levels + 1)), [Code::NestingTooDeep], "257 levels of {shape}");
            assert_eq!(codes_of(&nested_source(shape, levels * 20)), [Code::NestingTooDeep], "5120 levels of {shape}");
        }
    }

    #[test]
    fn each_joined_prefix_symbol_is_a_level() {
        for symbol in ["*", "&"] {
            for (levels, codes) in [(256, &[][..]), (257, &[Code::NestingTooDeep]), (50_000, &[Code::NestingTooDeep])] {
                let symbols = symbol.repeat(levels);
                assert_eq!(codes_of(&format!("scope main;\nconst v := {symbols}x;\n")), codes, "{levels} {symbol}");
                let inner = symbol.repeat(levels - 1);
                let source = format!("scope main;\nconst v := f({inner}x, 1);\nconst after := 1;\n");
                assert_eq!(codes_of(&source), codes, "a call and {levels} - 1 {symbol} in it");
            }
        }
        let flat = format!("scope main;\nconst v := {}*x;\n", "*x + ".repeat(1000));
        assert_eq!(codes_of(&flat), [], "operators of neighbouring operands are not nested");
    }

    #[test]
    fn a_visibility_word_before_a_field_is_one_error_a_certain_fix_deletes() {
        for word in ["private", "public", "protected", "pub", "private pub", "pub public"] {
            for (members, fixed) in [
                ("struct { WORD health: u32; mana: u32; }", "struct { health: u32; mana: u32; }"),
                ("struct { health: u32; WORD mana: u32 = 3; }", "struct { health: u32; mana: u32 = 3; }"),
                ("union { WORD idle; counted: u32; }", "union { idle; counted: u32; }"),
                ("union { idle; WORD counted: u32; }", "union { idle; counted: u32; }"),
            ] {
                let source = format!("scope main;\nconst S := {};\n", members.replace("WORD", word));
                let tree = parse(source.as_bytes(), FileId(0), "main");
                let [diagnostic] = tree.diagnostics.as_slice() else { panic!("{source}: {:?}", tree.diagnostics) };
                let at = source.find(word).expect("the word stands in the source") as u32;
                let span = diagnostic.labels[0].span;
                assert_eq!((span.start, span.end), (at, at + word.len() as u32), "at the word: {source}");
                let [edit] = diagnostic.edits.as_slice() else { panic!("one edit: {diagnostic:?}") };
                assert_eq!(edit.applicability, Applicability::Certain, "{source}");
                let mut text = source.clone();
                text.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
                assert_eq!(text, format!("scope main;\nconst S := {fixed};\n"));
                assert_eq!(codes_of(&text), [], "{text}");
            }
        }
        assert_eq!(codes_of("scope main;\nconst S := struct { private: u32; public: u32; };\n"), []);
    }

    #[test]
    fn nesting_past_the_limit_keeps_the_statements_after_it() {
        let deep = nested_source("f(", NESTING_MAX as usize + 1);
        let source = format!("{deep}const after := 1;\n");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let last = tree.child_last(SyntaxTree::ROOT).map(|node| sexp(&tree, source.as_bytes(), node));
        assert_eq!(last.as_deref(), Some("(declaration identifier:after number:1)"));
        assert_eq!(tree.kinds.iter().filter(|&&kind| kind == NodeKind::Error).count(), 1);
    }

    #[test]
    fn a_scope_holds_constants_alone_and_reports_anything_else_once() {
        for text in ["main();", "let a := 1;", "@align(8) let a := 1;", "a = 1;", "{ f(); }", "return;", "let a := 1"] {
            assert_eq!(codes_of(&format!("scope main;\n{text}\n")), [Code::UnexpectedToken], "{text}");
            assert_eq!(codes_of(&format!("scope main;\nconst s := scope {{ {text} }};\n")), [Code::UnexpectedToken]);
        }
        assert_eq!(codes_of("scope main;\npub const a := 1;\n@inline const s := scope { const b := 1; };\n"), []);
    }

    #[test]
    fn a_line_without_its_semicolon_keeps_the_next_line() {
        for (body, kept) in [("let a := 1 b\nlet c := 2;", "c"), ("const x := 1 2\nconst y := 3;", "y")] {
            let (statements, codes) = statements(body);
            assert_eq!(codes, [Code::UnexpectedToken], "{body:?}");
            assert_eq!(statements.len(), 3, "{body:?}: {statements:?}");
            assert!(statements[2].starts_with(&format!("(declaration identifier:{kept} ")), "{body:?}: {statements:?}");
        }
        let (statements, _) = statements("let a := 1 f(\n2);\nlet c := 3;");
        assert_eq!(statements.last().map(String::as_str), Some("(declaration identifier:c number:3)"));
    }

    #[test]
    fn a_misplaced_scope_line_is_reported_once() {
        for source in ["// c\nconst a := 1;\nscope main;\n", "const a := 1;\nscope main(T: type);\nconst b := 2;\n"] {
            let tree = parse(source.as_bytes(), FileId(0), "main");
            let codes: Vec<Code> = tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect();
            assert_eq!(codes, [Code::MissingScopeLine], "{source:?}");
            assert!(tree.children(SyntaxTree::ROOT).any(|node| tree.kind(node) == NodeKind::ScopeLine));
        }
        let codes = codes_of("const a := 1;\nscope main\nconst b := 2;\n");
        assert_eq!(
            codes,
            [Code::MissingScopeLine, Code::UnexpectedToken],
            "its own missing `;` is a mistake of its own"
        );
        assert_eq!(codes_of("scope main;\nscope other;\n"), [Code::UnexpectedToken], "a second scope line is an error");
    }

    #[test]
    fn only_the_listed_tokens_count_as_space_for_fixity() {
        assert_eq!(expression("f(-x)"), "(call identifier:f (argument_list (chain prefix:- identifier:x)))");
        assert_eq!(expression("{ -x }"), "(block (expression_statement (chain prefix:- identifier:x)))");
        assert_eq!(expression("{ x! }"), "(block (expression_statement (chain identifier:x postfix:!)))");
        assert_eq!(expression("(a)-b"), "(chain (paren identifier:a) infix:- identifier:b)");
        let (_, braced) = statements("const x := {-x};\n");
        assert_eq!(braced, [Code::UnexpectedToken], "`{{` is no space on R-257's list, so `-` is infix");
        let (_, after_semicolon) = statements("const x := y;-z;\n");
        assert_eq!(after_semicolon, [Code::UnexpectedToken], "`;` is space only on an operator's right");
        let (_, before_brace) = statements("const x := { y!};\n");
        assert_eq!(before_brace, [Code::UnexpectedToken], "`}}` is no space on R-257's list, so `!` is infix");
        assert_eq!(expression("-x"), "(chain prefix:- identifier:x)");
    }

    #[test]
    fn spans_walk_rejects_a_broken_tree_without_panicking() {
        let source = b"scope main;\nconst x := f(a, b);\n";
        let tree = parse(source, FileId(0), "main");
        let call = (0..tree.count()).find(|&index| tree.kind(NodeIndex(index)) == NodeKind::Call).unwrap_or(0);
        let mut out_of_range = tree.clone();
        out_of_range.data[call as usize][0] = tree.count() + 5;
        assert!(out_of_range.spans_walk(|_| {}).is_err());
        let mut range_past_extra = tree.clone();
        let file = range_past_extra.data[0];
        range_past_extra.data[0] = [file[0], file[1] + 100];
        assert!(range_past_extra.spans_walk(|_| {}).is_err());
        let mut shared = tree.clone();
        let arguments = tree.data[call as usize][1];
        shared.data[call as usize][0] = arguments;
        assert!(shared.spans_walk(|_| {}).is_err(), "a child reached twice breaks the tree");
    }

    #[test]
    fn spans_walk_takes_one_step_per_child_of_a_wide_node() {
        let arguments = vec!["a"; 100_000].join(", ");
        let source = format!("scope main;\nconst x := f({arguments});\n");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let mut steps: u64 = 0;
        assert!(tree.spans_walk(|_| steps += 1).is_ok());
        assert_eq!(steps, u64::from(tree.count()) * 2 - 1, "one run before each child and one after the last");
    }

    #[test]
    fn statements_end_with_a_semicolon_unless_they_end_in_a_block() {
        assert!(statements("x = 1").1.contains(&Code::UnexpectedToken));
        assert!(statements("switch x { case _ {} }\nloop { }\nblock:b { }\n[a] { }\n").1.is_empty());
        assert!(statements("const f := fn() { 1 };").1.is_empty(), "a block's last expression is its value");
        assert_eq!(statements(";").1, [Code::UnexpectedToken]);
        let source = b"scope main;\nloop { };\n";
        let edits: Vec<Edit> =
            parse(source, FileId(0), "main").diagnostics.into_iter().flat_map(|item| item.edits).collect();
        let span = Span::new(FileId(0), 20, 21);
        assert_eq!(edits, [Edit { applicability: Applicability::Certain, span, text: String::new() }], "R-027");
    }

    #[test]
    fn items_walk_pre_order_with_depth_and_skip_the_root() {
        let source = b"scope main;\nconst x := a + 1;\n";
        let tree = parse(source, FileId(0), "main");
        let items = tree.items(source);
        let lines: Vec<String> = items.iter().map(NodeItem::line).collect();
        assert_eq!(lines.first().map(String::as_str), Some("2 scope_line 0..11 \"scope\""));
        assert!(lines.iter().any(|line| line == "    5 operator 25..26 \"+\""), "{lines:?}");
        assert_eq!(lines.len() as u32, tree.count() - 1);
        let fields = items[0].fields();
        assert_eq!(fields.get("kind").and_then(serde_json::Value::as_str), Some("scope_line"));
        assert_eq!(fields.get("depth").and_then(serde_json::Value::as_u64), Some(0));
    }

    #[test]
    fn node_kinds_have_names_and_shapes() {
        assert_eq!(NodeKind::Chain.name(), "chain");
        assert_eq!(NodeKind::Chain.shape(), Shape::Range);
        assert_eq!(NodeKind::Call.shape(), Shape::Pair);
        assert_eq!(NodeKind::Identifier.shape(), Shape::Leaf);
        assert_eq!(Fixity::from_word(Fixity::Postfix as u32), Fixity::Postfix);
    }
}
