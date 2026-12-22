//! Tokens and the flat lossless tree, COMPILER_SPEC, Pipeline and data structures: the lexer of R-122 and R-262 writes
//! a token kind and a start per token into two parallel arrays, trivia kept, so the tokens' texts give the file back.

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
            pub fn keyword(word: &[u8]) -> Option<Self> {
                let Ok(text) = std::str::from_utf8(word) else { return None };
                match text {
                    $($text => Some(Self::$keyword),)*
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

const _: () = assert!(size_of::<TokenKind>() == 1);
const _: () = assert!(size_of::<TokenIndex>() == 4);

impl TokenKind {
    /// Whitespace and comments: kept in the arrays, skipped by the parser.
    pub fn is_trivia(self) -> bool {
        matches!(self, Self::Whitespace | Self::Comment | Self::DocComment | Self::FileComment)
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
        let position = index.0 as usize;
        let last = self.starts.last().copied().unwrap_or(0);
        let start = self.starts.get(position).copied().unwrap_or(last);
        let end = self.starts.get(position + 1).copied().unwrap_or(start);
        start..end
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
        b':' if next.is_some_and(is_symbol) => (TokenKind::Symbol, symbol_end(source, position + 1, false)),
        b':' => (TokenKind::Colon, position + 1),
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
/// digits ending in `p` as `0x1.FFFFFEp127` needs, and a sign right after the exponent letter. After a member `.`, a `.` touching its left
/// operand, only decimal digits lex, so `pair.1.2` is two fields.
fn number_end(source: &[u8], position: usize, previous: &[TokenKind]) -> usize {
    let member = match previous {
        [.., before, TokenKind::Dot] => !before.is_trivia(),
        _ => false,
    };
    if member {
        return run_end(source, position, |byte| byte.is_ascii_digit());
    }
    let hexadecimal = source[position] == b'0' && matches!(source.get(position + 1), Some(b'x' | b'X'));
    let mut has_dot = false;
    let mut end = position + 1;
    while let Some(&byte) = source.get(end) {
        let joins = match byte {
            _ if is_identifier_continue(byte) => true,
            b'.' => {
                !has_dot
                    && (source.get(end + 1).is_some_and(u8::is_ascii_digit)
                        || hexadecimal && hexadecimal_fraction(source, end + 1))
            }
            b'+' | b'-' => {
                let exponent: &[u8] = if hexadecimal { b"pP" } else { b"eE" };
                exponent.contains(&source[end - 1])
            }
            _ => false,
        };
        if !joins {
            break;
        }
        has_dot |= byte == b'.';
        end += 1;
    }
    end
}

/// Whether hexadecimal digits from `position` end in the binary exponent `p` or `P`, a hexadecimal float's fraction.
fn hexadecimal_fraction(source: &[u8], position: usize) -> bool {
    let end = run_end(source, position, |byte| byte.is_ascii_hexdigit());
    end > position && matches!(source.get(end), Some(b'p' | b'P'))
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

/// A run of symbol characters from `position`, never across `//`; `dots` lets `.` join, after a leading `..`.
fn symbol_end(source: &[u8], mut position: usize, dots: bool) -> usize {
    while let Some(&byte) = source.get(position) {
        let comment = byte == b'/' && source.get(position + 1) == Some(&b'/');
        if comment || !(is_symbol(byte) || (dots && byte == b'.')) {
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
/// name and `;`, or `(` for parameters. The fix inserts `scope <stem>;` where the line belongs, below any comment, and
/// is `certain` only when the stem is an identifier.
pub fn scope_line_missing(tokens: &Tokens, source: &[u8], file: FileId, stem: &str) -> Option<Diagnostic> {
    let first = tokens.significant(TokenIndex(0));
    let name = tokens.significant(TokenIndex(first.0 + 1));
    let after = tokens.significant(TokenIndex(name.0 + 1));
    let opens_scope = tokens.kind(first) == TokenKind::Scope && tokens.kind(name) == TokenKind::Identifier;
    if opens_scope && matches!(tokens.kind(after), TokenKind::Semicolon | TokenKind::ParenOpen) {
        return None;
    }
    let stem_is_identifier = stem.bytes().next().is_some_and(is_identifier_start)
        && stem.bytes().all(is_identifier_continue)
        && TokenKind::keyword(stem.as_bytes()).is_none();
    let applicability = if stem_is_identifier { Applicability::Certain } else { Applicability::Suggested };
    let diagnostic = Diagnostic::error(Code::MissingScopeLine, "missing scope line");
    if opens_scope {
        let end = tokens.range(name).end;
        let label = "the scope line ends with `;`";
        return Some(
            diagnostic
                .with_primary(Span::new(file, tokens.range(first).start, end), label)
                .with_help("end the scope line with `;`")
                .with_edit(Applicability::Certain, Span::new(file, end, end), ";"),
        );
    }
    let range = tokens.range(first);
    let at_end = tokens.kind(first) == TokenKind::Eof;
    let mut text = format!("scope {stem};\n");
    if at_end && source.last().is_some_and(|&byte| byte != b'\n') {
        text.insert(0, '\n');
    }
    if !at_end {
        text.push('\n');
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
            .with_edit(applicability, Span::new(file, range.start, range.start), text),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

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
                     return defer asm quote requires block enum if else while for in unroll and or not is with \
                     tail true false";
        let scanned = kinds(words);
        assert_eq!(scanned.len(), 37);
        assert!(scanned[..36].iter().all(|kind| kind.is_keyword()), "{scanned:?}");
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
}
