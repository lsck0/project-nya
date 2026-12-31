//! Bytes to tokens to the syntax tree, the first stage of the compiler. It never fails: what does not parse is an error
//! node with a diagnostic, and the tokens' bytes give the file back.
//!
//! 1. `lex` cuts the file into `Tokens`, trivia included; `token_scan` reads one.
//! 2. `parse` turns them into a `SyntaxTree`, by the steps of `tree_build`:
//!    1. `Parser::scope_line_check` finds a missing or misplaced scope line in the tokens.
//!    2. `Parser::lex_errors_report` reports the tokens the lexer could not read.
//!    3. `Parser::file_read` reads the tree top down: `statements_read`, `statement_read`, then `expression_read`,
//!       whose operands `operand_read` reads.
//!    4. `Parser::named_items_filter` keeps the field names that `pattern_names_check` has to judge.
//! 3. `pattern_names_check` judges, over the whole file, the names its patterns give to fields.
//!
//! COMPILER_SPEC, Pipeline and data structures, has the layout of the arrays.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::ops::Range;

use harness::log::Level;
use harness::meter::{Owner, owner_enter};

use crate::diagnostic::{Applicability, Code, Diagnostic, Edit, FileId, Span};

/// One token per 2.5 bytes of source, measured, the arrays' starting capacity. A short text, one declaration, may be
/// denser by as many as `TOKENS_SPARE`.
const BYTES_PER_TOKEN_NUMERATOR: usize = 2;
const BYTES_PER_TOKEN_DENOMINATOR: usize = 5;
const TOKENS_SPARE: usize = 32;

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
            pub const ALL: &[Self] = &[$(Self::$plain,)* $(Self::$keyword,)*];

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
                if word.len() > KEYWORD_LENGTH_MAX {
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

    fn opens_bracket(self) -> bool {
        matches!(self, Self::ParenOpen | Self::BracketOpen | Self::BraceOpen)
    }

    fn closes_bracket(self) -> bool {
        matches!(self, Self::ParenClose | Self::BracketClose | Self::BraceClose)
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
    pub joined: JoinedText,
}

/// A text whose names have padding, `size\   _x`, R-122, without it: `size_x`. Empty for a text without one, which then
/// costs one look at a length for each text that is read.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct JoinedText {
    text: Vec<u8>,
    paddings: Vec<Padding>,
    has_paddings: bool,
}

/// One padding, by where it ends, and how many bytes it and those before it take.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Padding {
    end: u32,
    removed: u32,
}
const _: () = assert!(size_of::<Padding>() == 8);

impl JoinedText {
    pub fn is_empty(&self) -> bool {
        !self.has_paddings
    }

    pub fn text(&self) -> &[u8] {
        &self.text
    }

    fn clear(&mut self) {
        self.text.clear();
        self.paddings.clear();
        self.has_paddings = false;
    }

    /// Where a place of the written text, in no padding, stands in the joined one.
    fn position(&self, written: u32) -> usize {
        let known = self.paddings.partition_point(|padding| padding.end <= written);
        let removed = known.checked_sub(1).map_or(0, |last| self.paddings[last].removed);
        (written - removed) as usize
    }

    #[cold]
    fn between(&self, written: Range<u32>) -> &[u8] {
        self.text.get(self.position(written.start)..self.position(written.end)).unwrap_or_default()
    }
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

    /// What the token says: its bytes, and for a padded name the name, R-122.
    pub fn text<'source>(&'source self, index: TokenIndex, source: &'source [u8]) -> &'source [u8] {
        self.text_between(self.range(index), source)
    }

    /// The text between two tokens' ends, its names without their padding.
    pub fn text_between<'source>(&'source self, written: Range<u32>, source: &'source [u8]) -> &'source [u8] {
        if self.joined.is_empty() {
            return source.get(written.start as usize..written.end as usize).unwrap_or_default();
        }
        self.joined.between(written)
    }

    /// Reads the paddings of the names again after the tokens and their text were put together.
    #[cold]
    pub(crate) fn names_join(&mut self, source: &[u8]) {
        let mut joined = std::mem::take(&mut self.joined);
        joined.clear();
        let mut removed = 0;
        for name in (0..self.count()).map(TokenIndex).filter(|&index| self.kind(index) == TokenKind::Identifier) {
            let mut follows_padding = false;
            for position in self.range(name) {
                let is_padding = !is_identifier_continue(source[position as usize]);
                if follows_padding && !is_padding {
                    joined.paddings.push(Padding { end: position, removed });
                }
                removed += u32::from(is_padding);
                follows_padding = is_padding;
            }
        }
        joined.has_paddings = !joined.paddings.is_empty();
        joined.text.reserve(source.len());
        let mut copied = Padding { end: 0, removed: 0 };
        for &padding in &joined.paddings {
            let start = padding.end - (padding.removed - copied.removed);
            joined.text.extend_from_slice(&source[copied.end as usize..start as usize]);
            copied = padding;
        }
        joined.text.extend_from_slice(&source[copied.end as usize..]);
        self.joined = joined;
    }

