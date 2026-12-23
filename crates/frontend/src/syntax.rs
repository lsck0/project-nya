//! Tokens and the flat lossless tree, COMPILER_SPEC, Pipeline and data structures: the lexer of R-122 and R-262 writes
//! a token kind and a start per token into two parallel arrays, trivia kept, so the tokens' texts give the file back;
//! the parser writes nodes of a kind, a first and last token and two data words, children in `extra`, chains flat and
//! forms by the leading-word rule, R-269, R-270, and never fails.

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
/// digits ending in `p` as `0x1.FFFFFEp127` needs, and a sign right after the exponent letter. After a member `.`, a
/// `.` touching its left operand, only decimal digits lex, so `pair.1.2` is two fields.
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
/// name and `;`, or `(` for parameters. A scope line standing below moves up where the line belongs, below any
/// comment; otherwise the fix inserts `scope <stem>;` there, `certain` only when the stem is an identifier and no
/// `scope name` the parser could read as a misplaced scope line stands below.
pub fn scope_line_missing(tokens: &Tokens, source: &[u8], file: FileId, stem: &str) -> Option<Diagnostic> {
    let first = tokens.significant(TokenIndex(0));
    let name = tokens.significant(TokenIndex(first.0 + 1));
    let after = tokens.significant(TokenIndex(name.0 + 1));
    let opens_scope = tokens.kind(first) == TokenKind::Scope && tokens.kind(name) == TokenKind::Identifier;
    if opens_scope && matches!(tokens.kind(after), TokenKind::Semicolon | TokenKind::ParenOpen) {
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
    if let Some(misplaced) = scope_line_misplaced(tokens, source, first) {
        return Some(
            diagnostic
                .with_primary(Span::new(file, range.start, range.end), "the scope line comes before this")
                .with_secondary(Span::new(file, misplaced.start, misplaced.end), "it stands here")
                .with_note("every file's first line that is not a comment states its scope")
                .with_help("move the scope line up")
                .with_edit(
                    Applicability::Certain,
                    Span::new(file, range.start, range.start),
                    format!("{}\n", misplaced.line),
                )
                .with_edit(
                    Applicability::Certain,
                    Span::new(file, misplaced.removed.start as u32, misplaced.removed.end as u32),
                    "",
                ),
        );
    }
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

/// Nesting deeper than this is an error node, so the parser's recursion and every recursive walk of the tree are
/// bounded. A level is an operand that holds others, `(`, `[`, `{`, `.{`, `fn`, a form and the like, or a suffix, a
/// call, an index, a member or a literal after its type.
pub const NESTING_MAX: u32 = 256;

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
    // `{ a, b = c }` of a literal.
    ItemList = "item_list" Range,
    // `{ fields; declarations; }` of a struct, union or enum.
    Members = "members" Range,
    // `name: T = default`: name, type, default.
    Parameter = "parameter" Range,
    // `name: T`, a named result, tuple field or constraint: name, type.
    Named = "named" Pair,
    // `fn[captures](parameters) -> result requires ... limit ... body`: those six.
    Function = "function" Range,
    // `struct(parameters) head { members } requires ...`: parameters, head, members, requires.
    Struct = "struct" Range,
    Union = "union" Range,
    Enum = "enum" Range,
    // `distinct(parameters) T requires ...`: parameters, type, requires.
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

const _: () = assert!(size_of::<NodeKind>() == 1);
const _: () = assert!(size_of::<NodeIndex>() == 4);
const _: () = assert!(size_of::<Fixity>() == 4);
const _: () = assert!(size_of::<Shape>() == 1);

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
}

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

    /// The node's last present child.
    pub fn child_last(&self, node: NodeIndex) -> Option<NodeIndex> {
        self.children(node).next_back()
    }

    /// The bytes from the node's first token to the end of its last.
    pub fn byte_range(&self, node: NodeIndex) -> Range<u32> {
        self.tokens.range(self.main_token(node)).start..self.tokens.range(self.last_token(node)).end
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
        },
        stack: std::mem::take(&mut scratch.stack),
        depth: 0,
        limit_reached: false,
        deep_reported: false,
        diagnosed_at: usize::MAX,
        recovery_pending: false,
        scope_line_reported: missing.is_some(),
    };
    parser.tree.diagnostics.extend(missing);
    parser.tree.diagnostics.extend(doc_comment_problem);
    parser.lex_errors_report();
    parser.file_parse();
    scratch.significant = std::mem::take(&mut parser.significant);
    scratch.stack = std::mem::take(&mut parser.stack);
    SCRATCH.with(|cell| cell.replace(scratch));
    parser.tree
}

/// Where an expression stops, R-270. `Normal` takes blocks and leading words; `Restricted`, a scrutinee, pattern,
/// result type or clause, ends at a `{` and opens only reserved forms; `FORM` is an operand of a form, which also ends
/// at `in`; `TYPE` and `GUARD` stop at a lone `=` and at `and`.
#[derive(Clone, Copy)]
struct Context {
    block_ends: bool,
    leading_words: bool,
    in_ends: bool,
    equal_ends: bool,
    and_ends: bool,
}

const NORMAL: Context =
    Context { block_ends: false, leading_words: true, in_ends: false, equal_ends: false, and_ends: false };
const RESTRICTED: Context =
    Context { block_ends: true, leading_words: false, in_ends: false, equal_ends: false, and_ends: false };
const FORM: Context = Context { in_ends: true, ..RESTRICTED };
const TYPE: Context = Context { leading_words: false, equal_ends: true, ..NORMAL };
const RESULT: Context = Context { equal_ends: true, ..RESTRICTED };
const GUARD: Context = Context { and_ends: true, ..RESTRICTED };

/// What a bracketed list holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Item {
    Argument,
    Parameter,
    Capture,
    Element,
    AsmOperand,
}

/// What a run of statements is: a file's body, a block's or a struct's members.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Statements {
    File,
    Block,
    Members,
}

/// Where an operand began, the node and `extra` lengths and the position, for `too_deep` to drop what it built.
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
    /// A statement ended without its `;` and the rest of its line is to be skipped.
    recovery_pending: bool,
    /// N0001 already reports the scope line, its missing `;` included.
    scope_line_reported: bool,
}

impl Parser<'_> {
    // Tokens.

    fn token(&self, offset: usize) -> u32 {
        let last = self.significant.len().saturating_sub(1);
        self.significant.get((self.position + offset).min(last)).copied().unwrap_or(0)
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

    /// A line break between the token at `offset` and the significant token before it.
    fn newline_before(&self, offset: usize) -> bool {
        let token = self.token(offset);
        let before = match (self.position + offset).checked_sub(1) {
            Some(position) => self.significant.get(position).copied().unwrap_or(0),
            None => return true,
        };
        (before + 1..token).any(|index| self.tree.tokens.text(TokenIndex(index), self.source).contains(&b'\n'))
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
        for (index, &kind) in self.tree.tokens.kinds.iter().enumerate() {
            let message = match kind {
                TokenKind::Invalid => "invalid character",
                TokenKind::InvalidUtf8 => "invalid UTF-8",
                TokenKind::TooLarge => "file larger than 4 GiB",
                TokenKind::StringUnterminated | TokenKind::PrefixedStringUnterminated => "unterminated string",
                TokenKind::CharacterUnterminated => "unterminated character literal",
                _ => continue,
            };
            let range = self.tree.tokens.range(TokenIndex(index as u32));
            let span = Span::new(self.file, range.start, range.end);
            self.tree.diagnostics.push(Diagnostic::error(Code::InvalidToken, message).with_primary(span, message));
        }
    }

    /// Reports the token at the parser's position as not what `what` names, once per position, and never next to a
    /// token the lexer already reported.
    fn expected(&mut self, what: &str) {
        let lexer_reported = |kind: TokenKind| kind.is_error();
        let before = self.tree.tokens.kind(TokenIndex(self.previous()));
        let reported = self.position == self.diagnosed_at || self.limit_reached;
        if reported || lexer_reported(self.peek()) || lexer_reported(before) {
            return;
        }
        self.diagnosed_at = self.position;
        let found = self.found_describe();
        let range = self.tree.tokens.range(TokenIndex(self.token(0)));
        let diagnostic = Diagnostic::error(Code::UnexpectedToken, format!("expected {what}, found {found}"))
            .with_primary(Span::new(self.file, range.start, range.end), format!("expected {what}"));
        self.tree.diagnostics.push(diagnostic);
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

    /// A statement's `;`; when it is missing, the diagnostic's fix inserts it after the statement, and a statement
    /// that goes on on the same line is skipped to its end.
    fn semicolon_expect(&mut self) {
        if self.eat(TokenKind::Semicolon) {
            return;
        }
        let reported = self.diagnostics_count();
        self.expected("`;`");
        if self.diagnostics_count() > reported {
            let end = self.tree.tokens.range(TokenIndex(self.previous())).end;
            if let Some(diagnostic) = self.tree.diagnostics.pop() {
                let edit = diagnostic.with_edit(Applicability::Suggested, Span::new(self.file, end, end), ";");
                self.tree.diagnostics.push(edit);
            }
        }
        if !self.newline_before(0) && !matches!(self.peek(), TokenKind::Eof | TokenKind::BraceClose) {
            self.recovery_pending = true;
        }
    }

    fn diagnostics_count(&self) -> usize {
        self.tree.diagnostics.len()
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
        for column in [&mut self.tree.main_token, &mut self.tree.last_token] {
            column.truncate(start.nodes);
        }
        self.tree.kinds.truncate(start.nodes);
        self.tree.data.truncate(start.nodes);
        self.tree.extra.truncate(start.extra);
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

    // The file and statements.

    fn file_parse(&mut self) {
        let root = self.node(NodeKind::File, 0, [0, 0]);
        let mark = self.stack.len();
        if self.peek() == TokenKind::Scope && self.kind_at(1) == TokenKind::Identifier {
            let line = self.scope_line(self.scope_line_reported);
            self.stack.push(line);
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
        let name = self.leaf(NodeKind::Identifier);
        self.stack.push(name);
        let parameters = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            self.list(NodeKind::ParameterList, TokenKind::ParenClose, Item::Parameter).0
        } else {
            0
        };
        self.stack.push(parameters);
        let requires = if self.peek() == TokenKind::Requires { self.requires() } else { 0 };
        self.stack.push(requires);
        if !self.eat(TokenKind::Semicolon) && !semicolon_reported {
            self.semicolon_expect();
        }
        let marks_first = self.token(0);
        let marks_mark = self.stack.len();
        while self.peek() == TokenKind::At && matches!(self.text_at(1), b"single" | b"override_syntax") {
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
                Statements::Members => self.member(),
                _ => self.statement(mode == Statements::Block),
            };
            if statement != 0 {
                self.stack.push(statement);
            }
            if self.recovery_pending {
                let skipped = self.recover();
                if skipped != 0 {
                    self.stack.push(skipped);
                }
            }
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

    /// One statement; `value_allowed` lets an expression without `;` end a block as its value. A scope line below
    /// the file's start, which N0001 already reports, is a `ScopeLine` here and reported no further.
    fn statement(&mut self, value_allowed: bool) -> u32 {
        let first = self.token(0);
        match self.peek() {
            TokenKind::Scope if self.scope_line_reported && self.kind_at(1) == TokenKind::Identifier => {
                self.scope_line(false)
            }
            TokenKind::At | TokenKind::Hash => {
                let annotations = self.annotations();
                let item = self.statement(value_allowed);
                self.node(NodeKind::Annotated, first, [annotations, item])
            }
            TokenKind::Pub | TokenKind::Const | TokenKind::Let => self.declaration(),
            TokenKind::Return => {
                self.advance();
                let value = if self.statement_ends() { 0 } else { self.chain(NORMAL) };
                self.semicolon_expect();
                self.node(NodeKind::Return, first, [value, 0])
            }
            TokenKind::Break | TokenKind::Continue => {
                let kind = if self.peek() == TokenKind::Break { NodeKind::Break } else { NodeKind::Continue };
                self.advance();
                let label = if self.name_at(0) { self.leaf(NodeKind::Identifier) } else { 0 };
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
                let expression = self.chain(NORMAL);
                if expression == 0 {
                    self.expected("an expression to defer");
                }
                self.semicolon_expect();
                self.node(NodeKind::Defer, first, [arguments, expression])
            }
            TokenKind::Semicolon => {
                self.expected("a statement");
                self.leaf(NodeKind::Error)
            }
            _ => {
                let expression = self.chain(NORMAL);
                if expression == 0 {
                    self.expected("a statement");
                    // A reserved word standing as a name, `limit = 3;`, takes the rest of its line with it.
                    self.recovery_pending = self.peek().is_keyword() && self.kind_at(1) == TokenKind::Symbol;
                    return 0;
                }
                let semicolon = self.peek() == TokenKind::Semicolon;
                // A label after the clause, `loop limit none :outer {`, is one error, its line skipped with it.
                let slots = self.tree.data[expression as usize];
                if self.tree.kinds[expression as usize] == NodeKind::Loop
                    && self.tree.extra[slots[1] as usize - 1] == 0
                    && !self.statement_ends()
                    && !self.newline_before(0)
                {
                    self.recovery_pending = true;
                }
                let value = value_allowed && self.peek() == TokenKind::BraceClose;
                if semicolon || !(self.tree.ends_in_block(NodeIndex(expression)) || value) {
                    self.semicolon_expect();
                }
                self.node(NodeKind::ExpressionStatement, first, [expression, 0])
            }
        }
    }

    fn statement_ends(&self) -> bool {
        matches!(self.peek(), TokenKind::Semicolon | TokenKind::BraceClose | TokenKind::Eof)
    }

    /// `pub const name: T := value requires ... else { ... };`, R-027: name, type, value, requires and `else` block.
    fn declaration(&mut self) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        self.eat(TokenKind::Pub);
        if !self.eat(TokenKind::Const) && !self.eat(TokenKind::Let) {
            self.expected("`const` or `let`");
        }
        self.eat(TokenKind::Mut);
        let name = self.operand(RESTRICTED);
        if name == 0 {
            self.expected("a name");
        }
        self.stack.push(name);
        let declared_type = if self.eat(TokenKind::Colon) { self.type_expect() } else { 0 };
        self.stack.push(declared_type);
        let value = if self.eat(TokenKind::ColonEqual) || self.symbol_eat(b"=") { self.value_expect() } else { 0 };
        self.stack.push(value);
        let requires = if self.peek() == TokenKind::Requires { self.requires() } else { 0 };
        self.stack.push(requires);
        let otherwise = if self.eat(TokenKind::Else) { self.block_expect() } else { 0 };
        self.stack.push(otherwise);
        self.semicolon_expect();
        self.list_node(NodeKind::Declaration, first, mark)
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
            return self.block();
        }
        self.expected("`{`");
        0
    }

    /// A struct, union or enum member: a declaration, or `name: T = value;`, with its marks and tags.
    fn member(&mut self) -> u32 {
        let first = self.token(0);
        match self.peek() {
            TokenKind::At | TokenKind::Hash => {
                let annotations = self.annotations();
                let item = self.member();
                self.node(NodeKind::Annotated, first, [annotations, item])
            }
            TokenKind::Pub | TokenKind::Const | TokenKind::Let => self.declaration(),
            _ => {
                let mark = self.stack.len();
                let name = self.operand(RESTRICTED);
                if name == 0 {
                    self.expected("a field");
                    self.recovery_pending = true;
                    return 0;
                }
                self.stack.push(name);
                let field_type = if self.eat(TokenKind::Colon) { self.type_expect() } else { 0 };
                self.stack.push(field_type);
                let value = if self.symbol_eat(b"=") { self.value_expect() } else { 0 };
                self.stack.push(value);
                self.semicolon_expect();
                self.list_node(NodeKind::Field, first, mark)
            }
        }
    }

    /// Marks and tags, `@name(arguments)` and `#Name.{ ... }`, R-073.
    fn annotations(&mut self) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        while matches!(self.peek(), TokenKind::At | TokenKind::Hash) {
            let kind = if self.peek() == TokenKind::At { NodeKind::Mark } else { NodeKind::Tag };
            let annotation_first = self.advance();
            let operand = self.operand(RESTRICTED);
            if operand == 0 {
                self.expected("a mark or tag name");
            }
            let annotation = self.node(kind, annotation_first, [operand, 0]);
            self.stack.push(annotation);
        }
        self.list_node(NodeKind::Annotations, first, mark)
    }

    /// `requires condition`, or `requires T: Interface`.
    fn requires(&mut self) -> u32 {
        let first = self.advance();
        let condition = self.chain(RESTRICTED);
        if condition == 0 {
            self.expected("a condition");
        }
        let condition = if condition != 0 && self.eat(TokenKind::Colon) {
            let interface = self.chain(RESTRICTED);
            if interface == 0 {
                self.expected("an interface");
            }
            let condition_first = self.first_token(condition);
            self.node(NodeKind::Named, condition_first, [condition, interface])
        } else {
            condition
        };
        self.node(NodeKind::Requires, first, [condition, 0])
    }

    /// `limit depth N`, `limit iterations N` or `limit none`: words, each a name before an operand, then operands.
    fn limit(&mut self) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        loop {
            if self.name_at(0) && self.adjacent_operand_starts(1, RESTRICTED) {
                let word = self.leaf(NodeKind::Word);
                self.stack.push(word);
                continue;
            }
            let operand = self.chain(RESTRICTED);
            if operand == 0 {
                self.expected("a bound");
                break;
            }
            self.stack.push(operand);
            if !(self.name_at(0) && self.adjacent_operand_starts(1, RESTRICTED)) {
                break;
            }
        }
        self.list_node(NodeKind::Limit, first, mark)
    }

    // Expressions.

    /// An operator chain, flat: operands and the operators between them, R-269, fixity by spacing, R-257. One
    /// operand alone is returned as itself.
    fn chain(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        loop {
            while self.peek() == TokenKind::Not
                || (self.peek() == TokenKind::Symbol && !self.spaced_right(0) && self.operator_allowed(context))
            {
                // Touching on both sides makes it infix, R-257, and an infix operator here has no left operand.
                if self.peek() == TokenKind::Symbol && !self.spaced_left(0) {
                    self.expected("an operand");
                }
                let operator = self.operator(Fixity::Prefix);
                self.stack.push(operator);
            }
            if self.peek() == TokenKind::Symbol && self.spaced_right(0) && self.operator_allowed(context) {
                let operator = self.operator(Fixity::Nullary);
                self.stack.push(operator);
            } else if self.operand_starts(0, context) {
                let operand = self.operand(context);
                if operand == 0 {
                    break;
                }
                self.stack.push(operand);
            } else {
                if self.stack.len() > mark {
                    self.expected("an operand");
                }
                break;
            }
            while self.peek() == TokenKind::Symbol
                && !self.spaced_left(0)
                && self.spaced_right(0)
                && self.operator_allowed(context)
            {
                let operator = self.operator(Fixity::Postfix);
                self.stack.push(operator);
            }
            let infix = match self.peek() {
                TokenKind::And => !context.and_ends,
                TokenKind::Or | TokenKind::Is => true,
                TokenKind::In => !context.in_ends,
                TokenKind::Symbol => self.spaced_left(0) == self.spaced_right(0) && self.operator_allowed(context),
                _ => false,
            };
            if !infix {
                break;
            }
            let operator = self.operator(Fixity::Infix);
            self.stack.push(operator);
        }
        match self.stack.len() - mark {
            0 => 0,
            1 if self.tree.kinds.get(self.stack[mark] as usize) != Some(&NodeKind::Operator) => {
                self.stack.pop().unwrap_or(0)
            }
            _ => self.list_node(NodeKind::Chain, first, mark),
        }
    }

    /// A lone `=` ends a type or a default, so `x: T = v` keeps its `=`.
    fn operator_allowed(&self, context: Context) -> bool {
        !(context.equal_ends && self.text_at(0) == b"=")
    }

    fn operator(&mut self, fixity: Fixity) -> u32 {
        let first = self.advance();
        self.node(NodeKind::Operator, first, [fixity as u32, 0])
    }

    /// A name, which no reserved word of R-122 is.
    fn name_at(&self, offset: usize) -> bool {
        self.kind_at(offset) == TokenKind::Identifier
    }

    /// The token at `offset` is spaced from the one before and starts an operand, or a `{` where blocks may stand.
    fn adjacent_operand_starts(&self, offset: usize, context: Context) -> bool {
        if self.adjacent(offset) {
            return false;
        }
        match self.kind_at(offset) {
            TokenKind::Symbol => !self.spaced_right(offset),
            TokenKind::BraceOpen => !context.block_ends,
            _ => self.operand_starts(offset, context),
        }
    }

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
            | TokenKind::BracketOpen
            | TokenKind::At
            | TokenKind::Hash
            | TokenKind::Dollar
            | TokenKind::Mut
            | TokenKind::Fn
            | TokenKind::Struct
            | TokenKind::Union
            | TokenKind::Enum
            | TokenKind::Distinct
            | TokenKind::Scope
            | TokenKind::Switch
            | TokenKind::Loop
            | TokenKind::Block
            | TokenKind::Quote
            | TokenKind::Asm
            | TokenKind::If
            | TokenKind::For
            | TokenKind::While
            | TokenKind::Unroll
            | TokenKind::Tail
            | TokenKind::With
            | TokenKind::Not
            | TokenKind::Invalid
            | TokenKind::InvalidUtf8
            | TokenKind::TooLarge => true,
            TokenKind::Dot => {
                let next = self.kind_at(offset + 1);
                next == TokenKind::BraceOpen || next == TokenKind::Identifier || next.is_keyword()
            }
            TokenKind::BraceOpen => !context.block_ends,
            TokenKind::Symbol => !self.spaced_right(offset),
            _ => false,
        }
    }

    /// An operand: a primary and what follows it touching, members, calls, indexes and literals. A primary that holds
    /// others is one level of nesting and each suffix one more, R-378's bound; past it the operand is `too_deep`.
    fn operand(&mut self, context: Context) -> u32 {
        let start =
            OperandStart { nodes: self.tree.kinds.len(), extra: self.tree.extra.len(), position: self.position };
        let depth = self.depth;
        let primary = self.primary(context);
        let node = if primary == 0 || self.limit_reached { primary } else { self.suffixes(primary) };
        self.depth = depth;
        if self.limit_reached { self.too_deep(start) } else { node }
    }

    /// Whether a suffix touches the operand before it: `.`, `(`, `[`, or a postfix operator a `.` continues.
    fn suffix_starts(&self) -> bool {
        match self.peek() {
            TokenKind::Dot | TokenKind::ParenOpen | TokenKind::BracketOpen => self.adjacent(0),
            TokenKind::Symbol => self.adjacent(0) && self.kind_at(1) == TokenKind::Dot && self.adjacent(1),
            _ => false,
        }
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
                        let items = self.list(NodeKind::ItemList, TokenKind::BraceClose, Item::Element).0;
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
                        self.advance();
                        node = self.node(NodeKind::Member, first, [node, 0]);
                    }
                    _ => {
                        self.advance();
                        self.expected("a field name");
                        node = self.node(NodeKind::Member, first, [node, 0]);
                    }
                },
                TokenKind::ParenOpen => {
                    let arguments = self.list(NodeKind::ArgumentList, TokenKind::ParenClose, Item::Argument).0;
                    node = self.node(NodeKind::Call, first, [node, arguments]);
                }
                TokenKind::BracketOpen => {
                    let arguments = self.list(NodeKind::ArgumentList, TokenKind::BracketClose, Item::Argument).0;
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

    fn primary(&mut self, context: Context) -> u32 {
        let first = self.token(0);
        match self.peek() {
            // A leading word, R-270: a name where an operand starts that a spaced operand, a `{` or `limit` follows.
            TokenKind::Identifier
                if context.leading_words
                    && (self.adjacent_operand_starts(1, context) || self.kind_at(1) == TokenKind::Limit) =>
            {
                self.nested(Self::form)
            }
            TokenKind::Identifier => self.leaf(NodeKind::Identifier),
            TokenKind::Number => self.leaf(NodeKind::Number),
            TokenKind::String | TokenKind::StringUnterminated => self.leaf(NodeKind::String),
            TokenKind::PrefixedString | TokenKind::PrefixedStringUnterminated => self.leaf(NodeKind::PrefixedString),
            TokenKind::Character | TokenKind::CharacterUnterminated => self.leaf(NodeKind::Character),
            TokenKind::True | TokenKind::False => self.leaf(NodeKind::Boolean),
            TokenKind::Invalid | TokenKind::InvalidUtf8 | TokenKind::TooLarge => self.leaf(NodeKind::Error),
            TokenKind::Dot if self.kind_at(1) == TokenKind::BraceOpen => self.nested(|parser| {
                parser.advance();
                let items = parser.list(NodeKind::ItemList, TokenKind::BraceClose, Item::Element).0;
                parser.node(NodeKind::Literal, first, [0, items])
            }),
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
            TokenKind::BracketOpen => self.nested(|parser| {
                let captures = parser.list(NodeKind::CaptureList, TokenKind::BracketClose, Item::Capture).0;
                let block = parser.block_expect();
                parser.node(NodeKind::CaptureBlock, first, [captures, block])
            }),
            TokenKind::BraceOpen => self.nested(Self::block),
            TokenKind::At | TokenKind::Hash => self.nested(|parser| {
                let annotations = parser.annotations();
                let item = parser.operand(context);
                if item == 0 {
                    parser.expected("what the mark annotates");
                }
                parser.node(NodeKind::Annotated, first, [annotations, item])
            }),
            TokenKind::Dollar => self.nested(|parser| {
                parser.advance();
                let inner = parser.primary(RESTRICTED);
                if inner == 0 {
                    parser.expected("an operand after `$`");
                }
                parser.node(NodeKind::CompileTime, first, [inner, 0])
            }),
            TokenKind::Mut => self.nested(|parser| {
                parser.advance();
                let inner = parser.operand(context);
                if inner == 0 {
                    parser.expected("an operand after `mut`");
                }
                parser.node(NodeKind::Mut, first, [inner, 0])
            }),
            TokenKind::Fn => self.nested(|parser| parser.function(context)),
            TokenKind::Struct | TokenKind::Union | TokenKind::Enum => self.nested(Self::aggregate),
            TokenKind::Distinct => self.nested(Self::distinct),
            TokenKind::Scope => self.nested(Self::scope_value),
            TokenKind::Switch => self.nested(Self::switch),
            TokenKind::Loop => self.nested(Self::loop_parse),
            TokenKind::Block => self.nested(|parser| {
                parser.advance();
                let label = parser.label();
                let block = parser.block_expect();
                parser.node(NodeKind::LabeledBlock, first, [label, block])
            }),
            TokenKind::Quote => self.nested(|parser| {
                parser.advance();
                let block = parser.block_expect();
                parser.node(NodeKind::Quote, first, [block, 0])
            }),
            TokenKind::Asm => self.nested(Self::asm),
            TokenKind::If
            | TokenKind::For
            | TokenKind::While
            | TokenKind::Unroll
            | TokenKind::Tail
            | TokenKind::With => self.nested(Self::form),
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
                _ if kind.is_keyword() && !matches!(kind, TokenKind::True | TokenKind::False) => other = true,
                _ => return false,
            }
            count += 1;
            position += 1;
        }
        (hole && other) || (count == 1 && symbols == 1)
    }

    fn operator_name(&mut self) -> u32 {
        let first = self.advance();
        let mut depth: u32 = 0;
        loop {
            match self.peek() {
                TokenKind::Eof => break,
                TokenKind::ParenClose if depth == 0 => {
                    self.advance();
                    break;
                }
                TokenKind::BraceOpen | TokenKind::BracketOpen => depth += 1,
                TokenKind::BraceClose | TokenKind::BracketClose => depth = depth.saturating_sub(1),
                _ => {}
            }
            self.advance();
        }
        self.node(NodeKind::OperatorName, first, [0, 0])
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
                Item::Argument => self.chain(NORMAL),
                Item::Element => self.element(),
                Item::Parameter => self.parameter(),
                Item::Capture if matches!(self.peek(), TokenKind::Identifier | TokenKind::Mut) => {
                    self.operand(RESTRICTED)
                }
                Item::Capture => 0,
                Item::AsmOperand => self.asm_operand(),
            };
            if node != 0 {
                self.stack.push(node);
            } else if self.peek() == TokenKind::Comma {
                self.expected(match item {
                    Item::Argument | Item::Element => "an expression",
                    Item::Parameter => "a parameter",
                    Item::Capture => "a capture",
                    Item::AsmOperand => "an operand",
                });
            }
            if self.eat(TokenKind::Comma) {
                commas += 1;
                continue;
            }
            if self.eat(close) {
                break;
            }
            self.expected(&format!("`,` or {closer}"));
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

    /// An element of a tuple or literal, `name: T` naming it.
    fn element(&mut self) -> u32 {
        let value = self.chain(NORMAL);
        if value == 0 {
            self.expected("an expression");
            return 0;
        }
        if !self.eat(TokenKind::Colon) {
            return value;
        }
        let element_type = self.type_expect();
        let first = self.first_token(value);
        self.node(NodeKind::Named, first, [value, element_type])
    }

    /// `@mark $name: T = default`.
    fn parameter(&mut self) -> u32 {
        let first = self.token(0);
        if matches!(self.peek(), TokenKind::At | TokenKind::Hash) {
            let annotations = self.annotations();
            let item = self.parameter();
            return self.node(NodeKind::Annotated, first, [annotations, item]);
        }
        let mark = self.stack.len();
        let name = self.operand(RESTRICTED);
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
        if matches!(self.peek(), TokenKind::Identifier | TokenKind::In) && self.name_at(1) {
            self.advance();
        }
        let name = self.operand(RESTRICTED);
        if name == 0 {
            self.expected("an operand");
            return 0;
        }
        self.stack.push(name);
        let operand_type = if self.eat(TokenKind::Colon) { self.type_expect() } else { 0 };
        self.stack.push(operand_type);
        let value = if self.symbol_eat(b"=") { self.value_expect() } else { 0 };
        self.stack.push(value);
        self.list_node(NodeKind::AsmOperand, first, mark)
    }

    /// `{ statements }`.
    fn block(&mut self) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        self.statements(Statements::Block);
        self.close_expect(TokenKind::BraceClose, "`}`");
        self.list_node(NodeKind::Block, first, mark)
    }

    /// `fn[captures](parameters) -> result requires ... limit ... body`, R-050; a body without braces is an
    /// expression, and only a function with no result or clause takes one.
    fn function(&mut self, context: Context) -> u32 {
        let first = self.advance();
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
        let result = if self.symbol_eat(b"->") {
            let result = self.chain(RESULT);
            if result == 0 {
                self.expected("a result type");
            }
            if result != 0 && self.eat(TokenKind::Colon) {
                let result_type = self.chain(RESULT);
                if result_type == 0 {
                    self.expected("a result type");
                }
                let result_first = self.first_token(result);
                self.node(NodeKind::Named, result_first, [result, result_type])
            } else {
                result
            }
        } else {
            0
        };
        self.stack.push(result);
        // R-067 puts `limit` after `requires`, so a `requires` after a `limit` ends the clauses and is unexpected.
        let (mut requires, mut limit) = (0, 0);
        loop {
            match self.peek() {
                TokenKind::Requires if requires == 0 && limit == 0 => requires = self.requires(),
                TokenKind::Limit if limit == 0 => limit = self.limit(),
                _ => break,
            }
        }
        self.stack.push(requires);
        self.stack.push(limit);
        let bare = result == 0 && requires == 0 && limit == 0;
        let body = if self.peek() == TokenKind::BraceOpen {
            self.block()
        } else if bare && self.operand_starts(0, context) && self.peek() != TokenKind::BraceOpen {
            self.chain(context)
        } else {
            0
        };
        self.stack.push(body);
        self.list_node(NodeKind::Function, first, mark)
    }

    /// `struct(parameters) { members } requires ...`, and `union` and `enum` with a head type, `enum u8 { ... }`.
    fn aggregate(&mut self) -> u32 {
        let kind = match self.peek() {
            TokenKind::Struct => NodeKind::Struct,
            TokenKind::Union => NodeKind::Union,
            _ => NodeKind::Enum,
        };
        let first = self.advance();
        let mark = self.stack.len();
        let parameters = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            self.list(NodeKind::ParameterList, TokenKind::ParenClose, Item::Parameter).0
        } else {
            0
        };
        self.stack.push(parameters);
        let head = if self.peek() != TokenKind::BraceOpen && self.operand_starts(0, RESTRICTED) {
            self.chain(RESTRICTED)
        } else {
            0
        };
        self.stack.push(head);
        let members = if self.peek() == TokenKind::BraceOpen {
            let members_first = self.advance();
            let members_mark = self.stack.len();
            self.statements(Statements::Members);
            self.close_expect(TokenKind::BraceClose, "`}`");
            self.list_node(NodeKind::Members, members_first, members_mark)
        } else {
            self.expected("`{`");
            0
        };
        self.stack.push(members);
        let requires = if self.peek() == TokenKind::Requires { self.requires() } else { 0 };
        self.stack.push(requires);
        self.list_node(kind, first, mark)
    }

    /// `distinct(parameters) T requires ...`.
    fn distinct(&mut self) -> u32 {
        let first = self.advance();
        let mark = self.stack.len();
        let parameters = if self.peek() == TokenKind::ParenOpen && self.adjacent(0) {
            self.list(NodeKind::ParameterList, TokenKind::ParenClose, Item::Parameter).0
        } else {
            0
        };
        self.stack.push(parameters);
        let base = self.type_expect();
        self.stack.push(base);
        let requires = if self.peek() == TokenKind::Requires { self.requires() } else { 0 };
        self.stack.push(requires);
        self.list_node(NodeKind::Distinct, first, mark)
    }

    /// `scope { ... }` or `scope "path"(arguments)`, R-238.
    fn scope_value(&mut self) -> u32 {
        let first = self.advance();
        match self.peek() {
            TokenKind::BraceOpen => {
                let block = self.block();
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
            _ => {
                self.expected("`{` or a path");
                self.node(NodeKind::ScopeImport, first, [0, 0])
            }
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
            let pattern = self.chain(RESTRICTED);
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
                let condition = if self.peek() == TokenKind::Let { self.let_operand(GUARD) } else { self.chain(GUARD) };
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

    /// `let pattern := value` where a form or guard takes an operand.
    fn let_operand(&mut self, context: Context) -> u32 {
        let first = self.advance();
        let pattern = self.operand(RESTRICTED);
        if pattern == 0 {
            self.expected("a pattern");
        }
        if !self.eat(TokenKind::ColonEqual) {
            self.expected("`:=`");
        }
        let value = self.chain(context);
        if value == 0 {
            self.expected("a value");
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

    /// A form from its leading word, R-270: words, operands and blocks. A form operand ends at a `{`, at `in` and at a
    /// name, which is then a word; after a block only a word on the `}`'s line goes on, and only a reserved word
    /// opens a nested form once the form has an operand, so `else if` nests and `unroll for` is one skeleton.
    fn form(&mut self) -> u32 {
        let first = self.token(0);
        let mark = self.stack.len();
        let word = self.word();
        self.stack.push(word);
        let mut previous = Element::Word;
        let mut has_operand = false;
        loop {
            if previous == Element::Block && (self.newline_before(0) || !self.word_at(previous, has_operand)) {
                break;
            }
            let kind = self.peek();
            if kind == TokenKind::BraceOpen {
                let block = self.block();
                self.stack.push(block);
                previous = Element::Block;
                has_operand = true;
                continue;
            }
            if kind == TokenKind::Let {
                let operand = self.let_operand(FORM);
                self.stack.push(operand);
                previous = Element::Operand;
                has_operand = true;
                continue;
            }
            let nested = matches!(
                kind,
                TokenKind::If
                    | TokenKind::For
                    | TokenKind::While
                    | TokenKind::Unroll
                    | TokenKind::Tail
                    | TokenKind::With
                    | TokenKind::Switch
                    | TokenKind::Loop
            );
            if nested && has_operand {
                let operand = self.operand(FORM);
                if operand == 0 {
                    break;
                }
                previous = if self.tree.ends_in_block(NodeIndex(operand)) { Element::Block } else { Element::Operand };
                self.stack.push(operand);
                continue;
            }
            if self.word_at(previous, has_operand) {
                let word = self.word();
                self.stack.push(word);
                previous = Element::Word;
                continue;
            }
            if self.operand_starts(0, FORM) {
                // Operands stand apart, R-270: spacing `a'c'` would make `a` a word, so touching ones are an error.
                if previous == Element::Operand && self.adjacent(0) {
                    self.expected("a space between the form's operands");
                }
                let operand = self.chain(FORM);
                if operand == 0 {
                    break;
                }
                self.stack.push(operand);
                previous = Element::Operand;
                has_operand = true;
                continue;
            }
            break;
        }
        self.list_node(NodeKind::Form, first, mark)
    }

    /// Whether the token here is a word of the form: `in` and `else` always, a reserved form word before the form's
    /// first operand, a name or `limit` after an operand, and else one before a spaced operand or, after a block, a
    /// `{`.
    fn word_at(&self, previous: Element, has_operand: bool) -> bool {
        match self.peek() {
            TokenKind::In | TokenKind::Else => true,
            TokenKind::If
            | TokenKind::For
            | TokenKind::While
            | TokenKind::Unroll
            | TokenKind::Tail
            | TokenKind::With => !has_operand,
            TokenKind::Identifier | TokenKind::Limit => match previous {
                Element::Operand => true,
                Element::Word => self.adjacent_operand_starts(1, FORM),
                Element::Block => self.adjacent_operand_starts(1, FORM) || self.kind_at(1) == TokenKind::BraceOpen,
            },
            _ => false,
        }
    }

    /// A form's word with its label, `for:outer`.
    fn word(&mut self) -> u32 {
        let first = self.advance();
        let label = self.label();
        self.node(NodeKind::Word, first, [label, 0])
    }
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

    /// The statements of `body` after a scope line, each as `sexp`, and the diagnostics' codes.
    fn statements(body: &str) -> (Vec<String>, Vec<Code>) {
        let source = format!("scope main;\n{body}");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let statements = tree.children(SyntaxTree::ROOT).skip(1).map(|node| sexp(&tree, source.as_bytes(), node));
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
        assert_eq!(expression("()"), "(tuple)");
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
            "(expression_statement (form word:while identifier:running word:limit word:iterations number:8 (block)))"
        );
        assert_eq!(
            statement("retry limit iterations 3 { send(); }"),
            "(expression_statement (form word:retry word:limit word:iterations number:3 (block (expression_statement \
             (call identifier:send (argument_list))))))"
        );
        assert_eq!(
            statement("while x > 0 limit iterations 8 { }"),
            "(expression_statement (form word:while (chain identifier:x infix:> number:0) word:limit \
             word:iterations number:8 (block)))"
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
    fn after_a_block_only_a_word_on_its_line_goes_on() {
        for body in ["if a { b }\nc = 1;", "if a { b } c = 1;"] {
            let (statements, codes) = statements(body);
            assert!(codes.is_empty(), "{body:?}: {codes:?}");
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
            statement("const S := struct(T: type) { @implicit a: T = 1; b; } requires a > 0;"),
            "(declaration identifier:S (struct (parameter_list (parameter identifier:T identifier:type)) (members \
             (annotated (annotations (mark identifier:implicit)) (field identifier:a identifier:T number:1)) (field \
             identifier:b)) (requires (chain identifier:a infix:> number:0))))"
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
    fn missing_semicolon_suggests_one_and_parses_on() {
        let body = "let a := 1\nlet b := 2;";
        let (statements, codes) = statements(body);
        assert_eq!(codes, [Code::UnexpectedToken]);
        assert_eq!(statements, ["(declaration identifier:a number:1)", "(declaration identifier:b number:2)"]);
        let source = format!("scope main;\n{body}");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let edit = tree.diagnostics.first().and_then(|diagnostic| diagnostic.edits.first());
        assert_eq!(edit.map(|edit| (edit.span.start, edit.text.as_str())), Some((22, ";")));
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
            "mut" => ("mut ", "x", ""),
            ".b" => ("", "a", ".b"),
            "()" => ("", "f", "()"),
            _ => panic!("no shape {shape}"),
        };
        let body = format!("{}{inner}{}", open.repeat(levels), close.repeat(levels));
        if shape == "{" || shape == "[" {
            format!("scope main;\n{body}\n")
        } else {
            format!("scope main;\nconst v := {body};\n")
        }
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
    fn nesting_past_the_limit_keeps_the_statements_after_it() {
        let deep = nested_source("f(", NESTING_MAX as usize + 1);
        let source = format!("{deep}const after := 1;\n");
        let tree = parse(source.as_bytes(), FileId(0), "main");
        let last = tree.child_last(SyntaxTree::ROOT).map(|node| sexp(&tree, source.as_bytes(), node));
        assert_eq!(last.as_deref(), Some("(declaration identifier:after number:1)"));
        assert_eq!(tree.kinds.iter().filter(|&&kind| kind == NodeKind::Error).count(), 1);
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
        assert_eq!(expression("{ a }-b"), "(chain (block (expression_statement identifier:a)) infix:- identifier:b)");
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
        assert!(statements("switch x { case _ {} }\nloop { }\nblock { }\n[a] { }\n").1.is_empty());
        assert!(statements("const f := fn() { 1 };").1.is_empty(), "a block's last expression is its value");
        assert_eq!(statements(";").1, [Code::UnexpectedToken]);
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