    /// The token's bytes, the padding of a name among them.
    pub fn written<'source>(&self, index: TokenIndex, source: &'source [u8]) -> &'source [u8] {
        let range = self.range(index);
        source.get(range.start as usize..range.end as usize).unwrap_or_default()
    }

    /// The first token at or after `from` that is not trivia; `Eof` ends every file, so one exists.
    pub fn significant(&self, from: TokenIndex) -> TokenIndex {
        let found = self.kinds.iter().skip(from.0 as usize).position(|kind| !kind.is_trivia());
        found.map_or(TokenIndex(self.count().saturating_sub(1)), |offset| TokenIndex(from.0 + offset as u32))
    }

    /// One item per token, `Eof` included, for `-compiler_dump tokens`.
    pub fn items<'source>(&'source self, source: &'source [u8]) -> impl Iterator<Item = TokenItem<'source>> {
        let tokens = self;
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
pub(crate) fn tokens_scan(source: &[u8]) -> Tokens {
    let mut tokens = Tokens::default();
    tokens_scan_into(source, &mut tokens);
    tokens
}

/// `tokens_scan` into arrays that the caller keeps for the next text, whose tokens they replace.
pub(crate) fn tokens_scan_into(source: &[u8], tokens: &mut Tokens) {
    tokens.kinds.clear();
    tokens.starts.clear();
    tokens.joined.clear();
    if source.len() > SOURCE_LENGTH_MAX {
        tokens.kinds.extend([TokenKind::TooLarge, TokenKind::Eof]);
        tokens.starts.extend([0, u32::MAX]);
        return;
    }
    let capacity = source.len() * BYTES_PER_TOKEN_NUMERATOR / BYTES_PER_TOKEN_DENOMINATOR + TOKENS_SPARE;
    tokens.kinds.reserve(capacity);
    tokens.starts.reserve(capacity);
    let mut position = 0;
    while position < source.len() {
        tokens.starts.push(position as u32);
        let token = token_scan(source, position, tokens);
        tokens.kinds.push(token.kind);
        position = token.end;
    }
    tokens.kinds.push(TokenKind::Eof);
    tokens.starts.push(source.len() as u32);
    if tokens.joined.has_paddings {
        tokens.names_join(source);
    }
}

/// A token as the lexer reads it, from its start to the byte `end`.
pub(crate) struct ScannedToken {
    pub kind: TokenKind,
    pub end: usize,
}

impl ScannedToken {
    fn new(kind: TokenKind, end: usize) -> Self {
        Self { kind, end }
    }
}

pub(crate) fn is_identifier_start(byte: u8) -> bool {
    byte.is_ascii_alphabetic() || byte == b'_'
}

/// Which bytes go on with a name, looked up since the scan of every word asks for each of its bytes.
const IDENTIFIER_BYTES: [bool; 256] = {
    let mut bytes = [false; 256];
    let mut byte = 0u8;
    while byte.is_ascii() {
        bytes[byte as usize] = byte.is_ascii_alphanumeric() || byte == b'_';
        byte += 1;
    }
    bytes
};

pub(crate) const fn is_identifier_continue(byte: u8) -> bool {
    IDENTIFIER_BYTES[byte as usize]
}

/// The symbol characters of R-257, whose runs are operator tokens.
pub(crate) fn is_symbol(byte: u8) -> bool {
    matches!(byte, b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>' | b'=' | b'!' | b'?' | b'&' | b'|' | b'^' | b'~')
}

pub(crate) fn is_whitespace(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r')
}

/// The end of the run from `position` whose bytes `continues` accepts.
pub(crate) fn run_end(source: &[u8], position: usize, continues: impl Fn(u8) -> bool) -> usize {
    source[position..].iter().position(|&byte| !continues(byte)).map_or(source.len(), |offset| position + offset)
}

/// The token starting at `position`, the last start of `tokens`, which holds the tokens lexed so far.
fn token_scan(source: &[u8], position: usize, tokens: &mut Tokens) -> ScannedToken {
    let byte = source[position];
    let next = source.get(position + 1).copied();
    let single = |kind: TokenKind| ScannedToken::new(kind, position + 1);
    match byte {
        b' ' | b'\t' | b'\n' | b'\r' => {
            ScannedToken::new(TokenKind::Whitespace, run_end(source, position, is_whitespace))
        }
        b'/' if next == Some(b'/') => comment_scan(source, position),
        b'a'..=b'z' | b'A'..=b'Z' | b'_' => word_scan(source, position),
        b'0'..=b'9' => ScannedToken::new(TokenKind::Number, number_end(source, position, &tokens.kinds)),
        b'"' => string_scan(source, position + 1, TokenKind::String, TokenKind::StringUnterminated, true),
        b'\'' => character_scan(source, position),
        b'(' => single(TokenKind::ParenOpen),
        b')' => single(TokenKind::ParenClose),
        b'[' => single(TokenKind::BracketOpen),
        b']' => single(TokenKind::BracketClose),
        b'{' => single(TokenKind::BraceOpen),
        b'}' => single(TokenKind::BraceClose),
        b',' => single(TokenKind::Comma),
        b';' => single(TokenKind::Semicolon),
        b'@' => single(TokenKind::At),
        b'#' => single(TokenKind::Hash),
        b'$' => single(TokenKind::Dollar),
        b':' if next == Some(b'=') => ScannedToken::new(TokenKind::ColonEqual, position + 2),
        b':' => {
            let end = symbol_end(source, position + 1, false);
            let is_alone = end == position + 1;
            ScannedToken::new(if is_alone { TokenKind::Colon } else { TokenKind::Symbol }, end)
        }
        b'.' if next == Some(b'.') => ScannedToken::new(TokenKind::Symbol, symbol_end(source, position + 2, true)),
        b'.' => single(TokenKind::Dot),
        _ if is_symbol(byte) => ScannedToken::new(TokenKind::Symbol, symbol_end(source, position, false)),
        b'\\' => backslash_scan(source, tokens),
        0x80.. => non_ascii_scan(source, position),
        _ => single(TokenKind::Invalid),
    }
}

/// `//` to the line's end, the newline left to whitespace: `///` documents the declaration below, `//!` the file.
fn comment_scan(source: &[u8], position: usize) -> ScannedToken {
    let end = run_end(source, position, |byte| byte != b'\n');
    let kind = match source.get(position + 2) {
        Some(b'/') => TokenKind::DocComment,
        Some(b'!') => TokenKind::FileComment,
        _ => TokenKind::Comment,
    };
    ScannedToken::new(kind, end)
}

/// An identifier, a reserved word, or a prefixed literal `name"text"`, R-195, when a `"` touches a name.
fn word_scan(source: &[u8], position: usize) -> ScannedToken {
    let end = run_end(source, position, is_identifier_continue);
    if let Some(keyword) = TokenKind::keyword(&source[position..end]) {
        return ScannedToken::new(keyword, end);
    }
    if source.get(end) == Some(&b'"') {
        return string_scan(source, end + 1, TokenKind::PrefixedString, TokenKind::PrefixedStringUnterminated, false);
    }
    ScannedToken::new(TokenKind::Identifier, end)
}

/// The `\` that the last start stands at. Behind a word it is padding, so the word's token is read again as a name with
/// it: a word without padding, which nearly every one is, is not asked for it.
#[cold]
fn backslash_scan(source: &[u8], tokens: &mut Tokens) -> ScannedToken {
    let position = tokens.starts.last().map_or(0, |&start| start as usize);
    let word = tokens.kinds.pop_if(|kind| *kind == TokenKind::Identifier || kind.is_keyword());
    if word.is_none() {
        return ScannedToken::new(TokenKind::Invalid, position + 1);
    }
    tokens.starts.pop();
    let name = tokens.starts.last().map_or(0, |&start| start as usize);
    padded_name_scan(source, name, &mut tokens.joined)
}

/// A name with padding, R-122, or one `Invalid` token over all that was to be one, so that a slip in it is one error.
fn padded_name_scan(source: &[u8], position: usize, joined: &mut JoinedText) -> ScannedToken {
    let mut end = padded_name_end(source, position);
    let is_wrong = source.get(end) == Some(&b'\\');
    while source.get(end) == Some(&b'\\') {
        let after = run_end(source, end + 1, |byte| matches!(byte, b' ' | b'\t'));
        let part_end = run_end(source, after, is_identifier_continue);
        // Blanks that no part of a name follows are whitespace, which the formatter may write otherwise.
        end = if part_end == after { end + 1 } else { part_end };
    }
    if is_wrong {
        return ScannedToken::new(TokenKind::Invalid, end);
    }
    if source.get(end) == Some(&b'"') || hides_keyword(&source[position..end]) {
        return ScannedToken::new(TokenKind::Invalid, end);
    }
    joined.has_paddings = true;
    ScannedToken::new(TokenKind::Identifier, end)
}

/// A name's bytes without its padding, R-122, for a text that has no tokens at hand.
pub fn name_joined(written: &[u8]) -> Cow<'_, [u8]> {
    if !written.contains(&b'\\') {
        return Cow::Borrowed(written);
    }
    let mut joined = Vec::with_capacity(written.len());
    let mut position = 0;
    while position < written.len() {
        let is_padding = written[position] == b'\\' && joined.last().is_some_and(|&byte| is_identifier_continue(byte));
        if is_padding {
            position = run_end(written, position + 1, |byte| byte == b' ');
        } else {
            joined.push(written[position]);
            position += 1;
        }
    }
    Cow::Owned(joined)
}

/// Whether a text may hold a padded name. The `\` are counted and not searched, so that it is vector code.
pub(crate) fn may_hold_padding(source: &[u8]) -> bool {
    source.iter().filter(|&&byte| byte == b'\\').count() > 0
        && source.windows(3).any(|bytes| is_identifier_continue(bytes[0]) && &bytes[1..] == b"\\ ")
}

/// Where the name from `position` ends, R-122: its first part, then a `\`, spaces and a further part, as often as the
/// name has them. A `\` that pads nothing ends it.
pub(crate) fn padded_name_end(source: &[u8], position: usize) -> usize {
    let mut end = run_end(source, position, is_identifier_continue);
    while source.get(end) == Some(&b'\\') {
        let after = run_end(source, end + 1, |byte| byte == b' ');
        let part_end = run_end(source, after, is_identifier_continue);
        if after == end + 1 || part_end == after {
            break;
        }
        end = part_end;
    }
    end
}

/// Where a name that may still be written ends, from the cursor at `position` in it, R-122. Behind a `\` that no
/// further part follows it ends at the cursor, else with that `\`; a reserved word is no part of it.
pub(crate) fn written_name_end(source: &[u8], position: usize, is_in_padding: bool) -> usize {
    let rest_end = |start: usize| {
        let part = run_end(source, start, |byte| byte == b' ');
        let end = run_end(source, part, is_identifier_continue);
        (end > part && TokenKind::keyword(&source[part..end]).is_none()).then_some(end)
    };
    let mut end = run_end(source, position, is_identifier_continue);
    if end == position && is_in_padding {
        end = rest_end(position).unwrap_or(position);
    }
    while source.get(end) == Some(&b'\\') && end > 0 && is_identifier_continue(source[end - 1]) {
        let Some(part_end) = rest_end(end + 1) else { return end + 1 };
        end = part_end;
    }
    end
}

/// The longest word `TokenKind::keyword` packs into its `u64`.
const KEYWORD_LENGTH_MAX: usize = size_of::<u64>();

/// Whether a name is a reserved word once its padding is taken out.
fn hides_keyword(written: &[u8]) -> bool {
    let mut word = [0; KEYWORD_LENGTH_MAX + 1];
    let mut length = 0;
    for &byte in written.iter().filter(|&&byte| is_identifier_continue(byte)).take(word.len()) {
        word[length] = byte;
        length += 1;
    }
    TokenKind::keyword(&word[..length]).is_some()
}

/// R-262's one wide token: digits, letters and `_`, one `.` before a digit or, in a `0x` token, before hexadecimal
/// digits ending in `p` as `0x1.FFFFFEp127` needs, and a sign right after the exponent letter. After a member `.`, a
/// `.` touching its left operand, only decimal digits lex, so `pair.1.2` and `pair. 1.2` are two fields.
fn number_end(source: &[u8], position: usize, previous: &[TokenKind]) -> usize {
    let significant = previous.iter().rposition(|kind| !kind.is_trivia()).map_or(0, |last| last + 1);
    let is_member = match &previous[..significant] {
        [.., before, TokenKind::Dot] => !before.is_trivia(),
        _ => false,
    };
    if is_member {
        return run_end(source, position, |byte| byte.is_ascii_digit());
    }
    let is_hexadecimal = || source[position] == b'0' && matches!(source.get(position + 1), Some(b'x' | b'X'));
    let mut has_dot = false;
    let mut end = position + 1;
    loop {
        end = run_end(source, end, |byte| byte.is_ascii_digit() || is_identifier_continue(byte));
        let joins = match source.get(end) {
            Some(b'.') if !has_dot => {
                has_dot = true;
                source.get(end + 1).is_some_and(u8::is_ascii_digit)
                    || is_hexadecimal() && hexadecimal_fraction_follows(source, end + 1)
            }
            Some(b'+' | b'-') => {
                let exponent: &[u8] = if is_hexadecimal() { b"pP" } else { b"eE" };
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

/// Whether hexadecimal digits from `position`, `_` only between two of them, end in the binary exponent `p` or `P`, a
/// hexadecimal float's fraction.
fn hexadecimal_fraction_follows(source: &[u8], position: usize) -> bool {
    let end = run_end(source, position, |byte| byte.is_ascii_hexdigit() || byte == b'_');
    let groups_filled = source[position..end].split(|&byte| byte == b'_').all(|group| !group.is_empty());
    groups_filled && matches!(source.get(end), Some(b'p' | b'P'))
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
    let after_zero = text.strip_prefix(b"0").unwrap_or_default();
    let opens_with_zero = after_zero.iter().find(|&&byte| byte != b'_').is_some_and(|byte| byte.is_ascii_digit());
    if radix == 10 && opens_with_zero {
        return Some(NumberFault::LeadingZero);
    }
    number_parts_check(text, prefix, radix).err()
}

/// Reads the digits from `start`, then the fraction and the exponent their radix takes, to the token's end.
fn number_parts_check(text: &[u8], start: usize, radix: u32) -> Result<(), NumberFault> {
    let mut end = digits_end(text, start, radix)?;
    let has_fraction = matches!(radix, 10 | 16) && text.get(end) == Some(&b'.');
    if has_fraction {
        end = digits_end(text, end + 1, radix)?;
    }
    let Some(&letter) = text.get(end) else {
        return if has_fraction && radix == 16 { Err(NumberFault::ExponentMissing) } else { Ok(()) };
    };
    let opens_exponent = match letter {
        b'e' | b'E' => radix == 10,
        b'p' | b'P' => radix == 16,
        _ => false,
    };
    if !opens_exponent {
        return Err(NumberFault::WrongByte(end as u32));
    }
    let has_sign = matches!(text.get(end + 1), Some(b'+' | b'-'));
    let exponent_end = digits_end(text, end + 1 + usize::from(has_sign), 10)?;
    if exponent_end < text.len() { Err(NumberFault::WrongByte(exponent_end as u32)) } else { Ok(()) }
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
        Some(&byte) if byte == b'_' || end == start => Err(NumberFault::WrongByte(end as u32)),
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
    if number_fault(number.as_bytes()).is_some() {
        return None;
    }
    let is_scalar = suffix
        .strip_prefix(['u', 's', 'f'])
        .is_some_and(|bits| !bits.is_empty() && bits.bytes().all(|byte| byte.is_ascii_digit()));
    let is_name = suffix.starts_with(|first: char| first.is_ascii_alphabetic()) && stem_is_identifier(suffix);
    let (radix, _) = number_radix(number.as_bytes());
    (is_name && (radix == 10 || is_scalar)).then(|| format!("{suffix}.({number})"))
}

/// What the byte at `offset` of a number is wrong in: its exponent, a decimal integer in either base, or its base.
fn wrong_byte_describe(text: &str, offset: usize) -> String {
    let (before, rest) = text.split_at_checked(offset).unwrap_or((text, ""));
    let byte = rest.chars().next().unwrap_or(' ');
    if byte == '_' {
        return "`_` stands only between two digits".to_owned();
    }
    let (radix, _) = number_radix(text.as_bytes());
    let base = match radix {
        16 if !before.contains(['p', 'P']) => "hexadecimal",
        8 => "octal",
        2 => "binary",
        _ => "decimal",
    };
    format!("`{byte}` is no {base} digit")
}

/// A malformed number as its diagnostic names it.
struct MalformedNumber {
    file: FileId,
    start: u32,
    end: u32,
    place: NumberPlace,
    /// Its text, a `.` that misses its digit given a `0`, so an edit always writes a literal or a conversion of one.
    text: String,
    /// Whether the edit that completes the number is certain.
    completes: Applicability,
}

impl MalformedNumber {
    fn dot_leads(&self) -> bool {
        matches!(self.place, NumberPlace::Operand { dot_leads: true, .. })
    }

    fn dot_trails(&self) -> bool {
        matches!(self.place, NumberPlace::Operand { dot_trails: true, .. })
    }

    /// The error at the number's first wrong byte, or at the `.` that misses a digit, with its fix.
    fn diagnostic(&self) -> Diagnostic {
        let fault = match number_fault(self.text.as_bytes()) {
            Some(fault) if !self.dot_leads() => fault,
            fault => return self.dot_error(fault),
        };
        match fault {
            NumberFault::LeadingZero => self.leading_zero_error(),
            NumberFault::ExponentMissing => self.exponent_missing_error(),
            NumberFault::DigitMissing => self.digit_missing_error(),
            NumberFault::WrongByte(offset) => self.wrong_byte_error(offset),
        }
    }

    /// `.5` and `5.`; `fault` is what else is wrong with the number once its `0` stands.
    fn dot_error(&self, fault: Option<NumberFault>) -> Diagnostic {
        let dot = if self.dot_leads() { self.start } else { self.end - 1 };
        let message = "a float has a digit on both sides of its `.`";
        let diagnostic = self.error(message, dot..dot + 1, "a digit is missing beside this");
        match fault {
            None => {
                let missing = if self.dot_leads() { self.start } else { self.end };
                diagnostic.with_help("write the `0`").with_edit(self.completes, self.span(missing..missing), "0")
            }
            Some(NumberFault::WrongByte(offset)) => self.suffix_convert(diagnostic, offset),
            Some(_) => diagnostic,
        }
    }

    /// `0755`.
    fn leading_zero_error(&self) -> Diagnostic {
        let message = "a decimal literal starts with no `0`; `0o` starts an octal one";
        let mut diagnostic = self.error(message, self.start..self.start + 1, "a leading `0`");
        // The author may have meant either base, so each reading is a fix of its own and none is certain.
        if let Some(decimal) = self.decimal_reading() {
            let help = format!("write the decimal `{decimal}`");
            diagnostic = diagnostic.with_help(help).with_edit(Applicability::Suggested, self.whole_span(), decimal);
        }
        if let Some(octal) = self.octal_reading() {
            let help = format!("write the octal `{octal}`");
            diagnostic = diagnostic.with_help(help).with_edit(Applicability::Suggested, self.whole_span(), octal);
        }
        diagnostic
    }

    /// The decimal without its leading zeros. `00x10` without them is the hexadecimal `0x10`, so it has none.
    fn decimal_reading(&self) -> Option<String> {
        let decimal = leading_zeros_strip(&self.text);
        let (radix, _) = number_radix(decimal.as_bytes());
        (radix == 10 && number_fault(decimal.as_bytes()).is_none()).then_some(decimal)
    }

    /// The octal of the same digits, where each is one. A tuple's field is a decimal integer, so it has none.
    fn octal_reading(&self) -> Option<String> {
        let octal = format!("0o{}", leading_zeros_strip(&self.text));
        let is_field = matches!(self.place, NumberPlace::Member);
        (!is_field && number_fault(octal.as_bytes()).is_none()).then_some(octal)
    }

    /// `0x1.8`.
    fn exponent_missing_error(&self) -> Diagnostic {
        let message = "a hexadecimal float ends in its binary exponent, `p` and a decimal integer";
        let exponent = if self.dot_trails() { "0p0" } else { "p0" };
        self.error(message, self.start..self.end, "no `p` exponent")
            .with_help(format!("append `{exponent}`"))
            .with_edit(self.completes, self.span(self.end..self.end), exponent)
    }

    /// `0x` and `1e+`.
    fn digit_missing_error(&self) -> Diagnostic {
        let (_, prefix) = number_radix(self.text.as_bytes());
        let message = if prefix == self.text.len() {
            format!("`{}` has no digits after its prefix", self.text)
        } else {
            "this number ends where a digit must follow".to_owned()
        };
        self.error(&message, self.start..self.end, "no digit at its end")
    }

    /// `0b12`, `1__0` and `12km`.
    fn wrong_byte_error(&self, offset: u32) -> Diagnostic {
        let message = wrong_byte_describe(&self.text, offset as usize);
        let at = self.start + offset;
        let is_suffix = suffix_fix(&self.text, offset).is_some();
        let label = if is_suffix { "a number takes no suffix" } else { "the first wrong byte" };
        self.suffix_convert(self.error(&message, at..at + 1, label), offset)
    }

    /// The diagnostic with the edit that writes the suffix at `offset` as a conversion, if one stands there.
    fn suffix_convert(&self, diagnostic: Diagnostic, offset: u32) -> Diagnostic {
        let Some(conversion) = suffix_fix(&self.text, offset) else { return diagnostic };
        let help = format!("convert the number, `{conversion}`");
        diagnostic.with_help(help).with_edit(Applicability::Suggested, self.whole_span(), conversion)
    }

    fn error(&self, message: &str, at: Range<u32>, label: &str) -> Diagnostic {
        Diagnostic::error(Code::LiteralInvalid, message).with_primary(self.span(at), label)
    }

    fn span(&self, range: Range<u32>) -> Span {
        Span::new(self.file, range.start, range.end)
    }

    fn whole_span(&self) -> Span {
        self.span(self.start..self.end)
    }
}

/// A string from just past its opening `"`: `escapes` lets `\` take the next byte, R-106; a prefixed literal's raw
/// text has `\"` as its one escape, R-195. Invalid UTF-8 inside stays in the token, for the checker to report.
pub(crate) fn string_scan(
    source: &[u8],
    mut position: usize,
    terminated: TokenKind,
    unterminated: TokenKind,
    escapes: bool,
) -> ScannedToken {
    while let Some(&byte) = source.get(position) {
        match byte {
            b'"' => return ScannedToken::new(terminated, position + 1),
            b'\\' if escapes || source.get(position + 1) == Some(&b'"') => position += 2,
            _ => position += 1,
        }
    }
    ScannedToken::new(unterminated, source.len())
}

/// `'c'`, R-100: to the closing `'`, `\` taking the next byte; a line's end first leaves it unterminated.
pub(crate) fn character_scan(source: &[u8], mut position: usize) -> ScannedToken {
    position += 1;
    while let Some(&byte) = source.get(position) {
        match byte {
            b'\'' => return ScannedToken::new(TokenKind::Character, position + 1),
            b'\n' => return ScannedToken::new(TokenKind::CharacterUnterminated, position),
            b'\\' if source.get(position + 1).is_some_and(|&escaped| escaped != b'\n') => position += 2,
            _ => position += 1,
        }
    }
    ScannedToken::new(TokenKind::CharacterUnterminated, source.len())
}

/// A run of symbol characters from `position`, never across `//`, a `$` joining between two of them, `<$>`, R-192;
/// `dots` lets `.` join, after a leading `..`.
fn symbol_end(source: &[u8], mut position: usize, dots: bool) -> usize {
    while let Some(&byte) = source.get(position) {
        let joins = match byte {
            b'/' => source.get(position + 1) != Some(&b'/'),
            b'.' => dots,
            b'$' => !dots && stands_between_symbols(source, position),
            _ => is_symbol(byte),
        };
        if !joins {
            break;
        }
        position += 1;
    }
    position
}

/// Whether symbol characters stand on both sides of the byte at `position`, the next one opening no comment.
fn stands_between_symbols(source: &[u8], position: usize) -> bool {
    let after = &source[position + 1..];
    is_symbol(source[position - 1]) && after.first().is_some_and(|&next| is_symbol(next)) && !after.starts_with(b"//")
}

/// A non-ASCII character outside a literal or comment, one `Invalid` token, since identifiers are ASCII; a byte that
/// starts no UTF-8 sequence is one `InvalidUtf8` token.
fn non_ascii_scan(source: &[u8], position: usize) -> ScannedToken {
    let length = match source[position] {
        0xC2..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF4 => 4,
        _ => return ScannedToken::new(TokenKind::InvalidUtf8, position + 1),
    };
    let sequence = source.get(position..position + length).map(std::str::from_utf8);
    if !matches!(sequence, Some(Ok(_))) {
        return ScannedToken::new(TokenKind::InvalidUtf8, position + 1);
    }
    ScannedToken::new(TokenKind::Invalid, position + length)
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
    let after_name = tokens.significant(TokenIndex(name.0 + 1));
    let has_name = tokens.kind(name) == TokenKind::Identifier;
    if tokens.kind(first) == TokenKind::Scope {
        let goes_on =
            matches!(tokens.kind(after_name), TokenKind::Semicolon | TokenKind::ParenOpen | TokenKind::Requires);
        if goes_on && (has_name || tokens.kind(name).is_keyword()) {
            return None;
        }
        if has_name {
            return Some(scope_line_unended(tokens, source, file, ScopeLineStart { first, name, after_name }));
        }
    }
    let documentation = declaration_documentation(tokens, first);
    // Where the line belongs: above the declaration's documentation.
    let place = tokens.range(documentation.unwrap_or(first)).start;
    Some(match scope_line_misplaced(tokens, source, first) {
        Some(misplaced) => scope_line_move(tokens, file, first, place, &misplaced),
        None => scope_line_insert(tokens, source, file, stem, first, place),
    })
}

/// `scope name` at the file's start and the token after it.
struct ScopeLineStart {
    first: TokenIndex,
    name: TokenIndex,
    after_name: TokenIndex,
}

/// N0001 with its message alone.
fn scope_line_error() -> Diagnostic {
    Diagnostic::error(Code::MissingScopeLine, "missing scope line")
}

/// N0001 for `scope name` without its `;`.
fn scope_line_unended(tokens: &Tokens, source: &[u8], file: FileId, line: ScopeLineStart) -> Diagnostic {
    let end = tokens.range(line.name).end;
    let after = tokens.kind(line.after_name);
    let line_ends =
        after == TokenKind::Eof || source[end as usize..tokens.range(line.after_name).start as usize].contains(&b'\n');
    let diagnostic = scope_line_error()
        .with_primary(Span::new(file, tokens.range(line.first).start, end), "the scope line ends with `;`");
    if !line_ends && !after.starts_declaration() {
        return diagnostic.with_help("name the scope with one identifier, then `;`");
    }
    let applicability = if line_ends { Applicability::Certain } else { Applicability::Suggested };
    diagnostic.with_help("end the scope line with `;`").with_edit(applicability, Span::new(file, end, end), ";")
}

/// N0001 for a scope line that stands below the token `first`, moved up to the byte `place`.
fn scope_line_move(
    tokens: &Tokens,
    file: FileId,
    first: TokenIndex,
    place: u32,
    misplaced: &ScopeLineMisplaced,
) -> Diagnostic {
    let range = tokens.range(first);
    let removed = Span::new(file, misplaced.removed.start as u32, misplaced.removed.end as u32);
    scope_line_error()
        .with_primary(Span::new(file, range.start, range.end), "the scope line comes before this")
        .with_secondary(Span::new(file, misplaced.start, misplaced.end), "it stands here")
        .with_note("every file's first line that is not a comment states its scope")
        .with_help("move the scope line up")
        .with_edit(Applicability::Certain, Span::new(file, place, place), format!("{}\n", misplaced.line))
        .with_edit(Applicability::Certain, removed, "")
}

/// N0001 for a file without a scope line, `scope <stem>;` inserted at the byte `place`.
fn scope_line_insert(
    tokens: &Tokens,
    source: &[u8],
    file: FileId,
    stem: &str,
    first: TokenIndex,
    place: u32,
) -> Diagnostic {
    // A `scope name` that no move could take may still read as a misplaced scope line, so inserting is no certain fix.
    let scope_name_follows = (first.0 + 1..tokens.count()).any(|index| {
        tokens.kind(TokenIndex(index)) == TokenKind::Scope
            && tokens.kind(tokens.significant(TokenIndex(index + 1))) == TokenKind::Identifier
    });
    let is_certain = stem_is_identifier(stem) && !scope_name_follows;
    let range = tokens.range(first);
    let mut line = format!("scope {stem};\n");
    if place < range.end {
        line.push('\n');
    } else if source.last().is_some_and(|&byte| byte != b'\n') {
        line.insert(0, '\n');
    }
    let label = if tokens.kind(first) == TokenKind::Eof {
        format!("the file needs `scope {stem};` as its first line that is not a comment")
    } else {
        format!("`scope {stem};` comes before this")
    };
    scope_line_error()
        .with_primary(Span::new(file, range.start, range.end), label)
        .with_note("every file's first line that is not a comment states its scope, named as the file")
        .with_help("insert the scope line")
        .with_edit(
            if is_certain { Applicability::Certain } else { Applicability::Suggested },
            Span::new(file, place, place),
            line,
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
    let scope = scope_statement_find(tokens, first)?;
    let semicolon = statement_semicolon(tokens, scope)?;
    let last = scope_marks_end(tokens, source, semicolon);
    let text = tokens.range(scope).start as usize..tokens.range(last).end as usize;
    let line_start = source[..text.start].iter().rposition(|&byte| byte == b'\n').map_or(0, |newline| newline + 1);
    let line_end =
        source[text.end..].iter().position(|&byte| byte == b'\n').map_or(source.len(), |offset| text.end + offset + 1);
    let is_blank = |bytes: &[u8]| bytes.iter().all(|&byte| is_whitespace(byte));
    let stands_alone = is_blank(&source[line_start..text.start]) && is_blank(&source[text.end..line_end]);
    let line = std::str::from_utf8(&source[text.clone()]).ok()?.to_owned();
    let removed = if stands_alone { line_start..line_end } else { text.clone() };
    Some(ScopeLineMisplaced { line, start: text.start as u32, end: text.end as u32, removed })
}

fn significant_after(tokens: &Tokens, index: TokenIndex) -> TokenIndex {
    tokens.significant(TokenIndex(index.0 + 1))
}

/// The first `scope name` after `first` that stands where a statement starts.
fn scope_statement_find(tokens: &Tokens, first: TokenIndex) -> Option<TokenIndex> {
    let mut before_previous = TokenIndex(0);
    let mut previous = first;
    let mut token = significant_after(tokens, first);
    loop {
        let statement_starts = match tokens.kind(previous) {
            TokenKind::Semicolon | TokenKind::BraceOpen | TokenKind::BraceClose => true,
            // After a mark, `@single`.
            TokenKind::Identifier => tokens.kind(before_previous) == TokenKind::At,
            _ => false,
        };
        let next = significant_after(tokens, token);
        let names_scope = tokens.kind(token) == TokenKind::Scope && tokens.kind(next) == TokenKind::Identifier;
        if statement_starts && names_scope {
            return Some(token);
        }
        if tokens.kind(token) == TokenKind::Eof {
            return None;
        }
        before_previous = previous;
        previous = token;
        token = next;
    }
}

/// The `;` outside brackets that ends the statement at `start`.
fn statement_semicolon(tokens: &Tokens, start: TokenIndex) -> Option<TokenIndex> {
    let mut index = significant_after(tokens, start);
    let mut depth = 0u32;
    loop {
        match tokens.kind(index) {
            TokenKind::Eof => return None,
            TokenKind::Semicolon if depth == 0 => return Some(index),
            kind if kind.opens_bracket() => depth += 1,
            kind if kind.closes_bracket() => depth = depth.checked_sub(1)?,
            _ => {}
        }
        index = significant_after(tokens, index);
    }
}

/// The last token of the marks a scope line takes after its `semicolon`, or that `;`.
fn scope_marks_end(tokens: &Tokens, source: &[u8], semicolon: TokenIndex) -> TokenIndex {
    let mut last = semicolon;
    loop {
        let at = significant_after(tokens, last);
        let name = significant_after(tokens, at);
        if tokens.kind(at) != TokenKind::At || !is_scope_mark(tokens.text(name, source)) {
            return last;
        }
        last = name;
    }
}

/// The marks that stand after a scope line, R-238, R-073.
fn is_scope_mark(name: &[u8]) -> bool {
    matches!(name, b"single" | b"override_syntax")
}

/// Whether a file stem can be a scope's name: an identifier and no keyword.
pub(crate) fn stem_is_identifier(stem: &str) -> bool {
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
            pub const ALL: &[Self] = &[$(Self::$kind,)*];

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
    // `{ statements }`, or the one statement that stands for them behind the `:` of a `case`, R-046, or a form, R-270.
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
    // `case pattern, pattern if guard: body;`: the patterns, the guard, the body, a `Block`.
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
    // `name @ pattern`, R-212: the name of the whole value, the pattern.
    WholePattern = "whole_pattern" Pair,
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
    /// The items `pattern_names_check` judges, in the order they end: every `field = name`, `field as name` and
    /// `name @ pattern` of a pattern, and every `field as name` and `name @ pattern` of a literal. An `Unresolved` one is
    /// an `x = x`, which `nya format` shortens where it cannot match a constant, and nothing judges it.
    pub named_items: Vec<NamedItem>,
}

/// Where a `field = name`, `field as name` or `name @ pattern` stands. `Tested` is the pattern after an `is`, which binds
/// nothing and else is a `Pattern`.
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
    Tested,
    /// A `const` pattern, which binds every name in it.
    Constant,
}

impl ItemPlace {
    fn matches_constants(self) -> bool {
        matches!(self, Self::Pattern | Self::Tested)
    }
}

/// A `field = name`, `field as name` or `name @ pattern` with its place.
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

    /// The node's child slots as they are stored, 0 for an absent child: a pair's in its data, a range's in `extra`.
    pub(crate) fn slot_words(&self, node: NodeIndex) -> &[u32] {
        let Some(data) = self.data.get(node.0 as usize) else { return &[] };
        match self.kind(node).shape() {
            Shape::Leaf => &[],
            Shape::Pair => data,
            Shape::Range => self.extra.get(data[0] as usize..data[1] as usize).unwrap_or_default(),
        }
    }

    /// The node's child slots, absent ones as `None`, in source order.
    pub fn slots(&self, node: NodeIndex) -> impl DoubleEndedIterator<Item = Option<NodeIndex>> + '_ {
        self.slot_words(node).iter().map(|&word| (word != 0).then_some(NodeIndex(word)))
    }

    /// The child at slot `slot`, if present.
    pub fn slot(&self, node: NodeIndex, slot: usize) -> Option<NodeIndex> {
        self.slot_word(node, slot).filter(|&word| word != 0).map(NodeIndex)
    }

    /// The word at slot `slot`, 0 for an absent child, `None` past the node's last slot.
    fn slot_word(&self, node: NodeIndex, slot: usize) -> Option<u32> {
        self.slot_words(node).get(slot).copied()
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
    pub(crate) fn field_named(&self, node: NodeIndex, source: &[u8]) -> Option<FieldName> {
        if self.kind(node) != NodeKind::Chain || self.slot_word(node, 3).is_some() {
            return None;
        }
        let field = self.slot(node, 0)?;
        let operator = self.slot(node, 1)?;
        let name = self.slot(node, 2)?;
        let is_named = self.kind(field) == NodeKind::Identifier
            && self.kind(name) == NodeKind::Identifier
            && self.tokens.text(self.main_token(operator), source) == b"=";
        is_named.then_some(FieldName { field, name })
    }

    pub fn has_errors(&self) -> bool {
        self.diagnostics.iter().any(|diagnostic| diagnostic.severity == crate::diagnostic::Severity::Error)
    }

    /// Whether a statement of this expression needs no `;`, since it ends in a block, R-027.
    pub fn ends_in_block(&self, node: NodeIndex) -> bool {
        let mut last = node;
        loop {
            match self.kind(last) {
                NodeKind::Block
                | NodeKind::CaptureBlock
                | NodeKind::Switch
                | NodeKind::Loop
                | NodeKind::LabeledBlock
                | NodeKind::Asm => return true,
                NodeKind::Form | NodeKind::Annotated | NodeKind::ExpressionStatement => {
                    let Some(child) = self.child_last(last) else { return false };
                    last = child;
                }
                _ => return false,
            }
        }
    }

    /// Whether the node is the block that one statement without braces stands for, R-046, R-270.
    pub fn is_short_body(&self, node: NodeIndex) -> bool {
        self.kind(node) == NodeKind::Block && self.tokens.kind(self.main_token(node)) != TokenKind::BraceOpen
    }

    /// Whether the one statement of a short body is of a kind that leaves, R-270: a jump, or a call or a macro's name,
    /// of which the checker knows whether it returns.
    fn may_leave(&self, body: NodeIndex) -> bool {
        let Some(statement) = self.child_last(body) else { return true };
        let kind = self.kind(statement);
        if matches!(kind, NodeKind::Return | NodeKind::Break | NodeKind::Continue) {
            return true;
        }
        let expression = self.slot(statement, 0).filter(|_| kind == NodeKind::ExpressionStatement);
        expression.is_some_and(|expression| matches!(self.kind(expression), NodeKind::Call | NodeKind::Identifier))
    }

    /// Walks the tree from the root, handing `own` each run of tokens a node owns, in source order, and checks the
    /// structure on the way: each child after its earlier siblings and within its parent, stored before it, never
    /// the root nor covering `Eof`, and every node reached once. Siblings span disjoint tokens in order inside their
    /// parent, so no node is reached twice and the walk takes one step per node at any depth, its stack on the heap.
    /// `format::print` reprints the source through it.
    pub fn spans_walk(&self, mut own: impl FnMut(Range<u32>)) -> Result<(), String> {
        self.root_check()?;
        let mut open = vec![OpenNode { node: 0, slot: 0, cursor: 0 }];
        let mut reached: u32 = 1;
        while let Some(parent) = open.last_mut() {
            let Some(child) = self.child_next(parent) else {
                own(parent.cursor..self.last_token[parent.node as usize] + 1);
                open.pop();
                continue;
            };
            self.child_check(parent, child)?;
            let first = self.main_token[child as usize];
            own(parent.cursor..first);
            parent.cursor = self.last_token[child as usize] + 1;
            open.push(OpenNode { node: child, slot: 0, cursor: first });
            reached += 1;
        }
        if reached != self.count() {
            return Err(format!("{reached} of {} nodes are reached from the root", self.count()));
        }
        Ok(())
    }

    /// The arrays agree and the root spans every token.
    fn root_check(&self) -> Result<(), String> {
        let count = self.kinds.len();
        let arrays = [self.main_token.len(), self.last_token.len(), self.data.len()];
        if count == 0 || arrays.iter().any(|&length| length != count) {
            return Err("the node arrays differ in length or hold no root".to_owned());
        }
        if self.main_token[0] != 0 || self.last_token[0] != self.eof() || !self.range_valid(Self::ROOT) {
            return Err("the root does not span every token".to_owned());
        }
        Ok(())
    }

    fn eof(&self) -> u32 {
        self.tokens.count().saturating_sub(1)
    }

    /// The next present child of a node being walked, its slot passed.
    fn child_next(&self, parent: &mut OpenNode) -> Option<u32> {
        while let Some(word) = self.slot_word(NodeIndex(parent.node), parent.slot) {
            parent.slot += 1;
            if word != 0 {
                return Some(word);
            }
        }
        None
    }

    /// The child is stored before its parent and spans tokens after its earlier siblings and within it.
    fn child_check(&self, parent: &OpenNode, child: u32) -> Result<(), String> {
        let is_stored_before = child < self.count() && (parent.node == 0 || child < parent.node);
        if !is_stored_before || !self.range_valid(NodeIndex(child)) {
            return Err(self.child_broken(parent, child, 0, 0));
        }
        let first = self.main_token[child as usize];
        let last = self.last_token[child as usize];
        let parent_last = self.last_token[parent.node as usize];
        if first < parent.cursor || last > parent_last || first > last || last == self.eof() {
            return Err(self.child_broken(parent, child, first, last));
        }
        Ok(())
    }

    #[cold]
    fn child_broken(&self, parent: &OpenNode, child: u32, first: u32, last: u32) -> String {
        format!(
            "node {child} ({}) at tokens {first}..={last} breaks the tree under node {} ({})",
            self.kind(NodeIndex(child)).name(),
            parent.node,
            self.kind(NodeIndex(parent.node)).name()
        )
    }

    /// One item per node but the root, in source order with its depth, for `-compiler_dump syntax`.
    pub fn items<'source>(&'source self, source: &'source [u8]) -> Vec<NodeItem<'source>> {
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

/// A node `spans_walk` is inside of.
struct OpenNode {
    node: u32,
    /// The next slot to visit.
    slot: usize,
    /// The first token after the last child visited.
    cursor: u32,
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
    let _owner = owner_enter(Owner::Syntax);
    let bytes = source.len() as u64;
    let _span = harness::probe!("parse", bytes);
    let tokens = lex(source);
    let tree = tree_build(tokens, source, file, Some(stem));
    let nodes = u64::from(tree.count());
    let diagnostics = tree.diagnostics.len() as u64;
    harness::log!(Level::Debug, "parse.file", bytes, nodes);
    harness::counter!("parse.nodes", nodes);
    harness::counter!("parse.diagnostics", diagnostics);
    tree
}

/// Parses the one top level statement `source` is from its first byte to its last, a declaration cut out of a file
/// whose scope line stands elsewhere, as a tree of its own whose root it is; `None` when `source` holds another number
/// of them or a syntax error.
pub fn statement_parse(source: &[u8]) -> Option<SyntaxTree> {
    let _owner = owner_enter(Owner::Syntax);
    let _span = harness::probe!("statement_parse", source.len() as u64);
    let mut tree = tree_build(tokens_scan(source), source, FileId(0), None);
    harness::counter!("parse.nodes", u64::from(tree.count()));
    let is_one = tree.diagnostics.is_empty() && tree.children(SyntaxTree::ROOT).count() == 1;
    is_one.then(|| {
        statement_root_move(&mut tree);
        tree
    })
}

/// Puts a file's one statement into its root's place. Nodes are stored children first, so the statement is the last
/// one and the file's list of it the end of `extra`, and no other node's index changes.
fn statement_root_move(tree: &mut SyntaxTree) {
    let statement = tree.count() - 1;
    let [list, _] = tree.data(SyntaxTree::ROOT);
    let eof = tree.last_token(SyntaxTree::ROOT);
    assert_eq!(tree.extra.get(list as usize..), Some([statement].as_slice()), "the statement is stored last");
    assert_eq!(tree.main_token(NodeIndex(statement)), TokenIndex(0), "the source opens with the statement");
    assert_eq!(tree.last_token(NodeIndex(statement)).0 + 1, eof.0, "the source ends with the statement");
    tree.extra.truncate(list as usize);
    tree.kinds.swap_remove(0);
    tree.main_token.swap_remove(0);
    tree.last_token.swap_remove(0);
    tree.data.swap_remove(0);
    tree.last_token[0] = eof.0;
    tree.named_items.clear();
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

/// The steps behind `parse`, without its probe; a source without a `stem` is no file and has no scope line to miss.
fn tree_build(tokens: Tokens, source: &[u8], file: FileId, stem: Option<&str>) -> SyntaxTree {
    let mut parser = Parser::new(tokens, source, file);
    if let Some(stem) = stem {
        parser.scope_line_check(stem);
    }
    parser.lex_errors_report();
    parser.file_read();
    parser.named_items_filter(0);
    parser.tree_take()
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
enum Standalone {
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
/// `and`; `REQUIRES` and `ALTERNATIVES`, the parentheses in a clause, take the membership test `T: Shape` as an operand,
/// whose `SHAPE` stops at `and` and `or`, R-084. A `name @ pattern` stands in `CASE_PATTERN` and `LET_PATTERN`, and in
/// `FORM`, `FIELD` and `ITEM`, an argument or a tuple's element, which may turn out to be patterns, R-212; in a `FIELD`
/// it is the value after the `=`.
#[derive(Clone, Copy)]
struct Context {
    standalone: Standalone,
    assigns: Assigns,
    in_ends: bool,
    and_ends: bool,
    or_ends: bool,
    bindings: bool,
    memberships: bool,
    whole_patterns: bool,
    /// The expression is a whole statement, so a form that ends in a block ends the statement, R-027.
    statement: bool,
    /// A type here takes its own `requires` and `limit`, as none in a function's result does, R-240.
    clauses: bool,
}

impl Context {
    /// Its value is a type, where a function's type or literal stands.
    fn takes_type(self) -> bool {
        matches!(self.standalone, Standalone::Function | Standalone::FunctionType)
    }

    fn takes_function(self) -> bool {
        self.takes_type() || self.standalone == Standalone::All
    }
}

const OPERAND: Context = Context {
    standalone: Standalone::None,
    assigns: Assigns::Never,
    in_ends: false,
    and_ends: false,
    or_ends: false,
    bindings: false,
    memberships: false,
    whole_patterns: false,
    statement: false,
    clauses: true,
};
const NORMAL: Context = Context { standalone: Standalone::All, ..OPERAND };
const STATEMENT: Context = Context { assigns: Assigns::Statement, statement: true, ..NORMAL };
const ITEM: Context = Context { whole_patterns: true, ..NORMAL };
const FIELD: Context = Context { assigns: Assigns::Field, ..ITEM };
const TYPE: Context = Context { standalone: Standalone::Function, ..OPERAND };
const RESULT: Context = Context { standalone: Standalone::FunctionType, clauses: false, ..OPERAND };
const RESTRICTED: Context = Context { standalone: Standalone::Reserved, ..OPERAND };
const CASE_PATTERN: Context = Context { whole_patterns: true, ..RESTRICTED };
const LET_PATTERN: Context = Context { whole_patterns: true, ..OPERAND };
const FORM: Context = Context { in_ends: true, assigns: Assigns::Form, bindings: true, ..CASE_PATTERN };
const GUARD: Context = Context { and_ends: true, ..RESTRICTED };
const BINDING: Context = Context { in_ends: true, and_ends: true, ..OPERAND };
const REQUIRES: Context = Context { memberships: true, ..OPERAND };
const ALTERNATIVES: Context = Context { memberships: true, ..NORMAL };
const SHAPE: Context = Context { or_ends: true, ..BINDING };

/// An expression being read, its operands and operators on the stack so far.
struct ExpressionRead {
    /// Where its operands and operators start on the stack.
    children_start: usize,
    /// Where the whole chain stands.
    context: Context,
    /// Where the next operand stands: past the first no expression stands whole but after an assignment.
    place: Context,
    /// The count of named items before the pattern after an `is`.
    tested_items: Option<usize>,
    /// The nesting around the chain, which the prefix operators of each operand deepen.
    depth: u32,
}

/// What a bracketed list holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ListItem {
    Argument,
    Parameter,
    Capture,
    TupleElement,
    /// The one expression in parentheses within a clause.
    Alternatives,
    Initializer,
    Index,
    AsmOperand,
}

const BLOCK_TAKES_NO_SEMICOLON: &str = "a statement that ends in a block takes no `;`";

/// What a run of statements is: a file's body, a `scope`'s, a block's, the one statement of a body without braces, whose
/// `;` ends what holds the body, or the members of a struct, union or enum.
#[derive(Clone, Copy, PartialEq, Eq)]
enum StatementsOf {
    File,
    Scope,
    Block,
    Quote,
    ShortBody,
    Members(NodeKind),
}

/// Where an operand began, the node and `extra` lengths and the position, for `nodes_drop_since` to drop what it built.
#[derive(Clone, Copy)]
struct TreePosition {
    nodes: usize,
    extra: usize,
    position: usize,
}

/// The marks and tags before something.
struct Annotations {
    node: u32,
    /// No tag stands among them.
    marks_only: bool,
}

/// The clauses of a function or a type, 0 for one it lacks.
#[derive(Clone, Copy, Default)]
struct Clauses {
    requires: u32,
    limit: u32,
}

/// A bracketed list's node and how many `,` it holds.
struct List {
    node: u32,
    commas: u32,
}

/// What the previous element of a form is, for the word rule of R-270. A `Colon` stands before the one statement that ends
/// the form, its `ShortBody`, behind which only a mistaken `else` goes on.
#[derive(Clone, Copy, PartialEq, Eq)]
enum FormElement {
    Word,
    Operand,
    /// An operand that wants another where it stops, or ends at a token of no kind: a block after it may be that one,
    /// `else x = { 1 }`, and not the form's.
    OperandFailed,
    Block,
    /// A form after a word, `else if`, which takes the rest of this one.
    NestedForm,
    Colon,
    ShortBody,
}

/// A part of a form and what it is.
struct FormPart {
    node: u32,
    element: FormElement,
}

/// A form being read, `if a { } else { }` or one a file declares. It is nested behind a word of another, `else if`. A `:`
/// behind an operand is its own in a statement and a value, never in a pattern or a guard of a `case`; one that is a
/// mistake is mended by braces. `reported` counts the diagnostics before the form, and one led by `if`, `while` or `for`
/// `lacks_body` until one stands, so no `;` ends it.
struct FormRead {
    /// It is a whole statement.
    statement: bool,
    is_nested: bool,
    /// A `for`, whose operand before the `in` is a pattern.
    walks: bool,
    /// Its leading word is a name, a form that a file declares.
    is_declared: bool,
    lacks_body: bool,
    /// One of its operands is an assignment.
    assigns: bool,
    takes_colon: bool,
    colon_is_mistaken: bool,
    reported: usize,
    previous: FormElement,
    /// The count of named items before the last operand.
    operand_items: usize,
}

struct Parser<'source> {
    source: &'source [u8],
    file: FileId,
    /// The token indices of the significant tokens, `Eof` last; `position` indexes it.
    significant: Vec<u32>,
    position: usize,
    tree: SyntaxTree,
    /// Children of the lists being built, each list's from where it started to the top.
    stack: Vec<u32>,
    /// The levels of nesting open, R-378's bound, counted by `nesting_deepen`.
    depth: u32,
    /// `nesting_deepen` met `NESTING_MAX`, and the innermost operand open turns into one `Error` node.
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
    /// How many `quote`s are open, which alone take a `$` label or bound, R-268, R-284.
    quotes_open: u32,
    /// Within a `requires` clause, whose parentheses take a membership test `T: Shape`, R-084.
    in_clause: bool,
    in_short_body: bool,
    in_form_body: bool,
}

impl<'source> Parser<'source> {
    /// A parser before the first of `tokens` that is no trivia, its lists the thread's scratch.
    fn new(tokens: Tokens, source: &'source [u8], file: FileId) -> Self {
        let mut scratch = SCRATCH.with(|cell| cell.take());
        let count = tokens.kinds.len();
        scratch.stack.clear();
        scratch.significant.clear();
        scratch.significant.extend((0..count as u32).filter(|&index| !tokens.kinds[index as usize].is_trivia()));
        let nodes = count * NODES_PER_TOKEN_NUMERATOR / NODES_PER_TOKEN_DENOMINATOR + 1;
        let extra = count * EXTRA_PER_TOKEN_NUMERATOR / EXTRA_PER_TOKEN_DENOMINATOR + 1;
        Self {
            source,
            file,
            significant: scratch.significant,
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
            stack: scratch.stack,
            depth: 0,
            limit_reached: false,
            deep_reported: false,
            diagnosed_at: usize::MAX,
            operand_missing_at: usize::MAX,
            guessed_end: usize::MAX,
            recovery_pending: false,
            scope_line_reported: false,
            in_operator_name: false,
            quotes_open: 0,
            in_clause: false,
            in_short_body: false,
            in_form_body: false,
        }
    }

    /// Reports what the tokens alone say of the scope line: none, or a `///` above it.
    fn scope_line_check(&mut self, stem: &str) {
        if let Some(missing) = scope_line_missing(&self.tree.tokens, self.source, self.file, stem) {
            self.scope_line_reported = true;
            self.tree.diagnostics.push(missing);
            return;
        }
        self.tree.diagnostics.extend(doc_comment_above_scope_line(&self.tree.tokens, self.file));
    }

    /// The finished tree; the thread keeps the scratch.
    fn tree_take(self) -> SyntaxTree {
        SCRATCH.with(|cell| cell.replace(Scratch { significant: self.significant, stack: self.stack }));
        self.tree
    }

    // ---------------------------------------------------------------------------------------------------------- tokens

    fn token_ahead(&self, offset: usize) -> u32 {
        match self.significant.get(self.position + offset) {
            Some(&token) => token,
            // Past the end stands the last token, `Eof`.
            None => self.significant.last().copied().unwrap_or(0),
        }
    }

    fn kind_ahead(&self, offset: usize) -> TokenKind {
        self.tree.tokens.kind(TokenIndex(self.token_ahead(offset)))
    }

    fn kind_here(&self) -> TokenKind {
        self.kind_ahead(0)
    }

    fn text_ahead(&self, offset: usize) -> &[u8] {
        self.tree.tokens.text(TokenIndex(self.token_ahead(offset)), self.source)
    }

    fn is_symbol_ahead(&self, offset: usize, text: &[u8]) -> bool {
        self.kind_ahead(offset) == TokenKind::Symbol && self.text_ahead(offset) == text
    }

    fn token_take(&mut self) -> u32 {
        let token = self.token_ahead(0);
        if self.kind_here() != TokenKind::Eof {
            self.position += 1;
        }
        token
    }

    fn token_take_if(&mut self, kind: TokenKind) -> bool {
        let found = self.kind_here() == kind && kind != TokenKind::Eof;
        if found {
            self.token_take();
        }
        found
    }

    /// The last token consumed.
    fn token_before(&self) -> u32 {
        self.significant.get(self.position.wrapping_sub(1)).copied().unwrap_or(0)
    }

    fn kind_before(&self) -> TokenKind {
        self.tree.tokens.kind(TokenIndex(self.token_before()))
    }

    /// The end of the last token consumed, where what is missing after it goes.
    fn span_after_previous(&self) -> Span {
        let end = self.tree.tokens.range(TokenIndex(self.token_before())).end;
        Span::new(self.file, end, end)
    }

    /// The bytes of the token here.
    fn span_here(&self) -> Span {
        self.token_span(self.token_ahead(0))
    }

    fn token_span(&self, token: u32) -> Span {
        let range = self.tree.tokens.range(TokenIndex(token));
        Span::new(self.file, range.start, range.end)
    }

    /// Whether the token here is a `kind` that touches the one before it, the `(` of `f(`.
    fn is_touching(&self, kind: TokenKind) -> bool {
        self.kind_here() == kind && self.touches_previous(0)
    }

    /// The token at `offset` touches the token before it, no trivia between.
    fn touches_previous(&self, offset: usize) -> bool {
        let token = self.token_ahead(offset);
        token > 0 && !self.tree.tokens.kinds[token as usize - 1].is_trivia()
    }

    /// Space on the token's left for fixity, R-257: trivia, `[`, `(`, `{`, `,` or `;`, or the file's start, where
    /// nothing stands to touch.
    fn is_spaced_left(&self, offset: usize) -> bool {
        if self.in_operator_name {
            return !self.operand_ends_before(offset) || self.operand_starts_after(offset);
        }
        let token = self.token_ahead(offset);
        token == 0
            || matches!(
                self.tree.tokens.kinds[token as usize - 1],
                TokenKind::Whitespace
                    | TokenKind::Comment
                    | TokenKind::DocComment
                    | TokenKind::FileComment
                    | TokenKind::ParenOpen
                    | TokenKind::BracketOpen
                    | TokenKind::BraceOpen
                    | TokenKind::Comma
                    | TokenKind::Semicolon
            )
    }

    /// Space on the token's right for fixity, R-257: trivia, `]`, `)`, `}`, `,` or `;`, or the file's end, where
    /// nothing stands to touch, and the `:` of an arm or a form behind an operator that touches its operand.
    fn is_spaced_right(&self, offset: usize) -> bool {
        if self.in_operator_name {
            return self.operand_ends_before(offset) || !self.operand_starts_after(offset);
        }
        let next = self.tree.tokens.kind(TokenIndex(self.token_ahead(offset) + 1));
        next.is_trivia()
            || matches!(
                next,
                TokenKind::Eof
                    | TokenKind::ParenClose
                    | TokenKind::BracketClose
                    | TokenKind::BraceClose
                    | TokenKind::Comma
                    | TokenKind::Semicolon
            )
            || (next == TokenKind::Colon && !self.is_spaced_left(offset))
    }

    /// Whether an operand of an operator's name ends before the token at `offset`.
    fn operand_ends_before(&self, offset: usize) -> bool {
        let before = (self.position + offset).checked_sub(1).and_then(|index| self.significant.get(index));
        let kind = before.map(|&token| self.tree.tokens.kind(TokenIndex(token)));
        matches!(kind, Some(TokenKind::Identifier | TokenKind::BracketClose | TokenKind::BraceClose))
    }

    /// Whether an operand of an operator's name starts after the operator at `offset`.
    fn operand_starts_after(&self, offset: usize) -> bool {
        let next = offset + self.operator_length(offset);
        match self.kind_ahead(next) {
            TokenKind::Identifier | TokenKind::Not => true,
            TokenKind::Dot => !self.is_operator(next),
            _ => false,
        }
    }

    /// A line break between the token at `offset` and the significant token before it.
    fn line_breaks_before(&self, offset: usize) -> bool {
        let token = self.token_ahead(offset);
        let Some(position) = (self.position + offset).checked_sub(1) else { return true };
        let before = self.significant.get(position).copied().unwrap_or(0);
        (before + 1..token).any(|index| self.tree.tokens.text(TokenIndex(index), self.source).contains(&b'\n'))
    }

    /// Whether the statement before the token here goes on with it: neither the line, the block nor the file ends there.
    fn line_continues(&self) -> bool {
        !self.line_breaks_before(0) && !matches!(self.kind_here(), TokenKind::Eof | TokenKind::BraceClose)
    }

    // ----------------------------------------------------------------------------------------------------------- nodes

    fn node_add(&mut self, kind: NodeKind, first: u32, data: [u32; 2]) -> u32 {
        let index = self.tree.count();
        self.tree.kinds.push(kind);
        self.tree.main_token.push(first);
        self.tree.last_token.push(self.token_before().max(first));
        self.tree.data.push(data);
        index
    }

    fn leaf_add(&mut self, kind: NodeKind) -> u32 {
        let first = self.token_take();
        self.node_add(kind, first, [0, 0])
    }

    /// A `Range` node of the stack's entries from `children_start`, which it pops.
    fn list_node_add(&mut self, kind: NodeKind, first: u32, children_start: usize) -> u32 {
        let children = self.children_store(children_start);
        self.node_add(kind, first, children)
    }

    /// Moves the stack's entries from `children_start` into `extra`, and returns their range there.
    fn children_store(&mut self, children_start: usize) -> [u32; 2] {
        let start = self.tree.extra.len() as u32;
        self.tree.extra.extend_from_slice(&self.stack[children_start..]);
        self.stack.truncate(children_start);
        let end = self.tree.extra.len() as u32;
        [start, end]
    }

    /// The tokens consumed since the position `start` as one `Error` node, 0 when there are none.
    fn skipped_tokens_node_add(&mut self, start: usize) -> u32 {
        if self.position == start {
            return 0;
        }
        let first = self.significant.get(start).copied().unwrap_or(0);
        self.node_add(NodeKind::Error, first, [0, 0])
    }

    fn node_first_token(&self, node: u32) -> u32 {
        self.tree.main_token.get(node as usize).copied().unwrap_or(0)
    }

    /// One level deeper, false at `NESTING_MAX`, which leaves the limit for the enclosing operand to report.
    fn nesting_deepen(&mut self) -> bool {
        if self.depth >= NESTING_MAX {
            self.limit_reached = true;
            return false;
        }
        self.depth += 1;
        true
    }

    /// Parses an operand that holds others one level deeper, 0 at the limit.
    fn nested_read(&mut self, parse: impl FnOnce(&mut Self) -> u32) -> u32 {
        if !self.nesting_deepen() {
            return 0;
        }
        let node = parse(self);
        self.depth -= 1;
        node
    }

    // ----------------------------------------------------------------------------------------------------- diagnostics

    fn lex_errors_report(&mut self) {
        // A source is UTF-8 text without a NUL, its strings and comments too, whose tokens hold any byte.
        let text_valid = std::str::from_utf8(self.source).is_ok() && !self.source.contains(&0);
        // Counted and not searched, so the whole pass over the kinds is vector code.
        if text_valid && self.tree.tokens.kinds.iter().filter(|kind| kind.is_lex_error()).count() == 0 {
            return;
        }
        for (index, &kind) in self.tree.tokens.kinds.iter().enumerate() {
            let message = match kind {
                TokenKind::Invalid => self.invalid_character_message(index),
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

    /// What is wrong at a character no token takes, or in a name whose padding is wrong, R-122.
    fn invalid_character_message(&self, index: usize) -> &'static str {
        let start = self.tree.tokens.starts[index] as usize;
        if !is_identifier_continue(self.source[start]) {
            return "invalid character";
        }
        let padding = padded_name_end(self.source, start);
        if self.source.get(padding) != Some(&b'\\') {
            return "a reserved word and the prefix of a literal take no padding";
        }
        let after = run_end(self.source, padding + 1, |byte| byte == b' ');
        match self.source.get(after) {
            Some(b'\t') => "spaces alone pad a name, no tab",
            Some(&byte) if after == padding + 1 && is_identifier_continue(byte) => {
                "spaces stand behind the `\\` that pads a name"
            }
            _ => "the rest of the name stands behind its padding, on the same line",
        }
    }

    /// Reports the token at the parser's position as not what `what` names, once per position, and never next to a
    /// token the lexer already reported; whether it reported that. An operator that is postfix by a missing space is
    /// reported in its place.
    fn expected_report(&mut self, what: &str) -> bool {
        if !self.is_report_due() {
            return false;
        }
        let found = self.token_describe();
        let misplaced = self.postfix_misplaced();
        let diagnostic = if let Some(operator) = misplaced {
            let symbol = String::from_utf8_lossy(self.tree.tokens.text(TokenIndex(operator), self.source));
            let message = format!("`{symbol}` touches only its left operand, so it is postfix, and {found} follows it");
            Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(self.token_span(operator), "a postfix operator")
                .with_help(format!("a space on both sides makes it infix, ` {symbol} `"))
        } else {
            Diagnostic::error(Code::UnexpectedToken, format!("expected {what}, found {found}"))
                .with_primary(self.span_here(), format!("expected {what}"))
        };
        self.tree.diagnostics.push(diagnostic);
        misplaced.is_none()
    }

    /// The operator before the parser's position that is postfix only by its spaces, R-257, the `+` of `left+ right`:
    /// an operand follows it on its line. After `!` and `?`, which `language/core` has as postfix operators, something
    /// else is missing.
    fn postfix_misplaced(&self) -> Option<u32> {
        let operator = self.token_before();
        let is_misplaced = self.is_operator_before()
            && operator > 0
            && self.operand_starts(0, OPERAND)
            && !self.touches_previous(0)
            && !self.line_breaks_before(0)
            && !matches!(self.tree.tokens.text(TokenIndex(operator), self.source), b"!" | b"?")
            && matches!(
                self.tree.tokens.kinds[operator as usize - 1],
                TokenKind::Identifier | TokenKind::Number | TokenKind::ParenClose | TokenKind::BracketClose
            );
        is_misplaced.then_some(operator)
    }

    /// Reports the operand that is missing at the parser's position, where a block may be the one meant.
    fn missing_operand_report(&mut self, what: &str) {
        self.operand_missing_at = self.position;
        self.expected_report(what);
    }

    /// Whether the token here may be reported: once per position, and never next to a token the lexer reported.
    fn is_report_due(&mut self) -> bool {
        let before = self.kind_before();
        let reported = self.position == self.diagnosed_at || self.limit_reached;
        if reported || self.kind_here().is_error() || before.is_error() {
            return false;
        }
        self.diagnosed_at = self.position;
        true
    }

    fn token_describe(&self) -> String {
        match self.kind_here() {
            TokenKind::Eof => "the end of the file".to_owned(),
            TokenKind::String | TokenKind::PrefixedString => "a string".to_owned(),
            TokenKind::Character => "a character".to_owned(),
            _ => {
                let text = String::from_utf8_lossy(self.text_ahead(0));
                let short: String = text.chars().take(24).collect();
                format!("`{short}`")
            }
        }
    }

    /// A number where an operand starts, R-262: a `Number` leaf, checked unless it is a plain integer.
    #[inline]
    fn number_read(&mut self) -> u32 {
        if self.kind_ahead(1) == TokenKind::Dot {
            return self.number_with_dot_read();
        }
        let first = self.token_ahead(0);
        let node = self.leaf_add(NodeKind::Number);
        if !is_integer(self.tree.tokens.text(TokenIndex(first), self.source)) {
            self.number_check(first, NumberPlace::Operand { dot_leads: false, dot_trails: false });
        }
        node
    }

    /// A number with a `.` before or after it, taken in where it stands beside no digit, `.5`, `5.` or `0755.`, R-262: a
    /// `Number` leaf, or one `Error` leaf over its tokens where such a `.` stands.
    fn number_with_dot_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let dot_leads = self.token_take_if(TokenKind::Dot);
        let digits = self.token_take();
        if dot_leads {
            // After `(` or `,` the digits lex as a member's, so the rest of the literal, `e-3`, is tokens of its own.
            let start = self.tree.tokens.range(TokenIndex(digits)).start;
            let end = number_end(self.source, start as usize, &[]) as u32;
            while self.kind_here() != TokenKind::Eof
                && self.tree.tokens.range(TokenIndex(self.token_ahead(0))).end <= end
            {
                self.token_take();
            }
        }
        let dot_trails = self.is_dot_without_digit(0);
        if dot_trails {
            self.token_take();
        }
        self.number_check(first, NumberPlace::Operand { dot_leads, dot_trails });
        if dot_trails && self.line_continues() && self.operand_starts(0, NORMAL) {
            // In `5. y` the `.` is what is wrong, so nothing else is reported at the `y`, R-142; at the end of the line,
            // the block or the file a missing `;` is an error of its own, as a `)` that closes nothing is.
            self.diagnosed_at = self.position;
        }
        self.node_add(if dot_leads || dot_trails { NodeKind::Error } else { NodeKind::Number }, first, [0, 0])
    }

    /// Whether the token at `offset` is a `.` touching the number before it that opens no suffix: what opens one, a
    /// field, a conversion or a literal, touches its `.`, so in `x > 5. and y` the `.` is the number's.
    #[inline]
    fn is_dot_without_digit(&self, offset: usize) -> bool {
        if self.kind_ahead(offset) != TokenKind::Dot {
            return false;
        }
        let next = self.kind_ahead(offset + 1);
        let suffix =
            matches!(next, TokenKind::BraceOpen | TokenKind::ParenOpen | TokenKind::Identifier | TokenKind::Number)
                || next.is_keyword();
        self.touches_previous(offset) && !(suffix && self.touches_previous(offset + 1))
    }

    /// Whether the last token is a `.` and what follows it, on the next line too, could be its field, conversion or
    /// literal, `5. abs()`: the author may have meant a member of the number, so no edit there is certain.
    fn member_may_follow(&self) -> bool {
        self.kind_before() == TokenKind::Dot
            && matches!(self.kind_here(), TokenKind::Identifier | TokenKind::Number | TokenKind::ParenOpen)
    }

    /// Reports the number from the token `first` to the last one consumed, once, when it is no literal of R-262.
    fn number_check(&mut self, first: u32, place: NumberPlace) {
        let start = self.tree.tokens.range(TokenIndex(first)).start;
        let end = self.span_after_previous().end;
        let text = self.source.get(start as usize..end as usize).unwrap_or_default();
        let (zero_before, zero_after) = match place {
            NumberPlace::Operand { dot_leads, dot_trails } => (dot_leads, dot_trails),
            NumberPlace::Member => (false, false),
        };
        if !zero_before && !zero_after && number_fault(text).is_none() {
            return;
        }
        let zero = |is_missing: bool| if is_missing { "0" } else { "" };
        let number = MalformedNumber {
            file: self.file,
            start,
            end,
            place,
            text: format!("{}{}{}", zero(zero_before), String::from_utf8_lossy(text), zero(zero_after)),
            completes: if self.member_may_follow() { Applicability::Suggested } else { Applicability::Certain },
        };
        self.tree.diagnostics.push(number.diagnostic());
    }

    /// Whether a reserved word stands at `offset` as a declared name, followed by what follows one, R-122.
    fn is_reserved_name(&self, offset: usize) -> bool {
        let follows = matches!(
            self.kind_ahead(offset + 1),
            TokenKind::Colon | TokenKind::ColonEqual | TokenKind::Semicolon | TokenKind::Comma | TokenKind::ParenClose
        );
        self.kind_ahead(offset).is_keyword() && (follows || self.is_symbol_ahead(offset + 1, b"="))
    }

    /// Whether the token here is its statement's last, a `;` or `}` after it.
    fn is_last_of_statement(&self) -> bool {
        matches!(self.kind_ahead(1), TokenKind::Semicolon | TokenKind::BraceClose)
    }

    /// Whether a statement can open here, so a `;` before it separates two. A reserved word that ends its statement
    /// opens one only where it is a whole one, `break;`, and an operator may be a misspaced infix one.
    fn statement_starts(&self) -> bool {
        match self.kind_here() {
            TokenKind::Return | TokenKind::Break | TokenKind::Continue | TokenKind::True | TokenKind::False => true,
            TokenKind::Symbol => false,
            kind if kind.is_keyword() && self.is_last_of_statement() => false,
            TokenKind::Pub | TokenKind::Const | TokenKind::Let | TokenKind::Defer => true,
            _ => self.standalone_expression_starts(0, NORMAL) || self.operand_starts(0, NORMAL),
        }
    }

    /// Reports a reserved word standing where a jump's label does, on its line, R-122: one that
    /// ends the statement or opens none. It stays for `semicolon_read` to skip with the rest of its line, and any
    /// other word opens the next statement, after a missing `;`.
    fn reserved_word_report(&mut self, what: &str) {
        if !self.kind_here().is_keyword() || self.line_breaks_before(0) {
            return;
        }
        if self.is_last_of_statement() || !self.statement_starts() {
            self.missing_name_report(what);
        }
    }

    /// Reports the token here, which stands where a name does, as `expected_report` does, a reserved word
    /// as one, R-122.
    fn missing_name_report(&mut self, what: &str) {
        let word = self.kind_here().is_keyword().then(|| self.token_describe());
        if self.expected_report(what)
            && let (Some(word), Some(diagnostic)) = (word, self.tree.diagnostics.last_mut())
        {
            diagnostic.message = format!("expected {what}, found the reserved word {word}");
        }
    }

    /// The error node of a reserved word standing as a declared name, after `$` or `mut` too, reported once and passed
    /// over so what follows it still parses, R-122; 0 where none stands. `let true := f() else` matches the value
    /// `true`, R-276, and names nothing.
    #[inline]
    fn reserved_name_read(&mut self, what: &str) -> u32 {
        let opens = self.kind_here();
        if opens == TokenKind::Dollar || opens.is_keyword() { self.reserved_name_report(what) } else { 0 }
    }

    /// `reserved_name_read` where a reserved word, `$` or `mut` stands.
    fn reserved_name_report(&mut self, what: &str) -> u32 {
        let modifier = match self.kind_here() {
            TokenKind::Dollar => Some(NodeKind::CompileTime),
            TokenKind::Mut => Some(NodeKind::Mut),
            _ => None,
        };
        let value_pattern = matches!(self.kind_here(), TokenKind::True | TokenKind::False)
            && self.kind_ahead(1) == TokenKind::ColonEqual
            && self.kind_before() == TokenKind::Let;
        let modifier = modifier.filter(|_| self.is_reserved_name(1));
        if modifier.is_none() && (value_pattern || !self.is_reserved_name(0)) {
            return 0;
        }
        let first = self.token_ahead(0);
        if modifier.is_some() {
            self.token_take();
        }
        self.missing_name_report(what);
        let word = self.leaf_add(NodeKind::Error);
        modifier.map_or(word, |kind| self.node_add(kind, first, [word, 0]))
    }

    /// A statement's `;`; when it is missing, the diagnostic stands at the empty span after the statement, where its fix
    /// inserts it, R-141. The fix is certain where the line, the block or the file ends there; a statement that goes on
    /// on the same line may lack an operator or a comma instead, so its fix is suggested and it is skipped to its end.
    /// A `limit` it goes on with starts no statement, so no `;` before it helps: the error is the reserved word, R-122.
    /// Any other reserved word that opens no statement, `1 else;`, is what is wrong too and stands in the error.
    fn semicolon_read(&mut self) {
        // A `;` the statement ends in already went to the recovery from an error in it, which is the one to report,
        // R-142; a second `;` behind it would mend nothing.
        let found = self.token_take_if(TokenKind::Semicolon);
        if found || self.kind_before() == TokenKind::Semicolon || self.else_ends_form_body() {
            return;
        }
        if self.arm_comma_stands() {
            return self.comma_replace();
        }
        let goes_on = self.line_continues() && !self.next_arm_starts();
        if goes_on && self.kind_here() == TokenKind::Limit {
            self.misplaced_limit_report();
        } else if goes_on && self.kind_here().is_keyword() && !self.statement_starts() {
            self.missing_name_report("`;`");
        } else if self.expected_report("`;`") {
            let applicability =
                if goes_on || self.member_may_follow() { Applicability::Suggested } else { Applicability::Certain };
            let after = self.span_after_previous();
            if let Some(mut diagnostic) = self.tree.diagnostics.pop() {
                for label in &mut diagnostic.labels {
                    label.span = after;
                }
                let fixed = diagnostic.with_help("insert the missing `;`").with_edit(applicability, after, ";");
                self.tree.diagnostics.push(fixed);
            }
        }
        if goes_on {
            self.recovery_pending = true;
        }
    }

    /// Whether a `,` stands here for the `;` of an arm.
    fn arm_comma_stands(&self) -> bool {
        self.in_short_body && self.comma_ends_arm()
    }

    fn comma_ends_arm(&self) -> bool {
        self.kind_here() == TokenKind::Comma && matches!(self.kind_ahead(1), TokenKind::Case | TokenKind::BraceClose)
    }

    /// Takes the `,` here for a `;`, which its fix writes in its place, R-141.
    fn comma_replace(&mut self) {
        let span = self.span_here();
        if self.expected_report("`;`")
            && let Some(diagnostic) = self.tree.diagnostics.pop()
        {
            let fixed = diagnostic.with_help("write `;` for the `,`").with_edit(Applicability::Certain, span, ";");
            self.tree.diagnostics.push(fixed);
        }
        self.token_take();
    }

    /// Whether an arm's short body ends here, before the `case` of the next arm.
    fn next_arm_starts(&self) -> bool {
        self.in_short_body && self.kind_here() == TokenKind::Case
    }

    /// Reports the `limit` here, which stands as a name or opens no clause, as the reserved word it is, R-122.
    fn misplaced_limit_report(&mut self) {
        if self.is_report_due() {
            let message = "`limit` is a reserved word, here neither a name nor the start of a clause";
            let diagnostic =
                Diagnostic::error(Code::UnexpectedToken, message).with_primary(self.span_here(), "a reserved word");
            self.tree.diagnostics.push(diagnostic);
        }
    }

    /// The `;` after a block that ends a statement, which is no empty statement but an error, R-027, whose fix writes
    /// `replacement` for it; the statement keeps the token. Where a form took that block only because an operand before
    /// it failed, `guessed_end`, the `;` may be right and goes unreported, R-142; no other error of the statement, nor
    /// any inside its blocks, excuses it.
    fn semicolon_refuse(&mut self, message: &str, replacement: &str) {
        if self.guessed_end != self.position && self.is_report_due() {
            let span = self.span_here();
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(span, "the statement ends before this")
                .with_help("delete the `;`")
                .with_edit(Applicability::Certain, span, replacement);
            self.tree.diagnostics.push(diagnostic);
        }
        self.token_take();
    }

    /// What follows the `;`s here on their line, `None` when a line break comes first.
    fn kind_after_semicolons(&self) -> Option<TokenKind> {
        let next =
            (0..).find(|&offset| self.line_breaks_before(offset) || self.kind_ahead(offset) != TokenKind::Semicolon)?;
        (!self.line_breaks_before(next)).then(|| self.kind_ahead(next))
    }

    /// Whether an `else` or `in` after the `;`s here goes on with the form whose block ends before them.
    fn form_continues_after_semicolon(&self) -> bool {
        self.guessed_end != self.position
            && matches!(self.kind_after_semicolons(), Some(TokenKind::Else | TokenKind::In))
    }

    /// Recovers when a statement left the rest of its line to skip, the `Error` node pushed on the stack.
    fn line_rest_skip(&mut self) {
        if self.recovery_pending {
            let skipped = self.statement_rest_skip();
            if skipped != 0 {
                self.stack.push(skipped);
            }
        }
    }

    /// Skips to the end of the statement's line, balanced over brackets: past a `;`, or before a `}`, the end, or a
    /// token on a later line outside any bracket, so the next line's statement survives. The skipped tokens are one
    /// `Error` node, 0 when none were.
    fn statement_rest_skip(&mut self) -> u32 {
        self.recovery_pending = false;
        let start = self.position;
        let line_ends = |parser: &Self| parser.position > start && parser.line_breaks_before(0);
        self.tokens_skip_until(|parser| {
            line_ends(parser) || matches!(parser.kind_here(), TokenKind::Semicolon | TokenKind::BraceClose)
        });
        if !line_ends(self) {
            self.token_take_if(TokenKind::Semicolon);
        }
        self.skipped_tokens_node_add(start)
    }

    /// Passes tokens to the end of the file or to the first one outside the brackets passed where `stops` holds.
    fn tokens_skip_until(&mut self, stops: impl Fn(&Self) -> bool) {
        let mut depth: u32 = 0;
        while self.kind_here() != TokenKind::Eof && !(depth == 0 && stops(self)) {
            if self.kind_here().opens_bracket() {
                depth += 1;
            } else if self.kind_here().closes_bracket() {
                depth = depth.saturating_sub(1);
            }
            self.token_take();
        }
    }

    /// Passes one token or one balanced bracket group; false at a closer or the end, which it leaves.
    fn bracket_group_skip(&mut self) -> bool {
        if self.kind_here() == TokenKind::Eof || self.kind_here().closes_bracket() {
            return false;
        }
        let is_group = self.kind_here().opens_bracket();
        self.token_take();
        if is_group {
            self.tokens_skip_until(|parser| parser.kind_here().closes_bracket());
            self.token_take();
        }
        true
    }

    /// Past `NESTING_MAX`: one diagnostic per file, and the operand from `start` with the rest of its enclosing group,
    /// up to that group's closer or a `;`, becomes one `Error` node, the operand's nodes so far dropped.
    fn deep_operand_skip(&mut self, start: TreePosition) -> u32 {
        self.limit_reached = false;
        if !self.deep_reported {
            self.deep_reported = true;
            let message = format!("nesting deeper than {NESTING_MAX}");
            let diagnostic = Diagnostic::error(Code::NestingTooDeep, &message)
                .with_primary(self.span_here(), message)
                .with_help("move the inner part into a constant or function of its own");
            self.tree.diagnostics.push(diagnostic);
        }
        self.nodes_drop_since(start);
        self.tokens_skip_until(|parser| {
            parser.kind_here() == TokenKind::Semicolon || parser.kind_here().closes_bracket()
        });
        self.skipped_tokens_node_add(start.position)
    }

    fn tree_position(&self) -> TreePosition {
        TreePosition { nodes: self.tree.kinds.len(), extra: self.tree.extra.len(), position: self.position }
    }

    /// Drops the nodes built since `start`.
    fn nodes_drop_since(&mut self, start: TreePosition) {
        for column in [&mut self.tree.main_token, &mut self.tree.last_token] {
            column.truncate(start.nodes);
        }
        self.tree.kinds.truncate(start.nodes);
        self.tree.data.truncate(start.nodes);
        self.tree.extra.truncate(start.extra);
        let kept = self.tree.named_items.partition_point(|item| (item.node.0 as usize) < start.nodes);
        self.tree.named_items.truncate(kept);
    }

    // --------------------------------------------------------------------------------------------- file and statements

    fn file_read(&mut self) {
        let root = self.node_add(NodeKind::File, 0, [0, 0]);
        let children_start = self.stack.len();
        // Where N0001 reports nothing the file opens with its scope line, a reserved word as its name included.
        let named = self.kind_ahead(1) == TokenKind::Identifier || !self.scope_line_reported;
        if self.kind_here() == TokenKind::Scope && named {
            let line = self.scope_line_read(self.scope_line_reported);
            self.stack.push(line);
            self.line_rest_skip();
        }
        self.statements_read(StatementsOf::File);
        self.tree.data[root as usize] = self.children_store(children_start);
        self.tree.last_token[root as usize] = self.tree.tokens.count().saturating_sub(1);
    }

    /// `scope name(parameters) requires ...;`, then `@single` and `@override_syntax` on the lines after, R-238, R-073;
    /// `semicolon_reported` when N0001 already names its missing `;`.
    fn scope_line_read(&mut self, semicolon_reported: bool) -> u32 {
        let first = self.token_take();
        let children_start = self.stack.len();
        let name = if self.is_name(0) {
            self.leaf_add(NodeKind::Identifier)
        } else {
            self.missing_name_report("a name");
            self.leaf_add(NodeKind::Error)
        };
        self.stack.push(name);
        let parameters = self.touching_parameters_read();
        self.stack.push(parameters);
        let requires = self.optional_requires_read();
        self.stack.push(requires);
        if semicolon_reported {
            // What follows a reported line's name is the rest of a mistyped one, unless a declaration starts there.
            let rest = !self.token_take_if(TokenKind::Semicolon)
                && !self.line_breaks_before(0)
                && !self.kind_here().starts_declaration();
            self.recovery_pending |= rest;
        } else {
            self.semicolon_read();
        }
        let marks = self.scope_marks_read();
        self.stack.push(marks);
        self.list_node_add(NodeKind::ScopeLine, first, children_start)
    }

    /// `@single` and `@override_syntax` after a scope line, 0 for none.
    fn scope_marks_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let children_start = self.stack.len();
        while self.kind_here() == TokenKind::At && self.touches_previous(1) && is_scope_mark(self.text_ahead(1)) {
            let mark_first = self.token_take();
            let name = self.leaf_add(NodeKind::Identifier);
            let mark_node = self.node_add(NodeKind::Mark, mark_first, [name, 0]);
            self.stack.push(mark_node);
        }
        if self.stack.len() == children_start {
            0
        } else {
            self.list_node_add(NodeKind::Annotations, first, children_start)
        }
    }

    /// Statements up to a `}` or the end, pushed on the stack; a stray token is skipped as an `Error` node.
    fn statements_read(&mut self, mode: StatementsOf) {
        loop {
            match self.kind_here() {
                TokenKind::Eof => break,
                TokenKind::BraceClose if mode != StatementsOf::File => break,
                _ => {}
            }
            let start = self.position;
            let statement = match mode {
                StatementsOf::Members(aggregate) => self.member_read(aggregate),
                StatementsOf::File | StatementsOf::Scope => self.scope_statement_read(mode),
                StatementsOf::Block | StatementsOf::Quote | StatementsOf::ShortBody => self.statement_read(mode),
            };
            if statement != 0 {
                self.stack.push(statement);
            }
            self.line_rest_skip();
            if self.position == start {
                // A closer that opens nothing here is skipped alone.
                if !self.bracket_group_skip() {
                    self.token_take();
                }
                let skipped = self.skipped_tokens_node_add(start);
                self.stack.push(skipped);
            }
        }
    }

    /// A statement of a scope, which holds `const` declarations alone, R-210: any other is parsed whole and is one error
    /// at its first token, unless it reported one of its own or the lexer reported one of its tokens or the next. A
    /// malformed number in it is another mistake, which hides none, R-142.
    fn scope_statement_read(&mut self, mode: StatementsOf) -> u32 {
        let start = self.position;
        let reported = self.tree.diagnostics.len();
        let statement = self.statement_read(mode);
        if statement == 0 || self.is_scope_item(statement) {
            return statement;
        }
        let has_error = self.tree.diagnostics[reported..].iter().any(|error| error.code != Code::LiteralInvalid);
        let has_error_token = (start..=self.position)
            .filter_map(|position| self.significant.get(position))
            .any(|&token| self.tree.tokens.kind(TokenIndex(token)).is_error());
        if !has_error && !has_error_token {
            let end = std::mem::replace(&mut self.position, start);
            self.expected_report("a `const` declaration");
            self.position = end;
        }
        statement
    }

    /// Whether the statement is a `const` declaration or a scope line, with its marks and tags.
    fn is_scope_item(&self, statement: u32) -> bool {
        let is_annotated = self.tree.kinds[statement as usize] == NodeKind::Annotated;
        let item = if is_annotated { self.tree.data[statement as usize][1] } else { statement };
        match self.tree.kinds[item as usize] {
            NodeKind::ScopeLine => true,
            NodeKind::Declaration => self.tree.tokens.kind(TokenIndex(self.node_first_token(item))) != TokenKind::Let,
            _ => false,
        }
    }

    /// One statement of a run of `mode`. A scope line below the file's start, which N0001 already reports, is a
    /// `ScopeLine` here and reported no further.
    fn statement_read(&mut self, mode: StatementsOf) -> u32 {
        match self.kind_here() {
            TokenKind::Scope if self.is_misplaced_scope_line() => self.scope_line_read(false),
            TokenKind::At | TokenKind::Hash => self.annotated_statement_read(mode),
            TokenKind::Pub | TokenKind::Const | TokenKind::Let if !self.distinct_starts(0) => self.declaration_read(),
            TokenKind::Return => self.return_read(),
            TokenKind::Break | TokenKind::Continue => self.jump_read(),
            TokenKind::Defer => self.defer_read(mode),
            TokenKind::Semicolon => self.empty_statement_read(),
            _ => self.expression_statement_read(mode),
        }
    }

    /// `return value;`
    fn return_read(&mut self) -> u32 {
        let first = self.token_take();
        let value = if self.statement_ends() { 0 } else { self.expression_read(NORMAL) };
        if value == 0 && !self.statement_ends() && !self.line_breaks_before(0) {
            let next_opens = self.kind_here().is_keyword() && !self.is_last_of_statement() && self.statement_starts();
            if !next_opens {
                self.missing_name_report("a value");
            }
        }
        self.semicolon_read();
        self.node_add(NodeKind::Return, first, [value, 0])
    }

    /// `break label value;` and `continue label;`
    fn jump_read(&mut self) -> u32 {
        let kind = if self.kind_here() == TokenKind::Break { NodeKind::Break } else { NodeKind::Continue };
        let first = self.token_take();
        let label = if self.is_name(0) {
            self.leaf_add(NodeKind::Identifier)
        } else {
            if !self.statement_ends() {
                self.reserved_word_report("a label");
            }
            0
        };
        let has_value = kind == NodeKind::Break && label != 0 && !self.statement_ends();
        let value = if has_value { self.required_value_read() } else { 0 };
        self.semicolon_read();
        self.node_add(kind, first, [label, value])
    }

    /// `defer(arguments) expression;`
    fn defer_read(&mut self, mode: StatementsOf) -> u32 {
        let first = self.token_take();
        let arguments = self.touching_arguments_read();
        let expression = self.expression_read(STATEMENT);
        if expression == 0 {
            self.expected_report("an expression to defer");
        }
        let is_ended_outside = mode == StatementsOf::ShortBody && self.tree.ends_in_block(NodeIndex(expression));
        if !is_ended_outside {
            self.statement_end_read(expression, StatementsOf::Scope);
        }
        self.node_add(NodeKind::Defer, first, [arguments, expression])
    }

    /// The error of a lone `;`: nya has no empty statement, so its fix deletes it, R-027.
    fn empty_statement_read(&mut self) -> u32 {
        let span = self.span_here();
        if self.expected_report("a statement")
            && let Some(diagnostic) = self.tree.diagnostics.pop()
        {
            let fixed = diagnostic.with_help("delete the `;`").with_edit(Applicability::Certain, span, "");
            self.tree.diagnostics.push(fixed);
        }
        self.leaf_add(NodeKind::Error)
    }

    /// An expression or an assignment as a statement of a run of `mode`.
    fn expression_statement_read(&mut self, mode: StatementsOf) -> u32 {
        let first = self.token_ahead(0);
        let expression = self.expression_read(STATEMENT);
        if expression == 0 {
            self.expected_report("a statement");
            // A reserved word standing as a name, `limit = 3;`, takes the rest of its line with it.
            self.recovery_pending =
                self.kind_here().is_keyword() && self.kind_ahead(1) == TokenKind::Symbol || self.is_reserved_name(0);
            return 0;
        }
        // A label after the clause, `loop limit none :outer {`, is one error, its line skipped with it.
        if self.lacks_loop_block(expression) && !self.statement_ends() && !self.line_breaks_before(0) {
            self.recovery_pending = true;
        }
        self.statement_end_read(expression, mode);
        self.node_add(NodeKind::ExpressionStatement, first, [expression, 0])
    }

    fn lacks_loop_block(&self, node: u32) -> bool {
        if self.tree.kinds[node as usize] != NodeKind::Loop {
            return false;
        }
        let [_, slots_end] = self.tree.data[node as usize];
        self.tree.extra[slots_end as usize - 1] == 0
    }

    /// Whether the `scope` here opens a scope line below the file's start.
    fn is_misplaced_scope_line(&self) -> bool {
        self.kind_here() == TokenKind::Scope && self.scope_line_reported && self.kind_ahead(1) == TokenKind::Identifier
    }

    /// The `;` after a statement's `expression` in a run of `mode`: none after one that ends in a block, R-027, nor
    /// after a block's value, which an assignment is not, R-269, but in a `quote`, whose code may be one, R-255. A short
    /// body leaves the `;` after a value or a block to what holds it, R-046.
    fn statement_end_read(&mut self, expression: u32, mode: StatementsOf) {
        if expression == 0 {
            return self.semicolon_read();
        }
        let node = NodeIndex(expression);
        if mode == StatementsOf::ShortBody {
            if self.tree.is_assignment(node, self.source) {
                self.semicolon_read();
            }
            return;
        }
        if self.tree.ends_in_block(node) {
            if self.kind_before() == TokenKind::Semicolon {
                return;
            }
            // Behind a form's `:` such a statement is a mistake, whose fix takes the `;` away too.
            if self.kind_here() == TokenKind::Semicolon && !self.in_form_body {
                let is_form = self.tree.kind(node) == NodeKind::Form;
                let next = self.kind_after_semicolons().filter(|_| is_form);
                self.semicolon_refuse(BLOCK_TAKES_NO_SEMICOLON, Self::block_separator(next));
            }
            return;
        }
        let is_value = self.kind_here() == TokenKind::BraceClose
            && match mode {
                StatementsOf::Quote => true,
                StatementsOf::Block => !self.tree.is_assignment(node, self.source),
                StatementsOf::File | StatementsOf::Scope | StatementsOf::ShortBody | StatementsOf::Members(_) => false,
            };
        if !is_value {
            self.semicolon_read();
        }
    }

    /// Marks and tags, then what they stand before, R-073: a declaration, or a block after marks alone, `@trace`'s.
    fn annotated_statement_read(&mut self, mode: StatementsOf) -> u32 {
        let first = self.token_ahead(0);
        let annotations = self.annotations_read();
        let item = match self.kind_here() {
            TokenKind::Pub | TokenKind::Const | TokenKind::Let if !self.distinct_starts(0) => self.declaration_read(),
            TokenKind::BraceOpen if annotations.marks_only => self.statement_read(mode),
            TokenKind::Scope if self.is_misplaced_scope_line() => self.scope_line_read(false),
            _ => {
                self.expected_report("a declaration or a marked block");
                self.recovery_pending = !self.line_breaks_before(0);
                0
            }
        };
        self.node_add(NodeKind::Annotated, first, [annotations.node, item])
    }

    fn statement_ends(&self) -> bool {
        matches!(self.kind_here(), TokenKind::Semicolon | TokenKind::BraceClose | TokenKind::Eof)
            || self.next_arm_starts()
            || self.arm_comma_stands()
            || self.else_ends_form_body()
    }

    /// Whether an `else` ends the statement behind a form's `:`, a mistake that `short_body_check` reports.
    fn else_ends_form_body(&self) -> bool {
        self.in_form_body && self.kind_here() == TokenKind::Else
    }

    /// `pub const name: T := value requires ... ;` or `let mut name := value requires ... else { ... };`, R-027, R-210:
    /// name, type, value, requires and `else` block, an `=` standing only after a type.
    fn declaration_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let children_start = self.stack.len();
        let is_let = !self.token_take_if(TokenKind::Pub) && self.token_take_if(TokenKind::Let);
        if is_let {
            if !self.is_reserved_name(0) {
                self.token_take_if(TokenKind::Mut);
            }
        } else if !self.token_take_if(TokenKind::Const) {
            self.expected_report("`const`");
            self.token_take_if(TokenKind::Let);
        }
        let name = self.pattern_read("a name", is_let, Self::declared_pattern_read);
        self.stack.push(name);
        let declared_type = if self.token_take_if(TokenKind::Colon) { self.required_type_read() } else { 0 };
        self.stack.push(declared_type);
        if declared_type == 0 && self.kind_here() != TokenKind::ColonEqual {
            self.expected_report("`:=`, or `:` and a type");
        }
        let has_value = (declared_type == 0 && self.token_take_if(TokenKind::ColonEqual)) || self.symbol_take_if(b"=");
        let value = if has_value { self.required_value_read() } else { 0 };
        self.stack.push(value);
        let requires = self.optional_requires_read();
        self.stack.push(requires);
        let otherwise = if is_let && self.token_take_if(TokenKind::Else) { self.required_block_read() } else { 0 };
        self.stack.push(otherwise);
        self.semicolon_read();
        self.list_node_add(NodeKind::Declaration, first, children_start)
    }

    /// The operand a declaration names or takes apart, or its `name @ pattern`.
    fn declared_pattern_read(&mut self) -> u32 {
        let operand = self.operand_read(OPERAND);
        if !self.names_whole(operand) {
            return operand;
        }
        self.whole_pattern_read(operand, |parser| parser.expression_read(LET_PATTERN))
    }

    /// What a declaration names or takes apart: an operand, but no type's own expression, whose word is no name, R-122.
    /// A `const` names what it declares, so no literal stands there as one does in a `let` that takes a value apart.
    fn pattern_read(&mut self, what: &str, is_let: bool, read: fn(&mut Self) -> u32) -> u32 {
        let word = self.reserved_name_read(what);
        if word != 0 {
            return word;
        }
        if self.is_nameless_pattern(is_let) {
            self.expected_report(what);
        }
        let items = self.tree.named_items.len();
        let node = read(self);
        if node == 0 {
            self.expected_report(what);
        }
        self.named_items_place(items, if is_let { ItemPlace::Pattern } else { ItemPlace::Constant });
        node
    }

    /// Whether the pattern here starts as a type's own expression, or in a `const` as a literal that nothing goes on.
    fn is_nameless_pattern(&self, is_let: bool) -> bool {
        match self.kind_here() {
            TokenKind::Scope | TokenKind::Struct | TokenKind::Union | TokenKind::Enum => true,
            TokenKind::Pub | TokenKind::Distinct => self.distinct_starts(0),
            TokenKind::Number
            | TokenKind::String
            | TokenKind::PrefixedString
            | TokenKind::Character
            | TokenKind::True
            | TokenKind::False => {
                let has_suffix =
                    matches!(self.kind_ahead(1), TokenKind::Dot | TokenKind::ParenOpen | TokenKind::BracketOpen)
                        && self.touches_previous(1);
                !is_let && !has_suffix
            }
            _ => false,
        }
    }

    /// Gives the literals since `from` their place, once what holds them is known: a variant's payload is what the
    /// variant is, `.circle(.{ radius as r })`.
    fn named_items_place(&mut self, from: usize, place: ItemPlace) {
        for item in &mut self.tree.named_items[from..] {
            if item.place == ItemPlace::Value {
                item.place = place;
            }
        }
    }

    /// Ends the open places since `from` where no pattern reaches out: a function, a block, a type's members and the
    /// file. What is a literal still is one, and `pattern_names_check` has nothing to say about its `field = value`,
    /// nor about what only resolution reads, of which `x = x` stays for `nya format`.
    fn named_items_filter(&mut self, from: usize) {
        if self.tree.named_items.len() == from {
            return;
        }
        self.named_items_place(from, ItemPlace::Literal);
        let tree = &mut self.tree;
        let mut kept = from;
        for index in from..tree.named_items.len() {
            let item = tree.named_items[index];
            let is_dropped = match item.place {
                ItemPlace::Unresolved => !tree.field_named(item.node, self.source).is_some_and(|item| {
                    let text = |node: NodeIndex| tree.tokens.text(tree.main_token(node), self.source);
                    text(item.field) == text(item.name)
                }),
                ItemPlace::Literal => tree.kinds[item.node.0 as usize] == NodeKind::Chain,
                ItemPlace::Value | ItemPlace::Pattern | ItemPlace::Tested | ItemPlace::Constant => false,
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
    fn initializer_read(&mut self) -> u32 {
        let node = self.expression_read(FIELD);
        if self.kind_here() == TokenKind::As && self.tree.kinds.get(node as usize) == Some(&NodeKind::Identifier) {
            return self.field_rename_read(node);
        }
        if self.tree.field_named(NodeIndex(node), self.source).is_some() {
            self.tree.named_items.push(NamedItem { node: NodeIndex(node), place: ItemPlace::Value });
        }
        node
    }

    /// The `as name` after a `field`.
    fn field_rename_read(&mut self, field: u32) -> u32 {
        let first = self.node_first_token(field);
        self.token_take();
        let name = if self.kind_here() == TokenKind::Identifier {
            self.leaf_add(NodeKind::Identifier)
        } else {
            self.missing_name_report("a new name after `as`");
            0
        };
        let rename = self.node_add(NodeKind::Rename, first, [field, name]);
        if name != 0 {
            self.tree.named_items.push(NamedItem { node: NodeIndex(rename), place: ItemPlace::Value });
        }
        rename
    }

    /// Reports the `name @ pattern` just read right behind an `is`, where no pattern stands that binds a name, R-212.
    fn tested_name_report(&mut self) {
        let Some(item) = self.tree.named_items.pop() else { return };
        let tested = NamedItem { place: ItemPlace::Tested, ..item };
        let constants = Constants::new();
        let check = NamedItemCheck { tree: &self.tree, source: self.source, file: self.file, constants: &constants };
        let diagnostic = check.whole_name_check(tested);
        self.tree.diagnostics.extend(diagnostic);
    }

    fn symbol_take_if(&mut self, text: &[u8]) -> bool {
        let found = self.is_symbol_ahead(0, text);
        if found {
            self.token_take();
        }
        found
    }

    fn required_type_read(&mut self) -> u32 {
        let node = self.expression_read(TYPE);
        if node == 0 {
            self.expected_report("a type");
        }
        node
    }

    fn required_value_read(&mut self) -> u32 {
        let node = self.expression_read(NORMAL);
        if node == 0 {
            self.expected_report("a value");
        }
        node
    }

    fn required_block_read(&mut self) -> u32 {
        if self.kind_here() == TokenKind::BraceOpen {
            return self.block_read(StatementsOf::Block);
        }
        self.expected_report("`{`");
        0
    }

    /// A member with its marks and tags: a struct's `name: T = value;`, a union's `name: T;` or `name;`, or an enum's
    /// `name = value;` or `name;`.
    fn member_read(&mut self, aggregate: NodeKind) -> u32 {
        self.visibility_words_refuse();
        let first = self.token_ahead(0);
        if matches!(self.kind_here(), TokenKind::At | TokenKind::Hash) {
            let annotations = self.annotations_read().node;
            let item = self.member_read(aggregate);
            return self.node_add(NodeKind::Annotated, first, [annotations, item]);
        }
        if self.kind_here() != TokenKind::Identifier {
            self.missing_name_report("a field");
            self.recovery_pending = true;
            return 0;
        }
        let children_start = self.stack.len();
        let name = self.leaf_add(NodeKind::Identifier);
        self.stack.push(name);
        let field_type = if aggregate != NodeKind::Enum && self.token_take_if(TokenKind::Colon) {
            self.required_type_read()
        } else {
            0
        };
        if aggregate == NodeKind::Struct && field_type == 0 {
            self.expected_report("`:` and the field's type");
        }
        self.stack.push(field_type);
        let value =
            if aggregate != NodeKind::Union && self.symbol_take_if(b"=") { self.required_value_read() } else { 0 };
        self.stack.push(value);
        self.semicolon_read();
        self.list_node_add(NodeKind::Field, first, children_start)
    }

    /// How many visibility words stand before a member's name: one in `pub x: u32;`, two in `private pub x: u32;` and
    /// none in `private: u32;`, a field of that name.
    fn visibility_word_count(&self) -> usize {
        let is_word = |offset: usize| match self.kind_ahead(offset) {
            TokenKind::Pub => true,
            TokenKind::Identifier => VISIBILITY_WORDS.contains(&self.text_ahead(offset)),
            _ => false,
        };
        let mut words = 0;
        while is_word(words) {
            words += 1;
        }
        // The last word is the name where no other name follows.
        while words > 0 && self.kind_ahead(words) != TokenKind::Identifier {
            words -= 1;
        }
        words
    }

    /// Refuses the visibility words before a member, R-028, one error for all of them, and passes over them.
    fn visibility_words_refuse(&mut self) {
        let word_count = self.visibility_word_count();
        if word_count == 0 {
            return;
        }
        let words: Vec<_> = (0..word_count).map(|offset| String::from_utf8_lossy(self.text_ahead(offset))).collect();
        let words = words.join(" ");
        let first_word = self.token_range_ahead(0);
        let last_word = self.token_range_ahead(word_count - 1);
        let member_name = self.token_range_ahead(word_count);
        let diagnostic =
            Diagnostic::error(Code::UnexpectedToken, format!("a field has no visibility, and `{words}` goes"))
                .with_primary(Span::new(self.file, first_word.start, last_word.end), "no word stands before a field")
                .with_note("every field is readable wherever its type is")
                .with_help(format!("remove `{words}`"))
                .with_edit(Applicability::Certain, Span::new(self.file, first_word.start, member_name.start), "");
        self.tree.diagnostics.push(diagnostic);
        for _ in 0..word_count {
            self.token_take();
        }
    }

    fn token_range_ahead(&self, offset: usize) -> Range<u32> {
        self.tree.tokens.range(TokenIndex(self.token_ahead(offset)))
    }

    /// Marks and tags, `@name(arguments)` and `#Name.{ ... }`, R-073.
    fn annotations_read(&mut self) -> Annotations {
        let first = self.token_ahead(0);
        let children_start = self.stack.len();
        let mut marks_only = true;
        loop {
            let annotation = match self.kind_here() {
                TokenKind::At => self.mark_read(),
                TokenKind::Hash => {
                    marks_only = false;
                    self.tag_read()
                }
                _ => break,
            };
            self.stack.push(annotation);
        }
        Annotations { node: self.list_node_add(NodeKind::Annotations, first, children_start), marks_only }
    }

    /// `#Name.{ ... }`.
    fn tag_read(&mut self) -> u32 {
        let first = self.token_take();
        let value = self.operand_read(OPERAND);
        if value == 0 {
            self.expected_report("a tag's value");
        }
        self.node_add(NodeKind::Tag, first, [value, 0])
    }

    /// `@name.name(arguments)`: each name any word, `@not` included, and touching its `@` or `.`, the arguments
    /// touching the name.
    fn mark_read(&mut self) -> u32 {
        let mark_first = self.token_take();
        let word_touches = |parser: &Self| {
            parser.touches_previous(0)
                && (parser.kind_here() == TokenKind::Identifier || parser.kind_here().is_keyword())
        };
        if !word_touches(self) {
            self.expected_report("a mark's name");
            return self.node_add(NodeKind::Mark, mark_first, [0, 0]);
        }
        let name_first = self.token_ahead(0);
        let mut name = self.leaf_add(NodeKind::Identifier);
        while self.kind_here() == TokenKind::Dot && self.touches_previous(0) {
            self.token_take();
            if word_touches(self) {
                self.token_take();
            } else {
                self.expected_report("a mark's name");
            }
            name = self.node_add(NodeKind::Member, name_first, [name, 0]);
        }
        let arguments = self.touching_arguments_read();
        if arguments != 0 {
            name = self.node_add(NodeKind::Call, name_first, [name, arguments]);
        }
        self.node_add(NodeKind::Mark, mark_first, [name, 0])
    }

    /// The `requires` and `limit` clauses of a function or a type. R-067 puts `limit` after `requires`, so a `requires`
    /// after a `limit` ends the clauses and is unexpected.
    fn clauses_read(&mut self) -> Clauses {
        Clauses { requires: self.optional_requires_read(), limit: self.optional_limit_read() }
    }

    /// 0 where no `requires` stands.
    fn optional_requires_read(&mut self) -> u32 {
        if self.kind_here() == TokenKind::Requires { self.requires_read() } else { 0 }
    }

    /// 0 where no `limit` stands.
    fn optional_limit_read(&mut self) -> u32 {
        if self.kind_here() == TokenKind::Limit { self.limit_read() } else { 0 }
    }

    /// `requires` and its entries, joined by `and`, the membership test `T: Shape` among them, R-240.
    fn requires_read(&mut self) -> u32 {
        let first = self.token_take();
        let around = std::mem::replace(&mut self.in_clause, true);
        let condition = self.expression_read(REQUIRES);
        self.in_clause = around;
        if condition == 0 {
            self.expected_report("a condition");
        }
        let refused = self.bare_alternatives_find(NodeIndex(condition));
        self.tree.diagnostics.extend(refused);
        self.node_add(NodeKind::Requires, first, [condition, 0])
    }

    /// An error for each entry of a clause that holds an `or` outside parentheses, at its first one, R-240.
    fn bare_alternatives_find(&self, condition: NodeIndex) -> Vec<Diagnostic> {
        if self.tree.kind(condition) != NodeKind::Chain {
            return Vec::new();
        }
        let is_word = |node: NodeIndex, word: TokenKind| {
            self.tree.kind(node) == NodeKind::Operator && self.tree.tokens.kind(self.tree.main_token(node)) == word
        };
        let span_at = |place: u32| Span::new(self.file, place, place);
        let children: Vec<NodeIndex> = self.tree.children(condition).collect();
        let entries = children.split(|&child| is_word(child, TokenKind::And));
        let refused = entries.filter_map(|entry| {
            let &or = entry.iter().find(|&&child| is_word(child, TokenKind::Or))?;
            let operator = self.tree.byte_range(or);
            let start = self.tree.byte_range(*entry.first()?).start;
            let end = self.tree.byte_range(*entry.last()?).end;
            let message = "an `or` in a `requires` clause needs parentheses";
            let label = "the clause joins its entries with `and`";
            let error = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(Span::new(self.file, operator.start, operator.end), label)
                .with_help("write the alternatives in parentheses")
                .with_edit(Applicability::Suggested, span_at(start), "(")
                .with_edit(Applicability::Suggested, span_at(end), ")");
            Some(error)
        });
        refused.collect()
    }

    /// `limit depth N and calls N`, `limit iterations N` or `limit none`, R-067: entries joined by `and`, each a word
    /// before its bound, or a name alone; inside a `quote` also `limit $bound`, the whole clause an operand, R-275. A
    /// `limit` that neither an entry nor a bound follows, `return count limit;`, is misplaced; `limit 8` is a clause
    /// that lacks its word. `_` is the whole clause in an operator's name and takes no bound.
    fn limit_read(&mut self) -> u32 {
        if !self.operand_starts(1, BINDING) {
            self.misplaced_limit_report();
        }
        // `count < limit { }` is one error, reported at the `limit` that stands where an operand should.
        let misplaced = self.position == self.diagnosed_at;
        let first = self.token_take();
        if misplaced {
            self.diagnosed_at = self.position;
        }
        let children_start = self.stack.len();
        if self.kind_here() == TokenKind::Dollar {
            self.unquoted_splice_report("a bound");
            let bound = self.primary_operand_read(BINDING);
            self.stack.push(bound);
            return self.list_node_add(NodeKind::Limit, first, children_start);
        }
        loop {
            if self.kind_here() != TokenKind::Identifier {
                self.expected_report("`depth`, `calls`, `iterations` or `none`");
                break;
            }
            let bounded = self.text_ahead(0) != b"_" && self.operand_starts(1, BINDING);
            let entry = self.leaf_add(if bounded { NodeKind::Word } else { NodeKind::Identifier });
            self.stack.push(entry);
            if bounded {
                self.unquoted_splice_report("a bound");
                let bound = self.expression_read(BINDING);
                self.stack.push(bound);
            }
            if !self.token_take_if(TokenKind::And) {
                break;
            }
        }
        self.list_node_add(NodeKind::Limit, first, children_start)
    }

    // ----------------------------------------------------------------------------------------------------- expressions

    /// An operator chain, flat: operands and the operators between them, R-269, fixity by spacing, R-257. One
    /// operand alone is returned as itself, and so is an expression that stands whole.
    fn expression_read(&mut self, context: Context) -> u32 {
        let first = self.token_ahead(0);
        let mut expression = ExpressionRead {
            children_start: self.stack.len(),
            context,
            place: context,
            tested_items: None,
            depth: self.depth,
        };
        loop {
            self.depth = expression.depth;
            if expression.place.standalone != Standalone::None && self.standalone_expression_starts(0, expression.place)
            {
                self.standalone_expression_push(&expression);
                // A statement that ends in a block ends there, R-027, and what follows is another.
                let is_value = !expression.place.statement && self.kind_before() == TokenKind::BraceClose;
                expression.place.standalone = Standalone::None;
                if is_value && self.operator_after_block_report(context) && self.next_operator_push(&mut expression) {
                    continue;
                }
                break;
            }
            expression.place.standalone = Standalone::None;
            // Most chains are one operand, which none of these follows.
            let goes_on = self.next_operand_push(&mut expression)
                && matches!(
                    self.kind_here(),
                    TokenKind::Symbol | TokenKind::Dot | TokenKind::And | TokenKind::Or | TokenKind::Is | TokenKind::In
                );
            if !goes_on || !self.next_operator_push(&mut expression) {
                break;
            }
        }
        self.depth = expression.depth;
        let count = self.stack.len() - expression.children_start;
        let is_operand = count == 1
            && self.tree.kinds.get(self.stack[expression.children_start] as usize) != Some(&NodeKind::Operator);
        match count {
            0 => 0,
            _ if is_operand => self.stack.pop().unwrap_or(0),
            _ => self.list_node_add(NodeKind::Chain, first, expression.children_start),
        }
    }

    /// Pushes the expression that stands whole here, the chain's last operand.
    #[inline]
    fn standalone_expression_push(&mut self, expression: &ExpressionRead) {
        let context = Context { statement: expression.place.statement, ..expression.context };
        let whole = if context.takes_type() {
            self.function_operand_read(context)
        } else {
            self.bounded_operand_read(|parser| parser.standalone_expression_read(context))
        };
        if whole != 0 {
            self.stack.push(whole);
        }
    }

    /// Pushes the chain's next operand with the prefix operators before it, or a nullary operator; whether an operator
    /// may follow.
    #[inline]
    fn next_operand_push(&mut self, expression: &mut ExpressionRead) -> bool {
        let may_operate = matches!(self.kind_here(), TokenKind::Symbol | TokenKind::Dot | TokenKind::Not);
        let (tree_start, stack_start) = (self.tree_position(), self.stack.len());
        while may_operate && (self.kind_here() == TokenKind::Not || (self.is_operator(0) && !self.is_spaced_right(0))) {
            self.prefix_operator_push();
        }
        if self.limit_reached {
            self.stack.truncate(stack_start);
            let skipped = self.deep_operand_skip(tree_start);
            if skipped != 0 {
                self.stack.push(skipped);
            }
            return false;
        }
        if may_operate && self.is_operator(0) {
            let operator = self.operator_read(Fixity::Nullary);
            self.stack.push(operator);
            return true;
        }
        let is_first = self.stack.len() == expression.children_start;
        if !is_first && self.kind_here() == TokenKind::Fn && expression.context.takes_function() {
            let context = if expression.context.takes_type() { expression.context } else { TYPE };
            let function = self.function_operand_read(context);
            if function != 0 {
                self.stack.push(function);
            }
            return false;
        }
        if !self.operand_starts(0, expression.place) && !self.mut_operand_starts(expression.children_start) {
            if !is_first {
                if self.is_form_operand(expression.context) {
                    return self.form_operand_push(expression.context);
                }
                self.missing_operand_report("an operand");
            }
            return false;
        }
        let mut operand = self.placed_operand_read(expression.place);
        let mut ends_chain = false;
        if let Some(items) = expression.tested_items.take() {
            if self.names_whole(operand) {
                operand = self.whole_pattern_read(operand, |parser| parser.operand_read(OPERAND));
                self.tested_name_report();
            }
            self.named_items_place(items, ItemPlace::Tested);
        } else if self.names_whole(operand) && self.is_whole_value(expression) {
            let pattern = Context { assigns: Assigns::Never, bindings: false, statement: false, ..expression.place };
            operand = self.whole_pattern_read(operand, |parser| parser.expression_read(pattern));
            ends_chain = true;
        }
        if operand == 0 {
            return false;
        }
        self.stack.push(operand);
        !ends_chain
    }

    /// Whether a control form or a block with a value stands here behind an operator, R-061. A form a program declares
    /// stands there in parentheses, since a name behind an operator is an operand.
    #[cold]
    fn is_form_operand(&self, context: Context) -> bool {
        let kind = self.kind_here();
        let is_whole_value = context.standalone == Standalone::All;
        if matches!(kind, TokenKind::BraceOpen | TokenKind::BracketOpen | TokenKind::Block | TokenKind::Asm)
            || kind == TokenKind::With
        {
            return is_whole_value;
        }
        let opens_form = matches!(kind, TokenKind::If | TokenKind::For | TokenKind::While | TokenKind::Unroll)
            || matches!(kind, TokenKind::Tail | TokenKind::Switch | TokenKind::Loop | TokenKind::Quote)
            || (kind == TokenKind::At && self.mark_starts(0));
        opens_form && !context.takes_type() && (is_whole_value || context.in_ends || !context.whole_patterns)
    }

    /// Pushes the form behind an operator, the last operand of its chain where the chain is a whole value. Where a block
    /// follows the chain, as behind a condition, the form stands in parentheses, R-270. Whether an operator may follow.
    #[cold]
    fn form_operand_push(&mut self, context: Context) -> bool {
        if context.standalone != Standalone::All {
            let form = self.head_form_read();
            self.stack.push(form);
            return true;
        }
        let form = self.operand_read(Context { statement: false, assigns: Assigns::Never, ..context });
        self.stack.push(form);
        self.operator_after_block_report(context)
    }

    /// A form in the head of another, reported, since its block would read as the one that follows the head, R-270.
    #[cold]
    fn head_form_read(&mut self) -> u32 {
        let reported = self.tree.diagnostics.len();
        let form = self.operand_read(Context { standalone: Standalone::All, ..FORM });
        let is_whole = self.tree.diagnostics.len() == reported && self.head_goes_on();
        self.parentheses_report(form, "a form in the head of another stands in parentheses", is_whole);
        form
    }

    /// Whether a form goes on here behind another in its head, with its block or with more of its operand.
    fn head_goes_on(&self) -> bool {
        let follows = [TokenKind::BraceOpen, TokenKind::BracketOpen, TokenKind::Limit, TokenKind::Colon];
        follows.contains(&self.kind_here()) || self.infix_operator_starts(FORM)
    }

    /// Reports `form`, which reads as one operand only in the parentheses that the fix writes.
    #[cold]
    fn parentheses_report(&mut self, form: u32, message: &str, is_certain: bool) {
        if !self.is_report_due() {
            return;
        }
        let range = self.tree.byte_range(NodeIndex(form));
        let at = |offset: u32| Span::new(self.file, offset, offset);
        let applicability = if is_certain { Applicability::Certain } else { Applicability::Suggested };
        let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
            .with_primary(Span::new(self.file, range.start, range.end), "ends in a block")
            .with_help("write it in parentheses")
            .with_edit(applicability, at(range.start), "(")
            .with_edit(applicability, at(range.end), ")");
        self.tree.diagnostics.push(diagnostic);
    }

    /// Reports an operator, a call or a member behind the `}` that ends the operand pushed last, the last of its chain,
    /// R-061. Of these only an infix operator may stand on a later line. Whether there is one, so that the chain is
    /// read on as the parentheses would have it.
    #[cold]
    fn operator_after_block_report(&mut self, context: Context) -> bool {
        let Some(&form) = self.stack.last() else { return false };
        let is_infix = self.infix_operator_starts(context);
        let is_postfix = !self.is_spaced_left(0) && self.is_spaced_right(0) && self.is_operator(0);
        let is_quote = self.tree.kind(NodeIndex(form)) == NodeKind::Quote;
        if !(is_quote || self.tree.ends_in_block(NodeIndex(form))) || !(is_infix || is_postfix || self.suffix_starts())
        {
            return false;
        }
        let is_followed = self.operand_starts(1, OPERAND) || self.standalone_expression_starts(1, context);
        let is_certain = !is_infix || is_followed;
        self.parentheses_report(form, "a form that ends in a block is no left operand", is_certain);
        true
    }

    /// Whether the operand just read is the name of a `name @ pattern`. An `@` that touches the word behind it is a mark's
    /// only where the name before it opens a form, `f @trace("a") { }`, and is never read as an operand there.
    #[inline]
    fn names_whole(&self, operand: u32) -> bool {
        self.kind_here() == TokenKind::At && self.tree.kinds.get(operand as usize) == Some(&NodeKind::Identifier)
    }

    /// Whether the operand just read starts a whole pattern of the chain: the chain itself or a field's value.
    fn is_whole_value(&self, expression: &ExpressionRead) -> bool {
        let children_before = self.stack.len() - expression.children_start;
        let is_field_value = expression.context.assigns == Assigns::Field
            && expression.place.assigns == Assigns::Never
            && children_before == 2;
        expression.context.whole_patterns && (children_before == 0 || is_field_value)
    }

    /// The `@ pattern` after its `name`, one pattern that `read` takes, R-212.
    fn whole_pattern_read<Read>(&mut self, name: u32, read: Read) -> u32
    where
        Read: FnOnce(&mut Self) -> u32,
    {
        let first = self.node_first_token(name);
        self.token_take();
        let pattern = self.bounded_operand_read(|parser| parser.nested_read(read));
        if pattern == 0 {
            self.expected_report("a pattern after `@`");
        }
        let whole = self.node_add(NodeKind::WholePattern, first, [name, pattern]);
        self.tree.named_items.push(NamedItem { node: NodeIndex(whole), place: ItemPlace::Value });
        whole
    }

    /// Pushes the postfix operators here and the assignment or the infix operator after them; false where the chain
    /// ends.
    #[inline]
    fn next_operator_push(&mut self, expression: &mut ExpressionRead) -> bool {
        while !self.is_spaced_left(0) && self.is_spaced_right(0) && self.is_operator(0) {
            let operator = self.operator_read(Fixity::Postfix);
            self.stack.push(operator);
        }
        let place = &mut expression.place;
        if place.assigns != Assigns::Never && self.assignment_starts(*place, expression.children_start) {
            place.standalone = if place.assigns == Assigns::Form { Standalone::None } else { Standalone::All };
            place.assigns = Assigns::Never;
            // The assignment ends the statement with its own `;`, not the form that is its value.
            place.statement = false;
        } else if !self.infix_operator_starts(*place) {
            return false;
        }
        if self.kind_here() == TokenKind::Is {
            expression.tested_items = Some(self.tree.named_items.len());
        }
        let operator = self.operator_read(Fixity::Infix);
        self.stack.push(operator);
        true
    }

    /// Whether an infix operator stands here that `place` does not end at.
    #[inline]
    fn infix_operator_starts(&self, place: Context) -> bool {
        match self.kind_here() {
            TokenKind::And => !place.and_ends,
            TokenKind::Or => !place.or_ends,
            TokenKind::Is => true,
            TokenKind::In => !place.in_ends,
            TokenKind::Symbol | TokenKind::Dot => {
                self.is_spaced_left(0) == self.is_spaced_right(0) && self.is_operator(0)
            }
            _ => false,
        }
    }

    /// Pushes a prefix operator. Touching on both sides makes it infix, R-257, and an infix operator here has no left
    /// operand. Joined `*` and `&` are one token of an operator each, so each is a level of nesting, as is any other
    /// operator; the level of `&mut` is its `mut`'s.
    fn prefix_operator_push(&mut self) {
        if self.kind_here() == TokenKind::Symbol && !self.is_spaced_left(0) {
            self.expected_report("an operand");
        }
        let symbol = self.text_ahead(0);
        let is_joined = symbol.iter().all(|byte| matches!(byte, b'*' | b'&'));
        let symbol_count = if is_joined { symbol.len() } else { 1 };
        let operator = self.operator_read(Fixity::Prefix);
        self.stack.push(operator);
        let level_count = symbol_count - usize::from(self.kind_here() == TokenKind::Mut);
        for _ in 0..level_count {
            if !self.nesting_deepen() {
                return;
            }
        }
    }

    /// An operand with what its place in a chain adds: a `let` entry, a `T: Shape`, or `mut` after an operator.
    fn placed_operand_read(&mut self, context: Context) -> u32 {
        let first = self.token_ahead(0);
        match self.kind_here() {
            TokenKind::Let => self.let_condition_read(),
            TokenKind::Mut => {
                self.bounded_operand_read(|parser| parser.nested_read(|parser| parser.mut_operand_read(context)))
            }
            _ => {
                let operand = self.operand_read(context);
                if !context.memberships || operand == 0 || !self.token_take_if(TokenKind::Colon) {
                    return operand;
                }
                let shape = self.expression_read(SHAPE);
                if shape == 0 {
                    self.expected_report("a shape");
                }
                self.node_add(NodeKind::Named, first, [operand, shape])
            }
        }
    }

    /// `mut` right after a symbol operator of the chain from `children_start`, `&mut x` and `*mut T`.
    fn mut_operand_starts(&self, children_start: usize) -> bool {
        self.kind_here() == TokenKind::Mut && self.is_operator_before() && self.stack.len() > children_start
    }

    /// `mut` and what it stands before, `x` or, in `*mut *T`, a chain of prefix operators and their operand.
    fn mut_operand_read(&mut self, context: Context) -> u32 {
        let first = self.token_take();
        let inner = self.prefixed_operand_read("an operand after `mut`", context);
        self.node_add(NodeKind::Mut, first, [inner, 0])
    }

    /// An operand or a chain of prefix operators before one, `*mut u8`, which no infix operator goes on.
    fn prefixed_operand_read(&mut self, what: &str, context: Context) -> u32 {
        let first = self.token_ahead(0);
        let children_start = self.stack.len();
        while self.is_operator(0) && !self.is_spaced_right(0) {
            self.prefix_operator_push();
        }
        let context = Context { clauses: context.clauses, ..OPERAND };
        let operand = if self.mut_operand_starts(children_start) {
            self.nested_read(|parser| parser.mut_operand_read(context))
        } else {
            self.operand_read(context)
        };
        if operand == 0 {
            self.missing_operand_report(what);
        }
        if self.stack.len() == children_start {
            return operand;
        }
        if operand != 0 {
            self.stack.push(operand);
        }
        self.list_node_add(NodeKind::Chain, first, children_start)
    }

    /// A function literal after an operator, the last operand of its chain: one without braces stands in parentheses
    /// there, R-219.
    fn function_operand_read(&mut self, context: Context) -> u32 {
        let function = self.operand_read(context);
        let body = match self.tree.kinds.get(function as usize) {
            Some(NodeKind::Function) => {
                let [_, slots_end] = self.tree.data[function as usize];
                self.tree.extra[slots_end as usize - 1]
            }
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

    /// Whether the token here assigns in this place, the chain so far from `children_start` its left side. `=` and
    /// R-116's compound assignments are the statement's own, never operators, so R-257's spacing does not read them.
    fn assignment_starts(&self, context: Context, children_start: usize) -> bool {
        let text = self.text_ahead(0);
        if self.kind_here() != TokenKind::Symbol || !is_assignment(text) {
            return false;
        }
        let left = self.stack.get(children_start).map(|&node| self.tree.kind(NodeIndex(node)));
        let is_one_operand = self.stack.len() == children_start + 1;
        match context.assigns {
            Assigns::Never => false,
            Assigns::Statement => true,
            // A `let` alone keeps its `=` as the mistake for `:=`; after its chain the checker names the assignment.
            Assigns::Form => text == b"=" && !(is_one_operand && left == Some(NodeKind::LetOperand)),
            Assigns::Field => {
                let names_field = matches!(left, Some(NodeKind::Identifier | NodeKind::EnumLiteral));
                text == b"=" && names_field && is_one_operand
            }
        }
    }

    /// A symbol run at `offset` that is an operator: an assignment is none, R-116, R-269.
    #[inline]
    fn is_operator(&self, offset: usize) -> bool {
        match self.kind_ahead(offset) {
            TokenKind::Symbol => !is_assignment(self.text_ahead(offset)),
            TokenKind::Dot => self.in_operator_name && self.operator_length(offset) == 2,
            _ => false,
        }
    }

    /// The tokens of the operator at `offset`: two for a name's `.+`, which the checker reports, R-192.
    fn operator_length(&self, offset: usize) -> usize {
        let dotted = self.in_operator_name
            && self.kind_ahead(offset) == TokenKind::Dot
            && self.kind_ahead(offset + 1) == TokenKind::Symbol
            && self.touches_previous(offset + 1);
        1 + usize::from(dotted)
    }

    fn is_operator_before(&self) -> bool {
        let previous = TokenIndex(self.token_before());
        self.tree.tokens.kind(previous) == TokenKind::Symbol
            && !is_assignment(self.tree.tokens.text(previous, self.source))
    }

    fn operator_read(&mut self, fixity: Fixity) -> u32 {
        let length = self.operator_length(0);
        let first = self.token_take();
        if length == 2 {
            self.token_take();
        }
        self.node_add(NodeKind::Operator, first, [fixity as u32, 0])
    }

    /// A hole of an operator's name, an operand and never a form's word.
    fn is_operator_hole(&self, offset: usize) -> bool {
        self.in_operator_name && self.text_ahead(offset) == b"_"
    }

    /// A name, which no reserved word of R-122 is.
    fn is_name(&self, offset: usize) -> bool {
        self.kind_ahead(offset) == TokenKind::Identifier
    }

    /// The token at `offset` is spaced from the one before and starts what a form's word stands before: an operand, a
    /// `let`, a `limit` clause, or a `{` where blocks may stand.
    fn form_continues_with(&self, offset: usize, context: Context) -> bool {
        !self.touches_previous(offset)
            && match self.kind_ahead(offset) {
                TokenKind::Let | TokenKind::Limit => true,
                // A word of the form, as `in` and `else`, which start no expression, are.
                TokenKind::With => false,
                TokenKind::Symbol => {
                    !self.is_spaced_right(offset) && self.is_operator(offset) && !self.is_postfix_operator(offset)
                }
                _ => self.operand_starts(offset, context) || self.standalone_expression_starts(offset, context),
            }
    }

    /// Whether an expression that stands whole starts at `offset` where `context` takes one.
    fn standalone_expression_starts(&self, offset: usize, context: Context) -> bool {
        let all = context.standalone == Standalone::All;
        match self.kind_ahead(offset) {
            // A leading word, R-270: a name where a statement or a value starts that a form goes on after.
            TokenKind::Identifier => {
                let names_whole = context.whole_patterns && self.kind_ahead(offset + 1) == TokenKind::At;
                all && !names_whole && !self.is_operator_hole(offset) && self.form_continues_with(offset + 1, NORMAL)
            }
            TokenKind::If
            | TokenKind::For
            | TokenKind::While
            | TokenKind::Unroll
            | TokenKind::Tail
            | TokenKind::With
            | TokenKind::Switch
            | TokenKind::Loop => all || context.standalone == Standalone::Reserved,
            TokenKind::Fn => all || matches!(context.standalone, Standalone::Function | Standalone::FunctionType),
            TokenKind::Block | TokenKind::Quote | TokenKind::Asm | TokenKind::BraceOpen | TokenKind::BracketOpen => all,
            TokenKind::At => all && self.mark_starts(offset),
            _ => false,
        }
    }

    /// Whether the `@` at `offset` is a mark's, whose name touches it, R-073, and not that of a `name @ pattern`.
    fn mark_starts(&self, offset: usize) -> bool {
        let name = self.kind_ahead(offset + 1);
        (name == TokenKind::Identifier || name.is_keyword()) && self.touches_previous(offset + 1)
    }

    /// Whether an operand of a chain starts at `offset`, a prefix operator before it included.
    fn operand_starts(&self, offset: usize, context: Context) -> bool {
        match self.kind_ahead(offset) {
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
            TokenKind::Dot if !self.is_operator(offset) => {
                let next = self.kind_ahead(offset + 1);
                next == TokenKind::BraceOpen
                    || next == TokenKind::Identifier
                    || next.is_keyword()
                    || next == TokenKind::Number && self.touches_previous(offset + 1)
            }
            TokenKind::Symbol | TokenKind::Dot => self.is_operator(offset) && !self.is_spaced_right(offset),
            _ => false,
        }
    }

    /// An operand: a primary and what follows it touching, members, calls, indexes and literals, or, where `context`
    /// takes one, an expression that stands whole and so takes no suffix. A primary that holds others is one level of
    /// nesting and each suffix one more, R-378's bound; past it the operand goes to `deep_operand_skip`.
    fn operand_read(&mut self, context: Context) -> u32 {
        self.bounded_operand_read(|parser| {
            if context.standalone != Standalone::None && parser.standalone_expression_starts(0, context) {
                return parser.standalone_expression_read(context);
            }
            let primary = parser.primary_operand_read(context);
            if primary == 0 || parser.limit_reached { primary } else { parser.suffixes_read(primary) }
        })
    }

    /// Parses an operand, its levels of nesting closed after it, or `deep_operand_skip` where they pass the bound.
    fn bounded_operand_read(&mut self, parse: impl FnOnce(&mut Self) -> u32) -> u32 {
        let start = self.tree_position();
        let depth = self.depth;
        let node = parse(self);
        self.depth = depth;
        if self.limit_reached { self.deep_operand_skip(start) } else { node }
    }

    /// Whether a suffix touches the operand before it: `.`, `(`, `[`, or a postfix operator a `.` continues.
    fn suffix_starts(&self) -> bool {
        match self.kind_here() {
            TokenKind::Dot => self.touches_previous(0) && !self.is_operator(0),
            TokenKind::ParenOpen | TokenKind::BracketOpen => self.touches_previous(0),
            TokenKind::Symbol => self.is_postfix_operator(0),
            _ => false,
        }
    }

    /// An operator a `.` touches, postfix after an operand whatever stands on its left, R-257.
    fn is_postfix_operator(&self, offset: usize) -> bool {
        self.kind_ahead(offset + 1) == TokenKind::Dot && self.touches_previous(offset + 1) && self.is_operator(offset)
    }

    /// The suffixes after `node`, each one level deeper, kept for `operand_read` to restore.
    fn suffixes_read(&mut self, mut node: u32) -> u32 {
        while self.suffix_starts() && self.nesting_deepen() {
            node = match self.kind_here() {
                TokenKind::Dot => self.dot_suffix_read(node),
                TokenKind::ParenOpen => self.call_read(node),
                TokenKind::BracketOpen => self.index_read(node),
                _ => {
                    let first = self.node_first_token(node);
                    let operator = self.operator_read(Fixity::Postfix);
                    self.node_add(NodeKind::Postfix, first, [node, operator])
                }
            };
        }
        node
    }

    /// What a `.` starts after `object`: `.{ ... }`, `.(_ + _)`, `.(value)`, `.name` or `.0`.
    #[inline]
    fn dot_suffix_read(&mut self, object: u32) -> u32 {
        let first = self.node_first_token(object);
        self.token_take();
        match self.kind_here() {
            TokenKind::BraceOpen => {
                let items = self.literal_items_read();
                self.node_add(NodeKind::Literal, first, [object, items])
            }
            TokenKind::ParenOpen if self.operator_name_starts(0) => {
                let name = self.operator_name_read();
                self.node_add(NodeKind::MemberOperator, first, [object, name])
            }
            TokenKind::ParenOpen => {
                self.token_take();
                let value = self.expression_read(NORMAL);
                if value == 0 {
                    self.expected_report("a value to convert");
                }
                self.closer_read(TokenKind::ParenClose, "`)`");
                self.node_add(NodeKind::Convert, first, [object, value])
            }
            TokenKind::Number => {
                let field = self.token_take();
                self.number_check(field, NumberPlace::Member);
                self.node_add(NodeKind::Member, first, [object, 0])
            }
            kind => {
                if kind == TokenKind::Identifier || kind.is_keyword() {
                    self.token_take();
                } else {
                    self.expected_report("a field name");
                }
                self.node_add(NodeKind::Member, first, [object, 0])
            }
        }
    }

    /// `callee(arguments)`: a variant's payload is what the variant is, any other's argument only resolution reads.
    #[inline]
    fn call_read(&mut self, callee: u32) -> u32 {
        let first = self.node_first_token(callee);
        let items = self.tree.named_items.len();
        let arguments =
            self.bracketed_list_read(NodeKind::ArgumentList, TokenKind::ParenClose, ListItem::Argument).node;
        if self.tree.kind(NodeIndex(callee)) != NodeKind::EnumLiteral {
            self.named_items_place(items, ItemPlace::Unresolved);
        }
        self.node_add(NodeKind::Call, first, [callee, arguments])
    }

    /// `object[index]`.
    #[inline]
    fn index_read(&mut self, object: u32) -> u32 {
        let first = self.node_first_token(object);
        let items = self.tree.named_items.len();
        let arguments = self.bracketed_list_read(NodeKind::ArgumentList, TokenKind::BracketClose, ListItem::Index).node;
        self.named_items_place(items, ItemPlace::Unresolved);
        self.node_add(NodeKind::Index, first, [object, arguments])
    }

    fn closer_read(&mut self, close: TokenKind, what: &str) {
        if !self.token_take_if(close) {
            self.expected_report(what);
        }
    }

    /// An expression that stands whole, `standalone_expression_starts` having found one.
    fn standalone_expression_read(&mut self, context: Context) -> u32 {
        self.nested_read(|parser| match parser.kind_here() {
            TokenKind::BracketOpen => parser.capture_block_read(),
            TokenKind::BraceOpen => parser.block_read(StatementsOf::Block),
            TokenKind::At => parser.marked_block_read(),
            TokenKind::Fn => parser.function_read(context.standalone != Standalone::FunctionType),
            TokenKind::Switch => parser.switch_read(),
            TokenKind::Loop => parser.loop_read(),
            TokenKind::Block => parser.labeled_block_read(),
            TokenKind::Quote => parser.quote_read(),
            TokenKind::Asm => parser.asm_read(),
            _ => parser.worded_form_read(context),
        })
    }

    /// `[captures] { ... }`.
    fn capture_block_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let captures = self.bracketed_list_read(NodeKind::CaptureList, TokenKind::BracketClose, ListItem::Capture).node;
        let block = self.required_block_read();
        self.node_add(NodeKind::CaptureBlock, first, [captures, block])
    }

    /// `@mark { ... }`.
    fn marked_block_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let annotations = self.annotations_read();
        if !annotations.marks_only {
            self.expected_report("a block the marks alone stand before");
        }
        let block = self.required_block_read();
        self.node_add(NodeKind::Annotated, first, [annotations.node, block])
    }

    /// `block:name { ... }`.
    fn labeled_block_read(&mut self) -> u32 {
        let first = self.token_take();
        let label = self.label_read();
        if label == 0 {
            self.expected_report("`:` and the block's label");
        }
        let block = self.required_block_read();
        self.node_add(NodeKind::LabeledBlock, first, [label, block])
    }

    /// `quote { ... }`.
    fn quote_read(&mut self) -> u32 {
        let first = self.token_take();
        self.quotes_open += 1;
        let block = if self.kind_here() == TokenKind::BraceOpen {
            self.block_read(StatementsOf::Quote)
        } else {
            self.required_block_read()
        };
        self.quotes_open -= 1;
        self.node_add(NodeKind::Quote, first, [block, 0])
    }

    /// The first part of an operand, before its suffixes.
    fn primary_operand_read(&mut self, context: Context) -> u32 {
        match self.kind_here() {
            TokenKind::Identifier => self.leaf_add(NodeKind::Identifier),
            TokenKind::Number => self.number_read(),
            TokenKind::String | TokenKind::StringUnterminated => self.leaf_add(NodeKind::String),
            TokenKind::PrefixedString | TokenKind::PrefixedStringUnterminated => {
                self.leaf_add(NodeKind::PrefixedString)
            }
            TokenKind::Character | TokenKind::CharacterUnterminated => self.leaf_add(NodeKind::Character),
            TokenKind::True | TokenKind::False => self.leaf_add(NodeKind::Boolean),
            TokenKind::Invalid | TokenKind::InvalidUtf8 | TokenKind::TooLarge => self.leaf_add(NodeKind::Error),
            TokenKind::Dot if self.kind_ahead(1) == TokenKind::BraceOpen => self.nested_read(Self::literal_read),
            TokenKind::Dot if self.kind_ahead(1) == TokenKind::Number && self.touches_previous(1) => {
                self.number_with_dot_read()
            }
            TokenKind::Dot => self.enum_literal_read(),
            TokenKind::ParenOpen => self.nested_read(Self::parenthesized_read),
            TokenKind::Dollar => self.compile_time_name_read(),
            TokenKind::Struct | TokenKind::Union | TokenKind::Enum => {
                self.nested_read(|parser| parser.type_body_read(context))
            }
            _ if self.distinct_starts(0) => self.nested_read(|parser| parser.distinct_type_read(context)),
            TokenKind::Scope => self.nested_read(Self::scope_value_read),
            _ => {
                self.expected_report("an expression");
                0
            }
        }
    }

    /// `.{ ... }`, a literal of the type its place gives.
    fn literal_read(&mut self) -> u32 {
        let first = self.token_take();
        let items = self.literal_items_read();
        self.node_add(NodeKind::Literal, first, [0, items])
    }

    /// `.name`.
    fn enum_literal_read(&mut self) -> u32 {
        let first = self.token_take();
        if self.kind_here() == TokenKind::Identifier || self.kind_here().is_keyword() {
            self.token_take();
        } else {
            self.expected_report("a name or `{`");
        }
        self.node_add(NodeKind::EnumLiteral, first, [0, 0])
    }

    /// `$name`.
    fn compile_time_name_read(&mut self) -> u32 {
        let first = self.token_take();
        let name = if self.is_touching(TokenKind::Identifier) {
            self.leaf_add(NodeKind::Identifier)
        } else {
            self.expected_report("a name touching the `$`");
            0
        };
        self.node_add(NodeKind::CompileTime, first, [name, 0])
    }

    /// Reports a `$` here outside a `quote`, where a label or a bound splices no operand, R-268, R-284.
    fn unquoted_splice_report(&mut self, what: &str) {
        if self.kind_here() == TokenKind::Dollar && self.quotes_open == 0 {
            self.expected_report(&format!("{what}, a `$` one standing only inside a `quote`"));
        }
    }

    /// `:name` touching a `loop`, `block` or form's word, or `:$name` inside a `quote` alone, where it places the
    /// label an operand names, R-284; a reserved word there is an error and passed over.
    fn label_read(&mut self) -> u32 {
        if !self.label_stands(0) {
            return 0;
        }
        self.token_take();
        if self.kind_here() == TokenKind::Dollar {
            self.unquoted_splice_report("a label");
            return self.compile_time_name_read();
        }
        if self.is_name(0) {
            return self.leaf_add(NodeKind::Identifier);
        }
        self.expected_report("a label");
        self.token_take();
        0
    }

    /// Whether the `:` of a label stands at `offset`, touching what is before it and its name.
    fn label_stands(&self, offset: usize) -> bool {
        let is_touching = self.touches_previous(offset) && self.touches_previous(offset + 1);
        if self.kind_ahead(offset) != TokenKind::Colon || !is_touching {
            return false;
        }
        if self.kind_ahead(offset + 1) == TokenKind::Dollar {
            return self.is_name(offset + 2) && self.touches_previous(offset + 2);
        }
        self.is_name(offset + 1) || self.kind_ahead(offset + 1).is_keyword()
    }

    /// `(expression)`, a tuple, or an operator's name.
    fn parenthesized_read(&mut self) -> u32 {
        if self.operator_name_starts(0) {
            return self.operator_name_read();
        }
        if self.kind_ahead(1) == TokenKind::ParenClose {
            // `void`'s value is `.{}`, R-213: `()` is no value and no type.
            let first = self.token_take();
            self.expected_report("an expression");
            self.token_take();
            return self.node_add(NodeKind::Tuple, first, [0, 0]);
        }
        let item =
            if self.in_clause && !self.is_tuple_here() { ListItem::Alternatives } else { ListItem::TupleElement };
        let List { node, commas } = self.bracketed_list_read(NodeKind::Tuple, TokenKind::ParenClose, item);
        let [elements_start, elements_end] = self.tree.data[node as usize];
        if commas == 0 && elements_end - elements_start == 1 {
            let inner = self.tree.extra[elements_start as usize];
            if inner != 0 && self.tree.kinds[inner as usize] != NodeKind::Error {
                self.tree.kinds[node as usize] = NodeKind::Paren;
                self.tree.data[node as usize] = [inner, 0];
                self.tree.extra.truncate(elements_start as usize);
            }
        }
        node
    }

    /// Whether a `,` stands between the `(` here and its `)`, so that a `name: T` within is an element's and no
    /// membership test. Read in clauses alone and once for each level of parentheses, which `NESTING_MAX` bounds.
    fn is_tuple_here(&self) -> bool {
        let mut depth: u32 = 0;
        for position in self.position + 1..self.significant.len() {
            match self.tree.tokens.kind(TokenIndex(self.significant[position])) {
                TokenKind::Comma if depth == 0 => return true,
                TokenKind::Semicolon if depth == 0 => return false,
                kind if kind.opens_bracket() => depth += 1,
                kind if kind.closes_bracket() && depth == 0 => return false,
                kind if kind.closes_bracket() => depth -= 1,
                _ => {}
            }
        }
        false
    }

    /// Whether the `(` at `offset` opens an operator's name: holes `_`, symbols, words and brackets, never a
    /// literal, a `,` or a `(`, with a hole beside something that is not a name, or one symbol alone, `(..)`.
    fn operator_name_starts(&self, offset: usize) -> bool {
        let mut depth: u32 = 0;
        let mut has_hole = false;
        let mut has_more_than_names = false;
        let mut position = offset + 1;
        loop {
            match self.kind_ahead(position) {
                TokenKind::ParenClose if depth == 0 => break,
                TokenKind::Identifier => {
                    has_hole |= self.text_ahead(position) == b"_";
                    // A leading word beside a hole, `(clamp _ to _)`, which no expression writes, R-192, R-270.
                    has_more_than_names |= position > offset + 1
                        && self.kind_ahead(position - 1) == TokenKind::Identifier
                        && self.text_ahead(offset + 1) != b"_";
                }
                TokenKind::BraceOpen | TokenKind::BracketOpen => {
                    depth += 1;
                    has_more_than_names = true;
                }
                TokenKind::BraceClose | TokenKind::BracketClose if depth == 0 => return false,
                TokenKind::BraceClose | TokenKind::BracketClose => depth -= 1,
                TokenKind::ColonEqual if self.is_let_of_name(offset, position) => has_more_than_names = true,
                TokenKind::Colon if self.is_label_of_name(position) || self.is_body_of_name(offset, position) => {
                    has_more_than_names = true;
                }
                // The words are those of `language/core`'s operators and forms, R-122.
                TokenKind::Symbol
                | TokenKind::Dot
                | TokenKind::Let
                | TokenKind::If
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
                | TokenKind::Limit => has_more_than_names = true,
                _ => return false,
            }
            position += 1;
        }
        let is_one_symbol = position == offset + 2 && self.kind_ahead(offset + 1) == TokenKind::Symbol;
        (has_hole && has_more_than_names) || is_one_symbol
    }

    /// Whether the `:=` at `position` is the one of `let _ := _` in the name opened at `offset`, which stands behind a
    /// form's word, `(if let _ := _ {_})`, or is the whole of `(let _ := _ else {_})`.
    fn is_let_of_name(&self, offset: usize, position: usize) -> bool {
        if position <= offset + 2 || self.kind_ahead(position - 2) != TokenKind::Let {
            return false;
        }
        if self.text_ahead(position - 1) != b"_" || self.text_ahead(position + 1) != b"_" {
            return false;
        }
        let follows_word = position > offset + 3;
        follows_word || self.is_else_of_name(position + 2)
    }

    /// Whether ` else {_})` from `position` ends the name `(let _ := _ else {_})`.
    fn is_else_of_name(&self, position: usize) -> bool {
        self.kind_ahead(position) == TokenKind::Else
            && self.kind_ahead(position + 1) == TokenKind::BraceOpen
            && self.text_ahead(position + 2) == b"_"
            && self.kind_ahead(position + 3) == TokenKind::BraceClose
            && self.kind_ahead(position + 4) == TokenKind::ParenClose
    }

    /// Whether the `:` at `position` opens the label of a form's word, `(for:_ _ in _ {_})`, touching on both sides,
    /// never a field's `:`.
    fn is_label_of_name(&self, position: usize) -> bool {
        matches!(self.kind_ahead(position - 1), TokenKind::For | TokenKind::While)
            && self.touches_previous(position)
            && self.touches_previous(position + 1)
            && self.text_ahead(position + 1) == b"_"
    }

    /// Whether the `:` at `position` is the one before the statement that ends the form named at `offset`, `(if _: _)`.
    fn is_body_of_name(&self, offset: usize, position: usize) -> bool {
        position > offset + 2
            && self.text_ahead(position - 1) == b"_"
            && self.text_ahead(position + 1) == b"_"
            && self.kind_ahead(position + 2) == TokenKind::ParenClose
    }

    /// The count of words and holes from a leading word to the `)`, `None` where another token stands among them, and at
    /// a `limit`, whose clause has words of its own, R-067.
    fn words_to_paren_close(&self) -> Option<usize> {
        if self.kind_ahead(0) != TokenKind::Identifier || self.text_ahead(0) == b"_" {
            return None;
        }
        let is_word =
            |kind: TokenKind| kind == TokenKind::Identifier || (kind.is_keyword() && kind != TokenKind::Limit);
        let count = (0..).take_while(|&offset| is_word(self.kind_ahead(offset))).count();
        (self.kind_ahead(count) == TokenKind::ParenClose).then_some(count)
    }

    /// `let _ := _ else {_}`, the one operator name that is a statement, R-275, `is_let_of_name` having found it.
    fn let_else_name_read(&mut self) -> u32 {
        let binding = self.let_condition_read();
        if self.token_take_if(TokenKind::Else) {
            self.required_block_read();
        }
        binding
    }

    /// An operator's name, the expression or assignment its use would be with holes for operands, `(_[_] = _)`, R-192:
    /// read as one, so what no use could match is reported, and kept as one leaf. A name of words alone is the
    /// checker's to refuse, with the forms that work.
    fn operator_name_read(&mut self) -> u32 {
        let first = self.token_take();
        if let Some(count) = self.words_to_paren_close() {
            for _ in 0..=count {
                self.token_take();
            }
            return self.node_add(NodeKind::OperatorName, first, [0, 0]);
        }
        let start = self.tree_position();
        let outer = std::mem::replace(&mut self.in_operator_name, true);
        let mut pattern =
            if self.kind_here() == TokenKind::Let { self.let_else_name_read() } else { self.expression_read(NORMAL) };
        let assigns = pattern != 0 && self.tree.kind(NodeIndex(pattern)) != NodeKind::Form;
        if assigns && self.symbol_take_if(b"=") {
            pattern = self.expression_read(NORMAL);
        }
        if pattern == 0 {
            self.expected_report("an operator's operand");
        } else if self.kind_here() != TokenKind::ParenClose {
            self.expected_report("`)`");
        }
        self.in_operator_name = outer;
        self.list_item_rest_skip(TokenKind::ParenClose);
        self.token_take_if(TokenKind::ParenClose);
        self.nodes_drop_since(start);
        self.node_add(NodeKind::OperatorName, first, [0, 0])
    }

    /// The items of a `.{ }`. A `..base` beside a named field is no item: a struct names its fields, R-118, and takes
    /// none from another value. A `..` alone is a pattern's rest, R-212.
    fn literal_items_read(&mut self) -> u32 {
        let list = self.bracketed_list_read(NodeKind::ItemList, TokenKind::BraceClose, ListItem::Initializer).node;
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

    /// `(parameters)` touching what stands before it, 0 for none.
    fn touching_parameters_read(&mut self) -> u32 {
        if !self.is_touching(TokenKind::ParenOpen) {
            return 0;
        }
        self.bracketed_list_read(NodeKind::ParameterList, TokenKind::ParenClose, ListItem::Parameter).node
    }

    /// `(arguments)` touching what stands before it, 0 for none.
    fn touching_arguments_read(&mut self) -> u32 {
        if !self.is_touching(TokenKind::ParenOpen) {
            return 0;
        }
        self.bracketed_list_read(NodeKind::ArgumentList, TokenKind::ParenClose, ListItem::Argument).node
    }

    /// A bracketed list from its opener to `close`, items split by `,`, a trailing one allowed. A bad item is skipped
    /// to the next `,` or the closer as an `Error` node.
    fn bracketed_list_read(&mut self, kind: NodeKind, close: TokenKind, item: ListItem) -> List {
        let first = self.token_take();
        let children_start = self.stack.len();
        let mut commas: u32 = 0;
        while !self.token_take_if(close) {
            let start = self.position;
            self.list_item_push(item, commas);
            if self.token_take_if(TokenKind::Comma) {
                commas += 1;
                continue;
            }
            if self.token_take_if(close) {
                break;
            }
            self.missing_list_end_report(close, item);
            let skipped = self.list_item_rest_skip(close);
            if skipped != 0 {
                self.stack.push(skipped);
            }
            if self.token_take_if(TokenKind::Comma) {
                commas += 1;
                continue;
            }
            let list_ends = matches!(self.kind_here(), TokenKind::Semicolon | TokenKind::BraceClose | TokenKind::Eof);
            if self.token_take_if(close) || self.position == start || list_ends {
                break;
            }
        }
        List { node: self.list_node_add(kind, first, children_start), commas }
    }

    /// Pushes the list's item here, after `commas` of its `,`.
    #[inline]
    fn list_item_push(&mut self, item: ListItem, commas: u32) {
        let node = match item {
            ListItem::Argument => self.expression_read(ITEM),
            ListItem::Index => self.expression_read(NORMAL),
            ListItem::TupleElement => self.tuple_element_read(commas),
            ListItem::Alternatives => self.alternatives_read(),
            ListItem::Initializer => self.initializer_read(),
            ListItem::Parameter => self.parameter_read(),
            ListItem::Capture => self.capture_read(),
            ListItem::AsmOperand => self.asm_operand_read(),
        };
        if node != 0 {
            self.stack.push(node);
        } else if self.kind_here() == TokenKind::Comma {
            self.expected_report(match item {
                ListItem::Argument
                | ListItem::Index
                | ListItem::TupleElement
                | ListItem::Alternatives
                | ListItem::Initializer => "an expression",
                ListItem::Parameter => "a parameter",
                ListItem::Capture => "a capture",
                ListItem::AsmOperand => "an operand",
            });
        }
        if item == ListItem::Index && self.kind_here() == TokenKind::Comma {
            // One index: a composite is `cube[i][j]`, R-270.
            self.expected_report("`]`");
        }
    }

    fn missing_list_end_report(&mut self, close: TokenKind, item: ListItem) {
        self.expected_report(match close {
            TokenKind::ParenClose => "`,` or `)`",
            TokenKind::BracketClose if item == ListItem::Index => "`]`",
            TokenKind::BracketClose => "`,` or `]`",
            _ => "`,` or `}`",
        });
    }

    /// Skips a bad list item, balanced, to the next `,`, the closer, or a `;` or `}` the list does not hold.
    fn list_item_rest_skip(&mut self, close: TokenKind) -> u32 {
        let start = self.position;
        self.tokens_skip_until(|parser| {
            let kind = parser.kind_here();
            kind == close || matches!(kind, TokenKind::Comma | TokenKind::Semicolon) || kind.closes_bracket()
        });
        self.skipped_tokens_node_add(start)
    }

    /// An element of a tuple, `name: T` naming it; one alone is a tuple only with its `,`.
    fn tuple_element_read(&mut self, commas: u32) -> u32 {
        let value = self.expression_read(ITEM);
        if value == 0 {
            self.expected_report("an expression");
            return 0;
        }
        if self.tree.kind(NodeIndex(value)) != NodeKind::Identifier || !self.token_take_if(TokenKind::Colon) {
            return value;
        }
        let element_type = self.required_type_read();
        if commas == 0 && self.kind_here() == TokenKind::ParenClose {
            self.expected_report("`,`");
        }
        let first = self.node_first_token(value);
        self.node_add(NodeKind::Named, first, [value, element_type])
    }

    /// What stands in parentheses within a clause, a membership test `T: Shape` among its operands, R-084.
    fn alternatives_read(&mut self) -> u32 {
        let alternatives = self.expression_read(ALTERNATIVES);
        if alternatives == 0 {
            self.expected_report("an expression");
        }
        alternatives
    }

    /// `name` or `mut name`, 0 for anything else.
    fn capture_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let is_mutable = self.kind_here() == TokenKind::Mut;
        if self.kind_ahead(usize::from(is_mutable)) != TokenKind::Identifier {
            return 0;
        }
        self.token_take_if(TokenKind::Mut);
        let name = self.leaf_add(NodeKind::Identifier);
        if is_mutable { self.node_add(NodeKind::Mut, first, [name, 0]) } else { name }
    }

    /// `@mark $name: T = default`, or a function type's bare `*mut T`, R-050.
    fn parameter_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        if matches!(self.kind_here(), TokenKind::At | TokenKind::Hash) {
            let annotations = self.annotations_read().node;
            let item = self.parameter_read();
            return self.node_add(NodeKind::Annotated, first, [annotations, item]);
        }
        let children_start = self.stack.len();
        let items = self.tree.named_items.len();
        let reserved = self.reserved_name_read("a parameter");
        let name = if reserved == 0 { self.expression_read(OPERAND) } else { reserved };
        self.named_items_place(items, ItemPlace::Pattern);
        if name == 0 {
            self.expected_report("a parameter");
            return 0;
        }
        self.stack.push(name);
        let parameter_type = if self.token_take_if(TokenKind::Colon) { self.required_type_read() } else { 0 };
        self.stack.push(parameter_type);
        let default = if self.symbol_take_if(b"=") { self.required_value_read() } else { 0 };
        self.stack.push(default);
        self.list_node_add(NodeKind::Parameter, first, children_start)
    }

    /// `out name: T = register` of an `asm` operand list, R-241.
    fn asm_operand_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let children_start = self.stack.len();
        let has_direction = matches!(self.kind_here(), TokenKind::Identifier | TokenKind::In)
            && self.kind_ahead(1) == TokenKind::Identifier;
        let binds = has_direction && matches!(self.text_ahead(0), b"in" | b"out" | b"inout");
        if has_direction {
            if !binds && self.text_ahead(0) != b"clobber" {
                self.expected_report("`in`, `out`, `inout` or `clobber`");
            }
            self.token_take();
        }
        if self.kind_here() != TokenKind::Identifier {
            self.expected_report("an operand");
            return 0;
        }
        let name = self.leaf_add(NodeKind::Identifier);
        self.stack.push(name);
        let operand_type = if binds && self.token_take_if(TokenKind::Colon) { self.required_type_read() } else { 0 };
        self.stack.push(operand_type);
        let value = if binds && self.symbol_take_if(b"=") { self.required_value_read() } else { 0 };
        self.stack.push(value);
        self.list_node_add(NodeKind::AsmOperand, first, children_start)
    }

    /// `{ statements }`.
    fn block_read(&mut self, mode: StatementsOf) -> u32 {
        let first = self.token_take();
        let children_start = self.stack.len();
        let items = self.tree.named_items.len();
        let is_in_short_body = std::mem::replace(&mut self.in_short_body, false);
        let is_in_form_body = std::mem::replace(&mut self.in_form_body, false);
        self.statements_read(mode);
        self.in_short_body = is_in_short_body;
        self.in_form_body = is_in_form_body;
        self.named_items_filter(items);
        self.closer_read(TokenKind::BraceClose, "`}`");
        self.list_node_add(NodeKind::Block, first, children_start)
    }

    /// `fn[captures](parameters) -> result requires ... limit ... body`, R-050; a body without braces is an
    /// expression, and only a function with no result or clause takes one. A function type that is another's result is
    /// no `literal`: the clauses and the body after it are the outer function's.
    fn function_read(&mut self, literal: bool) -> u32 {
        let first = self.token_take();
        let items = self.tree.named_items.len();
        let children_start = self.stack.len();
        let captures = if self.is_touching(TokenKind::BracketOpen) {
            self.bracketed_list_read(NodeKind::CaptureList, TokenKind::BracketClose, ListItem::Capture).node
        } else {
            0
        };
        self.stack.push(captures);
        let parameters = if self.kind_here() == TokenKind::ParenOpen {
            self.bracketed_list_read(NodeKind::ParameterList, TokenKind::ParenClose, ListItem::Parameter).node
        } else {
            self.expected_report("`(`");
            0
        };
        self.stack.push(parameters);
        let result = if self.symbol_take_if(b"->") { self.function_result_read() } else { 0 };
        self.stack.push(result);
        let clauses = if literal { self.clauses_read() } else { Clauses::default() };
        self.stack.extend([clauses.requires, clauses.limit]);
        let has_parameters_alone = result == 0 && clauses.requires == 0 && clauses.limit == 0;
        let body = if literal { self.function_body_read(has_parameters_alone) } else { 0 };
        self.stack.push(body);
        self.named_items_filter(items);
        self.list_node_add(NodeKind::Function, first, children_start)
    }

    /// A function literal's body, 0 for a type's: a block, or an expression where `takes_expression`.
    fn function_body_read(&mut self, takes_expression: bool) -> u32 {
        if self.kind_here() == TokenKind::BraceOpen {
            return self.block_read(StatementsOf::Block);
        }
        let expression_starts =
            self.operand_starts(0, NORMAL) || self.standalone_expression_starts(0, NORMAL) || self.is_operator(0);
        if takes_expression && expression_starts { self.expression_read(NORMAL) } else { 0 }
    }

    /// A result type with the name a clause reads it by, R-319, and its marks and tags, R-073.
    fn function_result_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        if self.kind_here() == TokenKind::Identifier && self.kind_ahead(1) == TokenKind::Colon {
            let name = self.leaf_add(NodeKind::Identifier);
            self.token_take();
            let result = self.result_type_read();
            return self.node_add(NodeKind::Named, first, [name, result]);
        }
        self.result_type_read()
    }

    fn result_type_read(&mut self) -> u32 {
        let first = self.token_ahead(0);
        let is_annotated = matches!(self.kind_here(), TokenKind::At | TokenKind::Hash);
        let annotations = if is_annotated { self.annotations_read().node } else { 0 };
        let result = self.expression_read(RESULT);
        if result == 0 {
            self.expected_report("a result type");
        }
        if annotations == 0 { result } else { self.node_add(NodeKind::Annotated, first, [annotations, result]) }
    }

    /// `struct(parameters) { members } requires ...`, and `union` and `enum` with a head type, `enum u8 { ... }` or
    /// `enum open u8 { ... }`, R-037.
    fn type_body_read(&mut self, context: Context) -> u32 {
        let kind = match self.kind_here() {
            TokenKind::Struct => NodeKind::Struct,
            TokenKind::Union => NodeKind::Union,
            _ => NodeKind::Enum,
        };
        let first = self.token_take();
        let items = self.tree.named_items.len();
        let children_start = self.stack.len();
        // An enum takes no parameters, so a `(` there is no `{`.
        let parameters = if kind == NodeKind::Enum { 0 } else { self.touching_parameters_read() };
        self.stack.push(parameters);
        if kind == NodeKind::Enum {
            self.open_enum_word_read(first);
        }
        let has_head = kind != NodeKind::Struct && self.kind_here() == TokenKind::Identifier;
        let head = if has_head { self.leaf_add(NodeKind::Identifier) } else { 0 };
        self.stack.push(head);
        let members = self.members_read(kind);
        self.stack.push(members);
        let clauses = if context.clauses { self.clauses_read() } else { Clauses::default() };
        self.stack.extend([clauses.requires, clauses.limit]);
        self.named_items_filter(items);
        self.list_node_add(kind, first, children_start)
    }

    /// Passes the `open` of `enum open u8`; one without a backing type is an error at the `enum`, R-037.
    fn open_enum_word_read(&mut self, enum_token: u32) {
        let is_open =
            self.text_ahead(0) == b"open" && matches!(self.kind_ahead(1), TokenKind::Identifier | TokenKind::BraceOpen);
        if !is_open {
            return;
        }
        self.token_take();
        if self.kind_here() == TokenKind::BraceOpen && self.is_report_due() {
            let message = "an open enum states its backing type, as `enum open u32` does";
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(self.token_span(enum_token), "of which integer type?");
            self.tree.diagnostics.push(diagnostic);
        }
    }

    /// `{ members }` of an `aggregate`.
    fn members_read(&mut self, aggregate: NodeKind) -> u32 {
        if self.kind_here() != TokenKind::BraceOpen {
            self.expected_report("`{`");
            return 0;
        }
        let first = self.token_take();
        let children_start = self.stack.len();
        self.statements_read(StatementsOf::Members(aggregate));
        self.closer_read(TokenKind::BraceClose, "`}`");
        self.list_node_add(NodeKind::Members, first, children_start)
    }

    /// Whether a distinct type starts at `offset`, `distinct u32` or `pub distinct u32`, R-044.
    fn distinct_starts(&self, offset: usize) -> bool {
        let public = usize::from(self.kind_ahead(offset) == TokenKind::Pub);
        self.kind_ahead(offset + public) == TokenKind::Distinct
    }

    /// `pub distinct(parameters) T requires ...`, the `pub` making its conversions public, R-044; it is the node's first
    /// token.
    fn distinct_type_read(&mut self, context: Context) -> u32 {
        let first = self.token_ahead(0);
        self.token_take_if(TokenKind::Pub);
        self.token_take();
        let children_start = self.stack.len();
        let parameters = self.touching_parameters_read();
        self.stack.push(parameters);
        let base = self.prefixed_operand_read("a type", context);
        if self.is_operator(0) {
            self.expected_report("no operator after a distinct type");
        }
        self.stack.push(base);
        let clauses = if context.clauses { self.clauses_read() } else { Clauses::default() };
        self.stack.extend([clauses.requires, clauses.limit]);
        self.list_node_add(NodeKind::Distinct, first, children_start)
    }

    /// `scope { ... }`, `scope "path"(arguments)` or the type `scope` itself, R-238.
    fn scope_value_read(&mut self) -> u32 {
        let first = self.token_take();
        match self.kind_here() {
            TokenKind::BraceOpen => {
                let block = self.block_read(StatementsOf::Scope);
                self.node_add(NodeKind::ScopeBlock, first, [block, 0])
            }
            TokenKind::String | TokenKind::StringUnterminated => {
                let path = self.leaf_add(NodeKind::String);
                let arguments = self.touching_arguments_read();
                self.node_add(NodeKind::ScopeImport, first, [path, arguments])
            }
            _ => self.node_add(NodeKind::ScopeImport, first, [0, 0]),
        }
    }

    /// `switch scrutinee { case ... }`, R-210.
    fn switch_read(&mut self) -> u32 {
        let first = self.token_take();
        let children_start = self.stack.len();
        let scrutinee = self.expression_read(RESTRICTED);
        if scrutinee == 0 {
            self.expected_report("a value to switch on");
        }
        self.stack.push(scrutinee);
        if self.token_take_if(TokenKind::BraceOpen) {
            self.cases_push();
            self.closer_read(TokenKind::BraceClose, "`}`");
        } else {
            self.expected_report("`{`");
        }
        self.list_node_add(NodeKind::Switch, first, children_start)
    }

    /// Pushes a switch's cases, up to its `}`.
    fn cases_push(&mut self) {
        let mut is_arm_broken = false;
        while !matches!(self.kind_here(), TokenKind::BraceClose | TokenKind::Eof) {
            let is_case = self.kind_here() == TokenKind::Case;
            // What follows an arm that a stray `;` cut short is the rest of it, R-142.
            if !is_case && !is_arm_broken {
                self.expected_report("`case`");
            }
            let reported = self.tree.diagnostics.len();
            let case = if is_case { self.case_read() } else { self.tokens_skip_to_case() };
            if case == 0 {
                break;
            }
            self.stack.push(case);
            is_arm_broken = self.has_unmended_error(reported);
            if std::mem::take(&mut self.recovery_pending) {
                let skipped = self.arm_rest_skip();
                if skipped != 0 {
                    self.stack.push(skipped);
                }
            }
        }
    }

    /// Whether an error among the diagnostics from `reported` on has no `certain` fix.
    fn has_unmended_error(&self, reported: usize) -> bool {
        let is_certain = |edit: &Edit| edit.applicability == Applicability::Certain;
        self.tree.diagnostics[reported..].iter().any(|diagnostic| !diagnostic.edits.iter().any(is_certain))
    }

    /// Skips, balanced, past the `;` of an arm that ended before it, or to the next arm or the switch's `}`.
    fn arm_rest_skip(&mut self) -> u32 {
        let start = self.position;
        self.tokens_skip_until(|parser| {
            matches!(parser.kind_here(), TokenKind::Semicolon | TokenKind::Case | TokenKind::BraceClose)
        });
        self.token_take_if(TokenKind::Semicolon);
        self.skipped_tokens_node_add(start)
    }

    /// Skips, balanced, to the next `case` or the switch's `}`.
    fn tokens_skip_to_case(&mut self) -> u32 {
        let start = self.position;
        while !matches!(self.kind_here(), TokenKind::Case | TokenKind::BraceClose | TokenKind::Eof)
            && self.bracket_group_skip()
        {}
        self.skipped_tokens_node_add(start)
    }

    /// Skips what stands where a pattern does, balanced, to where the arm goes on.
    fn pattern_rest_skip(&mut self) -> u32 {
        let start = self.position;
        self.tokens_skip_until(|parser| {
            parser.statement_ends()
                || matches!(
                    parser.kind_here(),
                    TokenKind::Colon | TokenKind::BraceOpen | TokenKind::Case | TokenKind::If
                )
        });
        self.skipped_tokens_node_add(start)
    }

    /// Where the `:` of the arm stands, from the token `offset` ahead on and before anything that ends the arm. A label's
    /// `:`, which touches the word before it, is none, nor is the one of a declaration's type, before its `:=` or `=`.
    fn arm_colon_find(&self, mut offset: usize) -> Option<usize> {
        let mut depth = 0u32;
        let mut declares = false;
        while self.kind_ahead(offset) != TokenKind::Eof {
            let kind = self.kind_ahead(offset);
            let is_end = kind.closes_bracket() || matches!(kind, TokenKind::Semicolon | TokenKind::Case);
            if depth == 0 && is_end {
                return None;
            }
            if depth == 0 && matches!(kind, TokenKind::Let | TokenKind::Const | TokenKind::Pub) {
                declares = true;
            } else if depth == 0 && (kind == TokenKind::ColonEqual || self.is_symbol_ahead(offset, b"=")) {
                declares = false;
            } else if depth == 0 && kind == TokenKind::Colon && !self.is_label_colon(offset) {
                if !declares {
                    return Some(offset);
                }
                declares = false;
            }
            if kind.opens_bracket() {
                depth += 1;
            } else if kind.closes_bracket() {
                depth -= 1;
            }
            offset += 1;
        }
        None
    }

    /// Whether the `:` at `offset` is a label's, `loop:outer`, R-284, R-230.
    fn is_label_colon(&self, offset: usize) -> bool {
        let before = self.tree.tokens.kind(TokenIndex(self.token_ahead(offset).saturating_sub(1)));
        let takes_label = matches!(before, TokenKind::Loop | TokenKind::Block | TokenKind::While | TokenKind::For);
        takes_label && self.label_stands(offset)
    }

    /// `case pattern, pattern if guard: body;`, R-046.
    fn case_read(&mut self) -> u32 {
        let first = self.token_take();
        let children_start = self.stack.len();
        let reported = self.tree.diagnostics.len();
        loop {
            let items = self.tree.named_items.len();
            let pattern = self.expression_read(CASE_PATTERN);
            self.named_items_place(items, ItemPlace::Pattern);
            if pattern == 0 {
                self.expected_report("a pattern");
                let skipped = self.pattern_rest_skip();
                if skipped != 0 {
                    self.stack.push(skipped);
                }
                break;
            }
            self.stack.push(pattern);
            if !self.token_take_if(TokenKind::Comma) {
                break;
            }
        }
        if self.kind_here() == TokenKind::If {
            let guard = self.case_guard_read();
            self.stack.push(guard);
        }
        // A `:` where the pattern or the guard failed may be the mistake itself, so a later one is the arm's.
        let is_head_broken = self.tree.diagnostics.len() > reported;
        let is_at_colon = self.kind_here() == TokenKind::Colon;
        if (is_head_broken || !is_at_colon)
            && let Some(offset) = self.arm_colon_find(usize::from(is_at_colon))
        {
            if !is_head_broken {
                self.expected_report("`:`");
            }
            let start = self.position;
            self.position += offset;
            let skipped = self.skipped_tokens_node_add(start);
            self.stack.push(skipped);
        }
        let has_colon = self.token_take_if(TokenKind::Colon);
        let missing_colon = if has_colon { None } else { self.missing_colon_report() };
        let body = if self.kind_here() == TokenKind::BraceOpen {
            self.block_read(StatementsOf::Block)
        } else if has_colon || self.statement_starts() {
            self.short_body_read()
        } else {
            0
        };
        if body != 0 {
            self.stack.push(body);
        }
        if has_colon {
            self.arm_semicolon_read(body);
        } else {
            self.arm_without_colon_end(body, missing_colon);
        }
        while self.kind_here() == TokenKind::Semicolon {
            self.semicolon_refuse("an arm ends in one `;`", "");
        }
        self.list_node_add(NodeKind::Case, first, children_start)
    }

    /// Reports the `:` that is missing before an arm's body, its fix writing it where a body starts; the index of the
    /// diagnostic, `None` where another one covers the place.
    fn missing_colon_report(&mut self) -> Option<usize> {
        let starts_body = self.kind_here() == TokenKind::BraceOpen || self.statement_starts();
        if !self.expected_report("`:`") {
            return None;
        }
        let after = self.span_after_previous();
        let index = self.tree.diagnostics.len() - 1;
        if starts_body && let Some(mut diagnostic) = self.tree.diagnostics.pop() {
            for label in &mut diagnostic.labels {
                label.span = after;
            }
            let fixed = diagnostic.with_help("write `case pattern: body;`");
            self.tree.diagnostics.push(fixed.with_edit(Applicability::Certain, after, ":"));
        }
        Some(index)
    }

    /// The one statement behind a `:` that stands for a block, as that block, 0 where none stands. The `;` after a value
    /// or a block is left to what holds the body; any other statement holds its own.
    fn short_body_read(&mut self) -> u32 {
        if matches!(self.kind_here(), TokenKind::Semicolon | TokenKind::Case | TokenKind::BraceClose | TokenKind::Eof) {
            self.missing_body_report();
            return 0;
        }
        let is_in_short_body = std::mem::replace(&mut self.in_short_body, true);
        let body = self.statement_block_read(StatementsOf::ShortBody);
        self.in_short_body = is_in_short_body;
        body
    }

    /// One statement as the block it stands for, 0 where none is read.
    fn statement_block_read(&mut self, mode: StatementsOf) -> u32 {
        let first = self.token_ahead(0);
        let items = self.tree.named_items.len();
        let statement = self.statement_read(mode);
        self.named_items_filter(items);
        if statement == 0 {
            return 0;
        }
        let children_start = self.stack.len();
        self.stack.push(statement);
        self.list_node_add(NodeKind::Block, first, children_start)
    }

    /// Reports that no body stands behind a `:`, its fix writing the one that does nothing, unless the body stands
    /// behind a stray `;`.
    fn missing_body_report(&mut self) {
        let has_semicolon = self.kind_here() == TokenKind::Semicolon;
        let ends = |kind: TokenKind| matches!(kind, TokenKind::Case | TokenKind::BraceClose | TokenKind::Semicolon);
        let is_empty = !has_semicolon || ends(self.kind_ahead(1));
        let text = if has_semicolon { " {}" } else { " {};" };
        if self.expected_report("a statement or a block")
            && is_empty
            && let Some(diagnostic) = self.tree.diagnostics.pop()
        {
            let after = self.span_after_previous();
            let fixed = diagnostic.with_help("a body that does nothing is `{}`");
            self.tree.diagnostics.push(fixed.with_edit(Applicability::Certain, after, text));
        }
    }

    /// The one `;` that ends an arm, unless the statement that is its `body` took it, or the `,` in its place.
    fn arm_semicolon_read(&mut self, body: u32) {
        let is_taken = body != 0 && matches!(self.kind_before(), TokenKind::Semicolon | TokenKind::Comma);
        if !is_taken {
            let is_in_short_body = std::mem::replace(&mut self.in_short_body, true);
            self.semicolon_read();
            self.in_short_body = is_in_short_body;
        }
    }

    /// The end of an arm that lacks its `:`, for which `missing_colon` stands. A `;` that is missing too is the same
    /// mistake, whose fix writes both, and so is a `,` in its place. Where more follows on the line, the `:` alone does
    /// not mend the arm, so its fix is suggested.
    fn arm_without_colon_end(&mut self, body: u32, missing_colon: Option<usize>) {
        let is_taken = body != 0 && matches!(self.kind_before(), TokenKind::Semicolon | TokenKind::Comma);
        if is_taken || self.token_take_if(TokenKind::Semicolon) || self.kind_before() == TokenKind::Semicolon {
            return;
        }
        let has_comma = self.comma_ends_arm();
        let after = if has_comma { self.span_here() } else { self.span_after_previous() };
        if has_comma {
            self.token_take();
        }
        let goes_on = !has_comma && self.line_continues() && self.kind_here() != TokenKind::Case;
        self.recovery_pending |= goes_on;
        let last_edit = self.tree.diagnostics.last().and_then(|diagnostic| diagnostic.edits.last());
        let is_written = last_edit.is_some_and(|edit| edit.span == after);
        let Some(diagnostic) = missing_colon.and_then(|index| self.tree.diagnostics.get_mut(index)) else { return };
        if !diagnostic.edits.is_empty() && !is_written {
            diagnostic.edits.push(Edit { applicability: Applicability::Certain, span: after, text: ";".to_owned() });
        }
        if goes_on {
            diagnostic.edits.iter_mut().for_each(|edit| edit.applicability = Applicability::Suggested);
        }
    }

    /// `if condition and let pattern := value` of a case.
    fn case_guard_read(&mut self) -> u32 {
        let first = self.token_take();
        let children_start = self.stack.len();
        loop {
            let condition = if self.kind_here() == TokenKind::Let {
                self.let_condition_read()
            } else {
                self.expression_read(GUARD)
            };
            if condition == 0 {
                self.expected_report("a condition");
                break;
            }
            self.stack.push(condition);
            if !self.token_take_if(TokenKind::And) {
                break;
            }
        }
        self.list_node_add(NodeKind::Guard, first, children_start)
    }

    /// `let pattern := value`, an entry of a form or a guard, R-276, its value ending at the `and` that joins the next.
    fn let_condition_read(&mut self) -> u32 {
        let first = self.token_take();
        let pattern = self.pattern_read("a pattern", true, |parser| parser.expression_read(LET_PATTERN));
        if !self.token_take_if(TokenKind::ColonEqual) {
            self.expected_report("`:=`");
        }
        let value = if self.is_form_operand(BINDING) { self.head_form_read() } else { self.expression_read(BINDING) };
        if value == 0 {
            self.missing_operand_report("a value");
        }
        self.node_add(NodeKind::LetOperand, first, [pattern, value])
    }

    /// `loop:name limit ... { ... }`, R-067.
    fn loop_read(&mut self) -> u32 {
        let first = self.token_take();
        let children_start = self.stack.len();
        let label = self.label_read();
        self.stack.push(label);
        let limit = self.optional_limit_read();
        self.stack.push(limit);
        let block = self.required_block_read();
        self.stack.push(block);
        self.list_node_add(NodeKind::Loop, first, children_start)
    }

    /// `asm(arguments)[operands] { ... }`, R-241.
    fn asm_read(&mut self) -> u32 {
        let first = self.token_take();
        let children_start = self.stack.len();
        let arguments = self.touching_arguments_read();
        if arguments == 0 {
            self.expected_report("`(` and the architecture");
        }
        self.stack.push(arguments);
        let operands = if self.is_touching(TokenKind::BracketOpen) {
            self.bracketed_list_read(NodeKind::ArgumentList, TokenKind::BracketClose, ListItem::AsmOperand).node
        } else {
            0
        };
        self.stack.push(operands);
        let block = self.required_block_read();
        self.stack.push(block);
        self.list_node_add(NodeKind::Asm, first, children_start)
    }

    /// A form from its leading word, R-270: words, operands, `limit` clauses and blocks, `unroll for` one skeleton. An
    /// operand ends at a `{`, at `in`, at `with` and at a name, which is then a word, and two never stand side by side;
    /// after a block only a word on the `}`'s line goes on; a `:` behind an operand ends the form with one statement;
    /// and only a reserved word after a word opens a nested form, which takes the rest of this one, so `else if` nests.
    fn worded_form_read(&mut self, context: Context) -> u32 {
        let first = self.token_ahead(0);
        let children_start = self.stack.len();
        let leading = self.kind_here();
        let word = self.form_word_read(true);
        self.stack.push(word);
        if leading == TokenKind::Unroll && self.kind_here() == TokenKind::For {
            let word = self.form_word_read(true);
            self.stack.push(word);
        }
        let mut form = FormRead {
            statement: context.statement,
            is_nested: context.in_ends,
            walks: matches!(leading, TokenKind::Unroll | TokenKind::For),
            is_declared: leading == TokenKind::Identifier,
            lacks_body: matches!(leading, TokenKind::If | TokenKind::While | TokenKind::For | TokenKind::Unroll),
            assigns: false,
            colon_is_mistaken: false,
            takes_colon: context.standalone == Standalone::All || context.in_ends,
            reported: self.tree.diagnostics.len(),
            previous: FormElement::Word,
            operand_items: self.tree.named_items.len(),
        };
        let parts_start = self.stack.len();
        while let Some(part) = self.form_part_read(&mut form) {
            if part.element == FormElement::NestedForm {
                self.stack.push(part.node);
                form.previous = part.element;
                break;
            }
            if part.node == 0 {
                break;
            }
            self.stack.push(part.node);
            self.form_previous_update(&mut form, &part);
        }
        if self.stack.len() == parts_start {
            self.expected_report("an operand or a block of the form");
        }
        if let Some(offset) = self.form_colon_find(&form) {
            self.form_rest_read(&mut form, offset);
        }
        if form.statement && !self.in_short_body && self.kind_here() == TokenKind::Semicolon {
            self.colon_semicolon_take(&form);
        }
        self.list_node_add(NodeKind::Form, first, children_start)
    }

    /// Where the `:` of a form stands that broke off before it, on the same line: a stray token in its condition is one
    /// error, and the statement behind the `:` is still the form's, R-142. A `;` or `,` is such a token only where the
    /// form cannot end, and where no other statement starts behind it.
    fn form_colon_find(&self, form: &FormRead) -> Option<usize> {
        let is_at_separator = matches!(self.kind_here(), TokenKind::Semicolon | TokenKind::Comma);
        let is_broken = self.tree.diagnostics.len() > form.reported;
        let has_condition =
            matches!(form.previous, FormElement::Word | FormElement::Operand | FormElement::OperandFailed);
        let can_go_on = if is_at_separator { form.lacks_body } else { is_broken };
        if !form.statement || !form.takes_colon || !has_condition || !can_go_on {
            return None;
        }
        let from = usize::from(is_at_separator || self.kind_here() == TokenKind::Colon);
        let offset = self.arm_colon_find(from)?;
        let lacks_operand = form.previous != FormElement::Operand;
        let is_of_form =
            !is_at_separator || !(from..offset).any(|ahead| self.statement_word_stands(ahead, lacks_operand));
        (is_of_form && !(0..=offset).any(|ahead| self.line_breaks_before(ahead))).then_some(offset)
    }

    /// The `:` of a form that stands behind the start of its statement, on the same line, `if a return b: c;`.
    fn late_colon_find(&self) -> Option<usize> {
        let offset = self.arm_colon_find(1)?;
        (!(1..=offset).any(|ahead| self.line_breaks_before(ahead))).then_some(offset)
    }

    /// Whether the token at `offset` is a reserved word that starts a statement, which a `let` does not where the form
    /// `lacks_operand` or an `and` stands before it.
    fn statement_word_stands(&self, offset: usize, lacks_operand: bool) -> bool {
        let kind = self.kind_ahead(offset);
        let is_let = kind == TokenKind::Let && !lacks_operand && self.kind_ahead(offset - 1) != TokenKind::And;
        is_let
            || matches!(kind, TokenKind::Const | TokenKind::Pub | TokenKind::Return | TokenKind::Break)
            || matches!(kind, TokenKind::Continue | TokenKind::Defer | TokenKind::If | TokenKind::While)
            || matches!(kind, TokenKind::For | TokenKind::Unroll | TokenKind::Tail)
            || matches!(kind, TokenKind::Loop | TokenKind::Switch)
    }

    /// The rest of a broken form, from the stray token here over its `:`, `offset` ahead, to the end of its statement.
    fn form_rest_read(&mut self, form: &mut FormRead, offset: usize) {
        if self.tree.diagnostics.len() == form.reported {
            self.expected_report("`:`");
        }
        let start = self.position;
        self.position += offset;
        let skipped = self.skipped_tokens_node_add(start);
        if skipped != 0 {
            self.stack.push(skipped);
        }
        self.token_take();
        let body = self.form_short_body_read(form).node;
        if body != 0 {
            self.stack.push(body);
        }
    }

    /// The `;` behind a block that a mistaken `:` stands before belongs to that mistake, whose fix takes it away too.
    fn colon_semicolon_take(&mut self, form: &FormRead) {
        let span = self.span_here();
        let text = Self::block_separator(self.kind_after_semicolons()).to_owned();
        let mut errors = self.tree.diagnostics.iter_mut().skip(form.reported);
        let Some(diagnostic) = errors.find(|error| error.code != Code::LiteralInvalid) else { return };
        if form.colon_is_mistaken {
            diagnostic.edits.push(Edit { applicability: Applicability::Certain, span, text });
            self.token_take();
        }
    }

    /// What a fix writes between a form's `}` and `next`: a name on the `}`'s line would go on with the form, R-270.
    fn block_separator(next: Option<TokenKind>) -> &'static str {
        let goes_on = matches!(next, Some(TokenKind::Identifier | TokenKind::PrefixedString | TokenKind::With));
        if goes_on { "\n" } else { "" }
    }

    /// Notes the part just read as the form's previous one.
    #[inline]
    fn form_previous_update(&mut self, form: &mut FormRead, part: &FormPart) {
        if part.element == FormElement::Block && form.previous == FormElement::OperandFailed {
            self.guessed_end = self.position;
        }
        form.previous = part.element;
        if part.element == FormElement::Operand {
            form.assigns |= self.tree.is_assignment(NodeIndex(part.node), self.source);
            if self.operand_missing_at == self.position || self.kind_before().is_error() {
                form.previous = FormElement::OperandFailed;
            }
        }
    }

    /// The form's next part, `None` where it ends.
    #[inline]
    fn form_part_read(&mut self, form: &mut FormRead) -> Option<FormPart> {
        match form.previous {
            FormElement::Block => return self.form_part_after_block_read(form),
            FormElement::Colon => return Some(self.form_short_body_read(form)),
            FormElement::ShortBody if self.kind_here() == TokenKind::Else => {
                return Some(self.connecting_word_read(form));
            }
            FormElement::ShortBody => return None,
            FormElement::Word | FormElement::Operand | FormElement::OperandFailed | FormElement::NestedForm => {}
        }
        let after_word = form.previous == FormElement::Word;
        match self.kind_here() {
            TokenKind::Colon if !after_word && form.takes_colon && self.form_colon_find(form).is_none() => {
                Some(self.form_colon_read(form))
            }
            _ if !after_word && form.statement && form.takes_colon && self.leaving_statement_stands(form) => {
                if let Some(offset) = self.late_colon_find() {
                    self.form_rest_read(form, offset);
                    form.previous = FormElement::ShortBody;
                    return None;
                }
                self.form_colon_report();
                Some(self.form_short_body_read(form))
            }
            TokenKind::In | TokenKind::Else | TokenKind::With => Some(self.connecting_word_read(form)),
            TokenKind::Identifier if !self.is_operator_hole(0) && self.is_form_word(form.previous) => {
                Some(FormPart { node: self.form_word_read(false), element: FormElement::Word })
            }
            TokenKind::BraceOpen => {
                Some(FormPart { node: self.block_read(StatementsOf::Block), element: FormElement::Block })
            }
            // `if ready [total] { }`: a `[` after a space opens the block's captures, R-066, never an index.
            TokenKind::BracketOpen => {
                if self.touches_previous(0) && self.kind_before() == TokenKind::Identifier {
                    self.expected_report("a space between the form's word and its block");
                }
                Some(FormPart { node: self.standalone_expression_read(NORMAL), element: FormElement::Block })
            }
            TokenKind::Limit => {
                // `for x in limit { }`: a clause bounds what stands before it, and `in` and `else` still lack that.
                if after_word && self.kind_before().is_keyword() {
                    self.expected_report("an operand");
                }
                Some(FormPart { node: self.limit_read(), element: FormElement::Operand })
            }
            TokenKind::If | TokenKind::For | TokenKind::While | TokenKind::Unroll | TokenKind::Tail if after_word => {
                let context = Context { statement: form.statement, ..FORM };
                Some(self.nested_form_read(form, context, FormElement::NestedForm))
            }
            TokenKind::Switch | TokenKind::Loop if after_word => {
                Some(self.nested_form_read(form, FORM, FormElement::Block))
            }
            TokenKind::Quote | TokenKind::At if form.lacks_body && after_word && self.is_form_operand(FORM) => {
                Some(FormPart { node: self.head_form_read(), element: FormElement::Operand })
            }
            _ if after_word && self.operand_starts(0, FORM) => Some(self.form_operand_read(form)),
            _ => None,
        }
    }

    /// A form behind a word, which ends the outer one behind `else`, `else if`, or as a last operand. Where the outer
    /// form goes on behind its block, it stood in the head and needs parentheses, R-270.
    #[inline(never)]
    fn nested_form_read(&mut self, outer: &FormRead, context: Context, element: FormElement) -> FormPart {
        let follows_else = self.kind_before() == TokenKind::Else;
        let reported = self.tree.diagnostics.len();
        let node = self.operand_read(context);
        let is_whole = self.tree.diagnostics.len() == reported;
        // On a later line a block is the outer form's only where that one still lacks its own.
        let is_apart = !outer.lacks_body && self.line_breaks_before(0);
        if follows_else || !self.head_goes_on() || !is_whole || is_apart || !self.tree.ends_in_block(NodeIndex(node)) {
            return FormPart { node, element };
        }
        self.parentheses_report(node, "a form in the head of another stands in parentheses", true);
        FormPart { node, element: FormElement::Operand }
    }

    /// Whether a statement that leaves stands here, where a form's word would: a jump, or behind a form that lacks its
    /// body a call and its `;`.
    fn leaving_statement_stands(&self, form: &FormRead) -> bool {
        if matches!(self.kind_here(), TokenKind::Return | TokenKind::Break | TokenKind::Continue) {
            return true;
        }
        let is_call = form.lacks_body
            && self.kind_here() == TokenKind::Identifier
            && self.kind_ahead(1) == TokenKind::ParenOpen
            && self.touches_previous(1);
        let ends = |close: usize| self.kind_ahead(close + 1) == TokenKind::Semicolon;
        is_call && self.outside_brackets_find(2, TokenKind::closes_bracket).is_some_and(ends)
    }

    /// The next token from `offset` on that `is_sought` and stands in no bracket opened since, `None` where the bracket
    /// around them closes first.
    fn outside_brackets_find(&self, mut offset: usize, is_sought: fn(TokenKind) -> bool) -> Option<usize> {
        let mut depth = 0u32;
        while self.kind_ahead(offset) != TokenKind::Eof {
            let kind = self.kind_ahead(offset);
            if depth == 0 && is_sought(kind) {
                return Some(offset);
            }
            if kind.opens_bracket() {
                depth += 1;
            } else if kind.closes_bracket() {
                depth = depth.checked_sub(1)?;
            }
            offset += 1;
        }
        None
    }

    /// Reports the `:` that is missing before the statement here. A call may lack an operator before it instead, and a
    /// jump on the next line or before a `}` on its own the `{` of a block, so the fix is certain before no other.
    fn form_colon_report(&mut self) {
        let is_jump_alone = self.kind_here() != TokenKind::Identifier
            && !self.line_breaks_before(0)
            && self.outside_brackets_find(0, |kind| kind == TokenKind::Semicolon).is_some_and(|end| {
                self.kind_ahead(end + 1) != TokenKind::BraceClose || self.line_breaks_before(end + 1)
            });
        let applicability = if is_jump_alone { Applicability::Certain } else { Applicability::Suggested };
        let after = self.span_after_previous();
        if self.expected_report("`:`")
            && let Some(diagnostic) = self.tree.diagnostics.pop()
        {
            let helped = diagnostic.with_help("write the statement that leaves behind a `:`, or a block in braces");
            self.tree.diagnostics.push(helped.with_edit(applicability, after, ":"));
        }
    }

    /// The `:` behind an operand, before the one statement that ends the form, R-270. Before a block it is a mistake that
    /// changes nothing else.
    fn form_colon_read(&mut self, form: &mut FormRead) -> FormPart {
        if self.kind_ahead(1) != TokenKind::BraceOpen {
            return FormPart { node: self.form_word_read(false), element: FormElement::Colon };
        }
        let span = self.span_here();
        let message = "a form's block stands without a `:`, which one statement that leaves follows";
        let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
            .with_primary(span, "before a block")
            .with_help("take the `:` away")
            .with_edit(Applicability::Certain, span, "");
        if self.tree.diagnostics.len() == form.reported {
            form.colon_is_mistaken = true;
            self.tree.diagnostics.push(diagnostic);
        }
        self.token_take();
        FormPart { node: self.block_read(StatementsOf::Block), element: FormElement::Block }
    }

    /// The one statement behind a form's `:`, with its own `;`, as a block without braces.
    fn form_short_body_read(&mut self, form: &mut FormRead) -> FormPart {
        if self.in_operator_name {
            return FormPart { node: self.operand_read(FORM), element: FormElement::ShortBody };
        }
        let colon = self.token_span(self.token_before());
        if self.statement_ends() {
            self.expected_report("a statement that leaves");
            return FormPart { node: 0, element: FormElement::ShortBody };
        }
        let is_in_form_body = std::mem::replace(&mut self.in_form_body, true);
        let body = self.statement_block_read(StatementsOf::Scope);
        self.in_form_body = is_in_form_body;
        let reported = self.tree.diagnostics.len();
        // A malformed number is no mistake of the form's.
        if self.tree.diagnostics[form.reported..].iter().all(|error| error.code == Code::LiteralInvalid) {
            self.short_body_check(form, body, colon);
            form.colon_is_mistaken = self.tree.diagnostics.len() > reported;
        }
        FormPart { node: body, element: FormElement::ShortBody }
    }

    /// Reports a short body where none stands: in a value, behind an `else`, before one, and one that does not leave.
    fn short_body_check(&mut self, form: &FormRead, body: u32, colon: Span) {
        let is_before_else = self.kind_here() == TokenKind::Else;
        let message = if !form.statement {
            "a form with a `:` is a statement and gives no value"
        } else if form.is_nested {
            "a form behind an `else` takes its block in braces"
        } else if is_before_else {
            "a form with a `:` has no `else`"
        } else if body != 0 && !self.tree.may_leave(NodeIndex(body)) {
            "behind the `:` of a form stands one statement that leaves, a `return`, `break`, `continue` or a call that \
             never returns"
        } else {
            return;
        };
        let mut diagnostic =
            Diagnostic::error(Code::UnexpectedToken, message).with_primary(colon, "ends the form's condition");
        if form.statement {
            let after = self.span_after_previous();
            let next = self.span_here();
            // An `else` goes on with the form on the line of the `}`, and nothing but spaces may go for that.
            let between = Span::new(self.file, after.start, if is_before_else { next.start } else { after.start });
            let gap = &self.source[between.start as usize..between.end as usize];
            let close = if !is_before_else && self.in_short_body && self.kind_here() != TokenKind::Semicolon {
                // Behind braces an arm ends in its own `;`.
                " };".to_owned()
            } else if !is_before_else {
                " }".to_owned() + Self::block_separator((!self.line_breaks_before(0)).then_some(self.kind_here()))
            } else if self.kind_before() == TokenKind::Semicolon {
                " } ".to_owned()
            } else {
                "; } ".to_owned()
            };
            diagnostic = diagnostic.with_help("write the block in braces");
            if gap.iter().all(u8::is_ascii_whitespace) {
                diagnostic = diagnostic.with_edit(Applicability::Certain, colon, " {").with_edit(
                    Applicability::Certain,
                    between,
                    close,
                );
            }
        }
        self.tree.diagnostics.push(diagnostic);
    }

    /// The part after a block: a word on the line of its `}`, or none.
    fn form_part_after_block_read(&mut self, form: &FormRead) -> Option<FormPart> {
        if form.statement && self.kind_here() == TokenKind::Semicolon && self.form_continues_after_semicolon() {
            // `if a { }; else { }`: the form goes on once the `;` is gone, so its word is no second error, R-142.
            while self.kind_here() == TokenKind::Semicolon {
                self.semicolon_refuse(BLOCK_TAKES_NO_SEMICOLON, "");
            }
        }
        if self.line_breaks_before(0) {
            return None;
        }
        match self.kind_here() {
            TokenKind::In | TokenKind::Else | TokenKind::With => Some(self.connecting_word_read(form)),
            // `if a { } c = 1;`: a form that assigns itself, `with x = 1 { }`, may have meant another assignment.
            TokenKind::Identifier if !form.assigns && self.is_assignment_next() => {
                if form.statement {
                    self.joined_statement_report();
                }
                None
            }
            TokenKind::Identifier if !self.is_operator_hole(0) => {
                Some(FormPart { node: self.form_word_read(false), element: FormElement::Word })
            }
            // The name after a block goes on with the form, R-270, and `f"x"` is that name touching a string.
            TokenKind::PrefixedString => {
                self.expected_report("a space between the form's word and its operand");
                None
            }
            _ => None,
        }
    }

    /// `in`, `else` or `with`; what a `for` has before its `in` is a pattern.
    fn connecting_word_read(&mut self, form: &FormRead) -> FormPart {
        if form.walks && self.kind_here() == TokenKind::In {
            self.named_items_place(form.operand_items, ItemPlace::Pattern);
        }
        FormPart { node: self.form_word_read(false), element: FormElement::Word }
    }

    /// The operand after a word.
    fn form_operand_read(&mut self, form: &mut FormRead) -> FormPart {
        // A name is a word only before a spaced operand, R-270.
        if self.touches_previous(0) && self.kind_before() == TokenKind::Identifier {
            self.expected_report("a space between the form's word and its operand");
        }
        form.operand_items = self.tree.named_items.len();
        let node = self.expression_read(FORM);
        if form.is_declared {
            self.named_items_place(form.operand_items, ItemPlace::Unresolved);
        }
        FormPart { node, element: FormElement::Operand }
    }

    /// Whether the name here is a word of the form: any after an operand; after another word one that cannot be an
    /// operand, since what follows it is an operand and no word; and any on the closing `}`'s line, R-270.
    fn is_form_word(&self, previous: FormElement) -> bool {
        match previous {
            FormElement::Operand | FormElement::OperandFailed | FormElement::Block | FormElement::NestedForm => true,
            FormElement::Colon | FormElement::ShortBody => false,
            FormElement::Word => {
                let has_suffix = self.is_postfix_operator(2)
                    || matches!(self.kind_ahead(2), TokenKind::Dot | TokenKind::ParenOpen | TokenKind::BracketOpen)
                        && self.touches_previous(2);
                let next = self.kind_ahead(1);
                let next_is_word = next == TokenKind::Limit || (next == TokenKind::Identifier && !has_suffix);
                !next_is_word && self.form_continues_with(1, FORM)
            }
        }
    }

    fn is_assignment_next(&self) -> bool {
        self.kind_ahead(1) == TokenKind::Symbol && is_assignment(self.text_ahead(1))
    }

    /// Reports the name an assignment follows for standing on the line of the closing `}` before it, where it goes on
    /// with the form, R-270; it starts the statement that a line break before it makes it.
    fn joined_statement_report(&mut self) {
        if self.is_report_due() {
            let span = self.span_here();
            let found = self.token_describe();
            let message = format!("{found} goes on with the form before it, being on the line of its `}}`");
            let diagnostic = Diagnostic::error(Code::UnexpectedToken, message)
                .with_primary(span, "a word of the form, not a new statement")
                .with_help("start the statement on a line of its own")
                .with_edit(Applicability::Certain, Span::new(self.file, span.start, span.start), "\n");
            self.tree.diagnostics.push(diagnostic);
        }
    }

    /// A form's word, the leading one with its label, `for:outer`. In `if 5. x: return;` the `.` is what is wrong, so
    /// nothing is reported behind the `x` either, R-142.
    fn form_word_read(&mut self, leads: bool) -> u32 {
        self.diagnosed_at += usize::from(!leads && self.position == self.diagnosed_at);
        let first = self.token_take();
        let label = if leads { self.label_read() } else { 0 };
        self.node_add(NodeKind::Word, first, [label, 0])
    }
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
    let matches_name = |item: &NamedItem| tree.kind(item.node) != NodeKind::Rename && item.place.matches_constants();
    let constants =
        if tree.named_items.iter().any(matches_name) { constants_find(tree, source) } else { BTreeMap::new() };
    let check = NamedItemCheck { tree, source, file, constants: &constants };
    let judged = tree.named_items.iter().filter(|item| item.place != ItemPlace::Unresolved);
    judged.filter_map(|&item| check.item_check(item)).collect()
}

/// The names of a file known at compile time, each with every place that gives it.
pub(crate) type Constants<'source> = BTreeMap<&'source [u8], Vec<Constant>>;

/// What gives a name its constant and the bytes that see it.
#[derive(Clone)]
pub(crate) struct Constant {
    seen: Range<u32>,
    kind: ConstantKind,
}
const _: () = assert!(size_of::<Constant>() == 12);

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConstantKind {
    /// A `const` or a scope line's parameter.
    Declared,
    /// A compile time parameter or a name of an `unroll for`.
    Expanded,
}

/// The two nodes of `field = name` and `field as name`.
pub(crate) struct FieldName {
    pub field: NodeIndex,
    pub name: NodeIndex,
}

/// What is wrong with an item that gives a field a name.
struct NameFault {
    message: &'static str,
    label: String,
    help: &'static str,
    /// The word that belongs between the two, none where the field alone says it.
    word: Option<&'static str>,
}

/// The named items of one file and the names it knows at compile time.
struct NamedItemCheck<'tree> {
    tree: &'tree SyntaxTree,
    source: &'tree [u8],
    file: FileId,
    constants: &'tree Constants<'tree>,
}

impl NamedItemCheck<'_> {
    fn item_check(&self, item: NamedItem) -> Option<Diagnostic> {
        let Self { tree, source, file, .. } = *self;
        if tree.kind(item.node) == NodeKind::WholePattern {
            return self.whole_name_check(item);
        }
        let renames = tree.kind(item.node) == NodeKind::Rename;
        let FieldName { field, name } = if renames {
            FieldName { field: tree.slot(item.node, 0)?, name: tree.slot(item.node, 1)? }
        } else {
            tree.field_named(item.node, source)?
        };
        let text = |node: NodeIndex| tree.tokens.text(tree.main_token(node), source);
        let is_seen = |kind: ConstantKind| item.place.matches_constants() && self.constant_seen(name, kind);
        let matches_constant = !renames && is_seen(ConstantKind::Declared);
        let fault = name_fault(item.place, renames, matches_constant, text(field), text(name))?;
        let is_unsure = item.place == ItemPlace::Literal || (!renames && is_seen(ConstantKind::Expanded));
        let applicability = if is_unsure { Applicability::Suggested } else { Applicability::Certain };
        let bytes = tree.byte_range(item.node);
        let mut diagnostic = Diagnostic::error(Code::PatternNameInvalid, fault.message)
            .with_primary(Span::new(file, bytes.start, bytes.end), fault.label)
            .with_note("in a pattern `as` gives a field its new name and `=` matches what is inside it")
            .with_help(fault.help);
        for edit in name_edits(tree, source, FieldName { field, name }, fault.word)? {
            let span = Span::new(file, edit.bytes.start, edit.bytes.end);
            diagnostic = diagnostic.with_edit(applicability, span, edit.text);
        }
        Some(diagnostic)
    }

    /// Whether a constant of `kind` gives the name at the node `name`, as seen from there.
    fn constant_seen(&self, name: NodeIndex, kind: ConstantKind) -> bool {
        let bytes = self.tree.byte_range(name);
        let given = self.constants.get(self.tree.tokens.text_between(bytes.clone(), self.source));
        given.is_some_and(|given| given.iter().any(|one| one.kind == kind && one.seen.contains(&bytes.start)))
    }

    /// `PatternNameInvalid` for a `name @ pattern`, R-212: where nothing binds a name, for a name that is none, and over a
    /// pattern that is a name itself or `_`, which one name says.
    fn whole_name_check(&self, item: NamedItem) -> Option<Diagnostic> {
        let Self { tree, source, file, .. } = *self;
        let name = tree.slot(item.node, 0)?;
        let pattern = tree.slot(item.node, 1)?;
        let text = |node: NodeIndex| String::from_utf8_lossy(tree.tokens.text(tree.main_token(node), source));
        let (name_bytes, pattern_bytes) = (tree.byte_range(name), tree.byte_range(pattern));
        let label = format!("`{}` would name the whole value", text(name));
        let report = |message: &str, label: String, help: &str, applicability: Applicability, removed: Range<u32>| {
            Diagnostic::error(Code::PatternNameInvalid, message)
                .with_primary(Span::new(file, name_bytes.start, pattern_bytes.end), label)
                .with_note("`name @ pattern` binds the whole value that the pattern matches")
                .with_help(help)
                .with_edit(applicability, Span::new(file, removed.start, removed.end), "")
        };
        let before_pattern = name_bytes.start..pattern_bytes.start;
        if item.place == ItemPlace::Literal {
            let message = "a value gives no name with `@`";
            return Some(report(message, label, "write the value alone", Applicability::Suggested, before_pattern));
        }
        if item.place == ItemPlace::Tested {
            let message = "`is` binds no name";
            return Some(report(message, label, "test the pattern alone", Applicability::Certain, before_pattern));
        }
        if text(name) == "_" {
            let label = "names nothing".to_owned();
            return Some(report(
                "`_` is no name",
                label,
                "write the pattern alone",
                Applicability::Certain,
                before_pattern,
            ));
        }
        let is_seen = |kind: ConstantKind| item.place.matches_constants() && self.constant_seen(pattern, kind);
        if tree.kind(pattern) != NodeKind::Identifier || is_seen(ConstantKind::Declared) {
            return None;
        }
        let label = format!("`{}` alone takes the same value", text(name));
        let is_unsure = is_seen(ConstantKind::Expanded);
        let applicability = if is_unsure { Applicability::Suggested } else { Applicability::Certain };
        let after_name = name_bytes.end..pattern_bytes.end;
        Some(report(
            "`@` over a pattern that takes every value",
            label,
            "write the one name",
            applicability,
            after_name,
        ))
    }
}

/// What is wrong with `field as name`, which `renames`, or `field = name`, `None` for one R-212 allows.
fn name_fault(place: ItemPlace, renames: bool, matches_constant: bool, field: &[u8], name: &[u8]) -> Option<NameFault> {
    let field_text = String::from_utf8_lossy(field);
    if place == ItemPlace::Literal {
        return Some(NameFault {
            message: "a literal gives no new name",
            label: format!("`{field_text}` is a field to build"),
            help: "write `=` before the field's value",
            word: Some("="),
        });
    }
    if name == b"_" {
        return renames.then(|| NameFault {
            message: "`_` is no name",
            label: "binds nothing".to_owned(),
            help: "match the field with `= _`",
            word: Some("="),
        });
    }
    if matches_constant {
        return None;
    }
    if field == name {
        return Some(NameFault {
            message: "a field renamed to its own name",
            label: format!("`{field_text}` alone binds the field under its own name"),
            help: "write the field alone",
            word: None,
        });
    }
    if renames {
        return None;
    }
    Some(NameFault {
        message: "`=` gives no new name",
        label: format!("binds the field `{field_text}` as `{}`", String::from_utf8_lossy(name)),
        help: "write `as` before the new name",
        word: Some("as"),
    })
}

/// A replacement of bytes of the source.
struct NameEdit {
    bytes: Range<u32>,
    text: String,
}
const _: () = assert!(size_of::<NameEdit>() == 32);

/// The edits that write `word` between a field and its name, or without one leave the field alone. With a comment
/// between the two only the word itself changes, and the comment stays where it is.
fn name_edits(tree: &SyntaxTree, source: &[u8], item: FieldName, word: Option<&str>) -> Option<Vec<NameEdit>> {
    let field_end = tree.byte_range(item.field).end;
    let name = tree.byte_range(item.name);
    let written = tree.tokens.range(significant_after(&tree.tokens, tree.main_token(item.field)));
    let between = source.get(field_end as usize..name.start as usize)?;
    let has_comment = between.trim_ascii().len() > (written.end - written.start) as usize;
    if !has_comment {
        return Some(vec![match word {
            Some(word) => NameEdit { bytes: field_end..name.start, text: format!(" {word} ") },
            None => NameEdit { bytes: field_end..name.end, text: String::new() },
        }]);
    }
    let Some(word) = word else {
        return Some(vec![
            NameEdit { bytes: written, text: String::new() },
            NameEdit { bytes: name, text: String::new() },
        ]);
    };
    let space_unless_blank = |byte: Option<&u8>| if byte.is_some_and(u8::is_ascii_whitespace) { "" } else { " " };
    let before = space_unless_blank(source[..written.start as usize].last());
    let after = space_unless_blank(source.get(written.end as usize));
    Some(vec![NameEdit { bytes: written, text: format!("{before}{word}{after}") }])
}

/// A node `constants_find` is still to visit.
struct ConstantVisit {
    node: NodeIndex,
    /// The file or the block around it, which sees a `const`.
    scope: NodeIndex,
    /// The function or the type around it, which sees its own parameters.
    holder: NodeIndex,
}
const _: () = assert!(size_of::<ConstantVisit>() == 12);

/// Takes the names `patterns` bind, emptying it: a name, a new name, and the names of what is inside a field.
pub fn names_bound<'source>(
    tree: &'source SyntaxTree,
    source: &'source [u8],
    patterns: &mut Vec<NodeIndex>,
    mut take: impl FnMut(&'source [u8]),
) {
    while let Some(name) = patterns.pop() {
        match tree.kind(name) {
            NodeKind::Identifier => take(tree.tokens.text(tree.main_token(name), source)),
            NodeKind::CompileTime => patterns.extend(tree.slot(name, 0)),
            NodeKind::Rename | NodeKind::Literal => patterns.extend(tree.slot(name, 1)),
            NodeKind::WholePattern => patterns.extend(tree.slot(name, 0).into_iter().chain(tree.slot(name, 1))),
            NodeKind::Chain => patterns.extend(tree.child_last(name)),
            NodeKind::ItemList | NodeKind::Tuple | NodeKind::Paren => patterns.extend(tree.children(name)),
            _ => {}
        }
    }
}

/// Every name a `const` of the file, its scope line's parameters, a compile time parameter or an `unroll for` gives,
/// with the scope that sees it.
pub(crate) fn constants_find<'source>(tree: &'source SyntaxTree, source: &'source [u8]) -> Constants<'source> {
    let root = SyntaxTree::ROOT;
    let mut constants = Constants::new();
    let mut open = vec![ConstantVisit { node: root, scope: root, holder: root }];
    let mut patterns = Vec::new();
    while let Some(ConstantVisit { node, mut scope, mut holder }) = open.pop() {
        match tree.kind(node) {
            NodeKind::Block => scope = node,
            NodeKind::Function | NodeKind::Struct | NodeKind::Union | NodeKind::Distinct => holder = node,
            _ => {}
        }
        if let Some(constant) = constant_patterns(tree, &ConstantVisit { node, scope, holder }, &mut patterns) {
            names_bound(tree, source, &mut patterns, |name| {
                constants.entry(name).or_default().push(constant.clone());
            });
        }
        open.extend(tree.children(node).map(|child| ConstantVisit { node: child, scope, holder }));
    }
    constants
}

/// Adds the patterns whose names the visited node makes constants to `patterns`, and says what those are; `None` for a
/// node that makes none.
fn constant_patterns(tree: &SyntaxTree, visit: &ConstantVisit, patterns: &mut Vec<NodeIndex>) -> Option<Constant> {
    let node = visit.node;
    let declared = || Constant { seen: tree.byte_range(visit.scope), kind: ConstantKind::Declared };
    let parameter = || Constant { seen: tree.byte_range(visit.holder), kind: ConstantKind::Expanded };
    match tree.kind(node) {
        NodeKind::Declaration => {
            let first = tree.main_token(node);
            let is_public = tree.tokens.kind(first) == TokenKind::Pub;
            let keyword = if is_public { significant_after(&tree.tokens, first) } else { first };
            if tree.tokens.kind(keyword) != TokenKind::Const {
                return None;
            }
            patterns.extend(tree.slot(node, 0));
            Some(declared())
        }
        NodeKind::ScopeLine => {
            let parameters = tree.slot(node, 1).into_iter().flat_map(|list| tree.children(list));
            patterns.extend(parameters.filter_map(|parameter| tree.slot(parameter, 0)));
            Some(declared())
        }
        // A type's parameters are known at compile time without a `$`, R-051.
        NodeKind::Parameter if tree.kind(visit.holder) != NodeKind::Function => {
            patterns.extend(tree.slot(node, 0));
            Some(parameter())
        }
        // `$name`, a parameter's or one its type binds, `Stack($T, $capacity)`.
        NodeKind::CompileTime => {
            patterns.extend(tree.slot(node, 0));
            Some(parameter())
        }
        // `unroll for pattern in ...`: the pattern stands after the two words, and what follows it sees its names.
        NodeKind::Form if tree.tokens.kind(tree.main_token(node)) == TokenKind::Unroll => {
            let pattern = tree.children(node).nth(2)?;
            patterns.push(pattern);
            let seen = tree.byte_range(pattern).end..tree.byte_range(node).end;
            Some(Constant { seen, kind: ConstantKind::Expanded })
        }
        _ => None,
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
        assert_eq!(texts("0xA.F_Fp0"), vec!["0xA.F_Fp0"]);
        assert_eq!(texts("0xA.F__Fp0"), vec!["0xA", ".", "F__Fp0"]);
        assert_eq!(texts("0xA.F_p0"), vec!["0xA", ".", "F_p0"]);
        assert_eq!(texts("0xA._Fp0"), vec!["0xA", ".", "_Fp0"]);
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
        for value in ["switch a { case _: { 1 }; } + 2", "1 + retry 3 { }", "{ a }-b", "fn() { }(1)", "{ a }.b"] {
            let body = format!("const x := {value};");
            assert!(statements(&body).1.contains(&Code::UnexpectedToken), "{body:?}");
        }
        assert_eq!(expression("(switch a { case _: { 1 }; }) + 2").matches("(chain (paren (switch").count(), 1);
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
            statement("switch shape { case .a(x), .b if x > 1 and let .some(y) := f(x): { y }; case _: {}; }"),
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
    fn parentheses_in_a_clause_take_a_membership_test() {
        let clause = |written: &str| {
            let read = expression(&format!("fn() requires {written} {{}}"));
            let read = read.strip_prefix("(function (parameter_list) (requires ").expect("a clause").to_owned();
            read.strip_suffix(") (block))").expect("a block").to_owned()
        };
        assert_eq!(
            clause("(T: Numeric or T == b8)"),
            "(paren (chain (named identifier:T identifier:Numeric) infix:or identifier:T infix:== identifier:b8))"
        );
        assert_eq!(
            clause("not T: A + B and (a or (not T: C))"),
            "(chain prefix:not (named identifier:T (chain identifier:A infix:+ identifier:B)) infix:and (paren (chain \
             identifier:a infix:or (paren (chain prefix:not (named identifier:T identifier:C))))))"
        );
        // With a `,` in them the parentheses are a tuple's, whose `name: T` is an element with its type.
        assert_eq!(
            clause("T == (a: u8, b: *u8)"),
            "(chain identifier:T infix:== (tuple (named identifier:a identifier:u8) (named identifier:b (chain \
             prefix:* identifier:u8))))"
        );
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
    fn a_splice_label_or_bound_stands_only_inside_a_quote() {
        let quoted = "quote { loop:$name limit $bound { break; } while:$name a limit $bound { b(); } };";
        assert_eq!(statements(quoted).1, []);
        for text in [
            "loop:$name { a(); }",
            "block:$name { a(); }",
            "while:$name a { b(); }",
            "loop limit $bound { a(); }",
            "loop limit iterations $bound { a(); }",
            "while a limit iterations $bound { b(); }",
            "let a := quote { b }; loop:$name { c(); }",
        ] {
            let source = format!("scope main;\nconst main := fn() {{ {text} }};\n");
            let tree = parse(source.as_bytes(), FileId(0), "main");
            assert_eq!(tree.diagnostics.len(), 1, "{text}: {:?}", tree.diagnostics);
            let span = tree.diagnostics[0].primary().expect("a primary label").span;
            assert_eq!(&source[span.start as usize..span.end as usize], "$", "{text}");
        }
    }

    #[test]
    fn a_limit_clause_joins_its_entries_with_and() {
        assert_eq!(
            expression("fn() limit depth 64 and calls 1 { }"),
            "(function (parameter_list) (limit word:depth number:64 word:calls number:1) (block))"
        );
        assert_eq!(
            statement("while a and b limit iterations 8 and calls 3 { }"),
            "(expression_statement (form word:while (chain identifier:a infix:and identifier:b) \
             (limit word:iterations number:8 word:calls number:3) (block)))"
        );
        assert_eq!(statements("loop limit depth 8 and { a(); }").1, [Code::UnexpectedToken]);
        assert_eq!(statements("while a limit iterations 8 and { b(); }").1, [Code::UnexpectedToken]);
    }

    #[test]
    fn a_let_or_a_label_in_an_operator_name_has_one_shape() {
        for name in ["(let _ := _ else {_})", "(if let _ := _ and _ {_} else _)", "(for:_ _ in _ {_})"] {
            assert_eq!(expression(name), "operator_name:(", "{name}");
        }
        for text in ["(let _ := found)", "(_ := found)", "(let _ := _)", "(for: _ in _ {_})", "(limit: _)"] {
            let source = format!("scope main;\nconst x := {text};\n");
            let tree = parse(source.as_bytes(), FileId(0), "main");
            assert!(!tree.kinds.contains(&NodeKind::OperatorName), "{text}");
            assert!(tree.has_errors(), "{text}");
        }
    }

    #[test]
    fn operator_names_members_and_conversions() {
        assert_eq!(statement("pub const (_ + _) := f;"), "(declaration operator_name:( identifier:f)");
        assert_eq!(
            statement("const Price.(_ + _) := f;"),
            "(declaration (member_operator identifier:Price operator_name:() identifier:f)"
        );
        assert_eq!(statement("const (if _ {_} else _) := f;"), "(declaration operator_name:( identifier:f)");
        assert_eq!(statement("const (clamp _ to _) := f;"), "(declaration operator_name:( identifier:f)");
        assert_eq!(expression("(retry x)"), "(paren (form word:retry identifier:x))");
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
            ["const x := (1 2;\n}", "}}}", "fn ( { [ ;", "switch x { 1 2 case _: {}; }", "const := ;", "@", "x.;"];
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
            ("switch x { case 5.: { }; }", "switch x { case 5.0: { }; }"),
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
        for body in ["let a := 5. y;", "let a := f(5. y);", "let a := 5. u8.(3);", "if 5. x: return;"] {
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
        "switch x { case 1: { }; }",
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

    /// The missing `;` is not what is wrong behind an operator that is postfix by its spaces.
    #[test]
    fn an_operator_with_no_space_on_its_left_is_reported_where_it_stands() {
        let reported = |expression: &str| {
            let source = format!("scope main;\n\nconst main := fn() {{ x = {expression}; }};\n");
            let tree = parse(source.as_bytes(), FileId(0), "main");
            let [diagnostic] = &tree.diagnostics[..] else { panic!("one error: {:?}", tree.diagnostics) };
            let span = diagnostic.primary().expect("a primary span").span;
            (source[span.start as usize..span.end as usize].to_owned(), diagnostic.edits.len())
        };
        for (expression, operator) in [("a+ b", "+"), ("f(1)- 2", "-"), ("g(a[0]<< b)", "<<"), ("a.. b", "..")] {
            assert_eq!(reported(expression), (operator.to_owned(), 0), "{expression}");
        }
        for expression in ["a! b", "a? b"] {
            assert_eq!(reported(expression), (String::new(), 1), "{expression} misses a `;`");
        }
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
        assert_eq!(expression("{-x}"), expression("{ -x }"));
        assert_eq!(expression("{ y!}"), expression("{ y! }"));
        assert_eq!(expression("{ y;-z }"), expression("{ y; -z }"));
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
        assert!(statements("switch x { case _: {}; }\nloop { }\nblock:b { }\n[a] { }\n").1.is_empty());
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
