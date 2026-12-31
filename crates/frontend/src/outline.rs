//! The outline of a file of `std/` or of a shipped library's binding: where each top level declaration stands, what it
//! is named and what kind it is, read in one pass over the bytes without a token or a tree, so a program pays for the
//! declarations it uses and the rest of the file costs its bytes alone, COMPILER_SPEC, Salsa. A file whose shape the
//! pass does not know has no outline and is parsed whole; a declaration whose inside does not parse says so where it is
//! first read.
//!
//! `outline_read` goes from the file's bytes to its `Outline`:
//!
//! 1. `structural_read` finds the structural bytes, which bracket, quote or end something, 64 at a time.
//! 2. `scope_line` reads the scope's stated name.
//! 3. `declaration` reads the head of each declaration, skips from one structural byte to the next to its
//!    `;`, and `entry_push` adds the entry.
//! 4. `index_build` links the entries by their names.

use std::collections::BTreeMap;

use crate::database::DeclarationKind;
use crate::summary::EMBED_NAME;
use crate::syntax::{
    SOURCE_LENGTH_MAX, TokenKind, character_scan, is_identifier_continue, is_identifier_start, is_symbol,
    is_whitespace, run_end,
};

/// The function of `std/meta` a constant that declares precedence groups calls.
const GROUPS_FUNCTION: &[u8] = b"precedence_groups";

/// No entry, at the end of a chain.
const ENTRY_NONE: u32 = u32::MAX;

/// One top level declaration.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OutlineEntry {
    /// `name_key` of its name, which is its `Declaration::signature` too.
    pub key: u64,
    /// The declaration's bytes, its marks first and its `;` last.
    pub span: [u32; 2],
    /// The name as written, `Slice.(_[_])`.
    pub name: [u32; 2],
    /// Where the owner's spelling ends, the name's start for a name without one.
    pub owner_end: u32,
    /// Its place among the declarations of its name, in source order.
    pub ordinal: u32,
    /// The next entry of its bucket, in source order.
    next: u32,
    pub kind: DeclarationKind,
    pub public: bool,
    /// Whether it declares an operator, attached or free.
    pub operator: bool,
    /// Whether a scope pattern binds it, `const .{ area } := scope "geometry";`, whose span each of its names has.
    pub in_pattern: bool,
}
const _: () = assert!(size_of::<OutlineEntry>() == 40);

impl OutlineEntry {
    /// Whether it is a free operator's function, `(_ and _)`, which may be a template.
    pub fn is_free_operator(&self) -> bool {
        self.operator && self.owner_end == self.name[0] && self.kind == DeclarationKind::Function
    }
}

/// What one pass over a file finds. Every range is one of the file's bytes, every list in source order.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Outline {
    /// The scope line's stated name.
    pub scope_name: [u32; 2],
    pub entries: Vec<OutlineEntry>,
    /// Each `scope "path"` anywhere in the file, the string with its quotes.
    pub imports: Vec<[u32; 2]>,
    /// The path of each `name.embed("path")` anywhere in the file, the string with its quotes, R-105.
    pub embeds: Vec<[u32; 2]>,
    /// The entries with a `@lang` mark.
    pub marked: Vec<u32>,
    /// The operators whose heads say what a symbol folds as, whatever their owner: the first of each symbol and each one
    /// under another mark than the one before it. One without a mark says nothing more after another of its symbol.
    pub heads: Vec<u32>,
    /// The attached declarations without a value, nor a mark that says what runs in its place, each of which may make
    /// its owner a shape, R-223.
    pub required: Vec<u32>,
    /// The constants that call `precedence_groups`.
    pub groups: Vec<u32>,
    /// The first entry of each bucket, their count a power of two.
    buckets: Vec<u32>,
}

/// `is_identifier_continue` of every byte, since the pass reads each name, the hash of it included, byte by byte.
const WORD_BYTES: [bool; 256] = {
    let mut held = [false; 256];
    let mut byte = 0;
    while byte < 256 {
        held[byte] = is_identifier_continue(byte as u8);
        byte += 1;
    }
    held
};

/// The hash of a name's bytes read so far, but for its whitespace, so no spelling of an operator differs: FNV-1a, whose
/// one multiplication a byte beats a wider hash's setup on names this short.
#[derive(Clone, Copy)]
struct NameKey {
    hash: u64,
}
const _: () = assert!(size_of::<NameKey>() == 8);

impl NameKey {
    const EMPTY: Self = Self { hash: 0xCBF2_9CE4_8422_2325 };

    /// Adds a byte that is no whitespace.
    fn push(&mut self, byte: u8) {
        self.hash = (self.hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01B3);
    }
}

/// The key of a name, given in parts.
pub fn name_key<'part>(parts: impl IntoIterator<Item = &'part [u8]>) -> u64 {
    let mut key = NameKey::EMPTY;
    parts.into_iter().flatten().filter(|&&byte| !is_whitespace(byte)).for_each(|&byte| key.push(byte));
    key.hash
}

impl Outline {
    /// The free operators that are functions, the forms among them.
    pub fn free_operators(&self) -> impl Iterator<Item = &OutlineEntry> {
        self.entries.iter().filter(|entry| entry.is_free_operator())
    }

    /// The entries of a name, by its key, in source order.
    pub fn named(&self, key: u64) -> impl Iterator<Item = &OutlineEntry> {
        let first = self.buckets.get(self.bucket(key)).copied().unwrap_or(ENTRY_NONE);
        let entry = |index: u32| self.entries.get(index as usize);
        std::iter::successors(entry(first), move |before| entry(before.next)).filter(move |entry| entry.key == key)
    }

    /// The entry of a declaration, by its name's key and its ordinal.
    pub fn find(&self, key: u64, ordinal: u32) -> Option<&OutlineEntry> {
        self.named(key).find(|entry| entry.ordinal == ordinal)
    }

    fn bucket(&self, key: u64) -> usize {
        // The high half folded in, since a multiplication carries upwards alone.
        (key ^ (key >> 32)) as usize & self.buckets.len().saturating_sub(1)
    }
}

// ------------------------------------------------------------------------------------------------------------- the pass

/// How many bytes one word of `structural_read` is of.
const BLOCK: usize = 64;

/// A byte that opens or closes a bracket, a string, a character or a comment, escapes one in them, or ends a statement
/// or its head. Each comparison ignores one or two bits, so it accepts `#`, `&`, `9`, `?` or `|` too, which every reader
/// skips.
fn is_structural(byte: u8) -> bool {
    (byte | 0x20 == b'{')
        | (byte | 0x21 == b'}') // `]` and `\\`
        | (byte & 0xFE == b'(') // `)`
        | (byte & 0xFA == b'"') // `'`
        | (byte | 0x06 == b'?') // `;` and `=`
        | (byte == b'/')
}

/// A bit for each structural byte of the file, the first byte of a block the lowest of its word, so a search passes
/// over a whole block of others at once. The last block is filled up with zeros, which are none.
fn structural_read(source: &[u8]) -> Vec<u64> {
    let bits = |block: &[u8; BLOCK]| {
        let held = block.map(|byte| u8::from(is_structural(byte)));
        let (eights, _) = held.as_chunks::<8>();
        // The multiplication moves the low bit of byte `n` to bit `56 + n`.
        let gathered = |eight: &[u8; 8]| u64::from_le_bytes(*eight).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        eights.iter().rev().fold(0, |bits, eight| bits << 8 | gathered(eight))
    };
    let (blocks, rest) = source.as_chunks::<BLOCK>();
    let mut last = [0; BLOCK];
    last[..rest.len()].copy_from_slice(rest);
    blocks.iter().chain([&last]).map(bits).collect()
}

/// What `structural_read` finds in a file.
struct StructuralBytes {
    blocks: Vec<u64>,
}

/// The structural bytes from a position on: those left of its block, and every block after it.
struct StructuralUnread {
    block: usize,
    bits: u64,
}
const _: () = assert!(size_of::<StructuralUnread>() == 16);

impl StructuralBytes {
    fn unread_from(&self, position: usize) -> StructuralUnread {
        let block = position / BLOCK;
        let bits = self.blocks.get(block).map_or(0, |bits| bits & (u64::MAX << (position % BLOCK)));
        StructuralUnread { block, bits }
    }

    /// Takes the next structural byte and returns where it stands; `None` at the end of the file.
    fn take(&self, unread: &mut StructuralUnread) -> Option<usize> {
        while unread.bits == 0 {
            unread.block += 1;
            unread.bits = *self.blocks.get(unread.block)?;
        }
        let at = unread.block * BLOCK + unread.bits.trailing_zeros() as usize;
        unread.bits &= unread.bits - 1;
        Some(at)
    }
}

/// Reads the file, as characters and as bytes.
struct Pass<'source> {
    characters: &'source str,
    source: &'source [u8],
    position: usize,
    structural: StructuralBytes,
    outline: Outline,
    /// The mark of the last head in `Outline::heads` of each symbol, by the symbol's key.
    head_groups: BTreeMap<u64, &'source [u8]>,
    /// Where the last comment ends.
    comment_end: usize,
}

/// What a mark says that the outline tells apart. `@lang`, by which the compiler finds the declaration, is an `Item`,
/// `@intrinsic` and `@c_import`, which say what runs in a function's place, are an `Implementation`, and the argument
/// of `@precedence` says how an operator folds.
enum Mark {
    Item,
    Implementation,
    Precedence,
    Other,
}

/// What stands before a declaration's `:`. `key` and `symbol` are `name_key` of the name and of an operator's name
/// without its owner; `implemented` says that a mark tells what runs in a function's place, so that it is one without a
/// body, `in_pattern` that a scope pattern binds it, `group` is the argument of its `@precedence`, empty without one, and `pattern_names` are the names its scope
/// pattern binds, in source order, each a declaration of its own.
#[derive(Default)]
struct Head {
    name: [usize; 2],
    key: u64,
    symbol: u64,
    owner_end: usize,
    operator: bool,
    public: bool,
    /// Whether it has a `@lang` mark.
    marked: bool,
    implemented: bool,
    in_pattern: bool,
    group: [usize; 2],
    pattern_names: Vec<[usize; 2]>,
}

/// What an item of a scope pattern does. `Name` binds the name that stands here, and `Nested` takes apart a scope by
/// the pattern that starts at the position.
enum PatternItem {
    Name([usize; 2]),
    Nested,
}

/// The braces of a declaration's value that stand outside brackets: where the last one ends, how many there are and how
/// many of them hold the members of a type written in place, `fn() -> struct { line: u64; } { ... }`.
#[derive(Clone, Copy)]
struct Closed {
    end: usize,
    count: u32,
    type_count: u32,
}

/// Whether the last word of `text` is `word`, with nothing after it.
fn ends_with_word(text: &[u8], word: &[u8]) -> bool {
    let rest = text.strip_suffix(word);
    rest.is_some_and(|rest| rest.last().is_none_or(|&byte| !is_identifier_continue(byte)))
}

/// The outline of a file, `None` for one the pass does not know, which its tree then says all about: a text that is not
/// UTF-8, a file without a scope line, a top level item that is no `const`, a pattern over a value, a bracket too many
/// or too few.
pub fn outline_read(source: &[u8]) -> Option<Outline> {
    if source.len() > SOURCE_LENGTH_MAX {
        return None;
    }
    let characters = std::str::from_utf8(source).ok()?;
    let structural = StructuralBytes { blocks: structural_read(source) };
    // A declaration of `std/` takes about 140 bytes, its documentation among them.
    let outline = Outline { entries: Vec::with_capacity(source.len() / 128 + 1), ..Outline::default() };
    let mut pass =
        Pass { characters, source, position: 0, structural, outline, head_groups: BTreeMap::new(), comment_end: 0 };
    pass.scope_line()?;
    while pass.trivia_skip() {
        pass.declaration()?;
    }
    pass.outline.index_build();
    Some(pass.outline)
}

/// Whether parentheses hold a name or a path alone, `(count)`, which declares no operator where no owner stands before
/// it, as in `Score.(_)`.
fn is_name_in_parentheses(text: &[u8]) -> bool {
    let is_parenthesis = |byte: &u8| is_whitespace(*byte) || matches!(byte, b'(' | b')');
    let start = text.iter().position(|byte| !is_parenthesis(byte)).unwrap_or(text.len());
    let end = text.iter().rposition(|byte| !is_parenthesis(byte)).map_or(start, |last| last + 1);
    let is_name = |part: &[u8]| !part.is_empty() && part.iter().all(|&byte| is_identifier_continue(byte));
    text[start..end].split(|&byte| byte == b'.').all(|part| is_name(part.trim_ascii()))
}

impl<'source> Pass<'source> {
    fn peek(&self) -> Option<u8> {
        self.source.get(self.position).copied()
    }

    /// The end of the identifier's bytes from `position`.
    fn word_end(&self, position: usize) -> usize {
        run_end(self.source, position, |byte| WORD_BYTES[usize::from(byte)])
    }

    fn line_end(&self, position: usize) -> usize {
        self.characters[position..].find('\n').map_or(self.source.len(), |length| position + length)
    }

    fn text(&self, [from, to]: [usize; 2]) -> &'source [u8] {
        self.source.get(from..to).unwrap_or_default()
    }

    /// Skips whitespace and comments; whether anything follows.
    fn trivia_skip(&mut self) -> bool {
        while let Some(byte) = self.peek() {
            match byte {
                b' ' | b'\t' | b'\n' | b'\r' => self.position += 1,
                b'/' if self.source.get(self.position + 1) == Some(&b'/') => self.comment_skip(self.position),
                _ => return true,
            }
        }
        false
    }

    fn comment_skip(&mut self, at: usize) {
        self.comment_end = self.line_end(at);
        self.position = self.comment_end;
    }

    /// Skips the word here and returns it, empty for anything else.
    fn word(&mut self) -> &'source [u8] {
        let start = self.position;
        if self.peek().is_some_and(is_identifier_start) {
            self.position = self.word_end(start);
        }
        self.text([start, self.position])
    }

    /// `word`, empty for a reserved one.
    fn name(&mut self) -> &'source [u8] {
        let word = self.word();
        if TokenKind::keyword(word).is_some() { &[] } else { word }
    }

    /// Skips `expected` where it is the whole word here.
    fn eat_word(&mut self, expected: &[u8]) -> bool {
        let rest = &self.source[self.position..];
        let found =
            rest.starts_with(expected) && !rest.get(expected.len()).is_some_and(|&byte| is_identifier_continue(byte));
        self.position += if found { expected.len() } else { 0 };
        found
    }

    fn eat(&mut self, expected: u8) -> bool {
        let found = self.peek() == Some(expected);
        self.position += usize::from(found);
        found
    }

    /// `scope name;`, or with parameters and their `requires`, which only what reads one of them looks at.
    fn scope_line(&mut self) -> Option<()> {
        self.trivia_skip();
        if self.word() != b"scope" {
            return None;
        }
        self.trivia_skip();
        let start = self.position;
        if self.name().is_empty() {
            return None;
        }
        self.outline.scope_name = [start as u32, self.position as u32];
        self.trivia_skip();
        if self.peek() == Some(b'(') {
            self.brackets_skip()?;
            self.trivia_skip();
            if self.word_at(self.position) == b"requires" {
                loop {
                    let at = self.structural_take()?;
                    if self.source[at] == b';' {
                        return Some(());
                    }
                    self.bracket_or_text_skip(at)?;
                }
            }
        }
        self.eat(b';').then_some(())
    }

    /// Moves past the next structural byte and returns where it stands; `None` at the end of the file.
    fn structural_take(&mut self) -> Option<usize> {
        let at = self.structural.take(&mut self.structural.unread_from(self.position))?;
        self.position = at + 1;
        Some(at)
    }

    /// Skips the bracket with all it holds, the string, the character or the comment that starts with the structural byte
    /// at `at`, just passed. `None` where a bracket closes that never opened or never closes and where a string does not
    /// end.
    fn bracket_or_text_skip(&mut self, at: usize) -> Option<()> {
        match self.source[at] {
            b'(' | b'[' | b'{' => self.brackets_close(),
            b')' | b']' | b'}' => None,
            // The padding of a name, R-122, which this pass does not read.
            b'\\' => None,
            b'"' | b'\'' | b'/' => self.quoted_or_comment_skip(at),
            _ => Some(()),
        }
    }

    /// Skips to behind the end of the bracket that opened just before the position.
    fn brackets_close(&mut self) -> Option<()> {
        let mut depth = 1u32;
        let mut unread = self.structural.unread_from(self.position);
        loop {
            let at = self.structural.take(&mut unread)?;
            match self.source[at] {
                b'(' | b'[' | b'{' => depth += 1,
                b')' | b']' | b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        self.position = at + 1;
                        return Some(());
                    }
                }
                b'\\' => return None,
                b'"' | b'\'' | b'/' => {
                    self.position = at + 1;
                    self.quoted_or_comment_skip(at)?;
                    unread = self.structural.unread_from(self.position);
                }
                _ => {}
            }
        }
    }

    /// Skips the string, the character or the comment that starts at `at`; a `/` that starts none is a symbol.
    fn quoted_or_comment_skip(&mut self, at: usize) -> Option<()> {
        match self.source[at] {
            b'"' => self.position = self.string_end(at)?,
            b'\'' => {
                let character = character_scan(self.source, at);
                self.position = character.end;
                return (character.kind == TokenKind::Character).then_some(());
            }
            _ if self.source.get(at + 1) == Some(&b'/') => {
                // A comment before the path of an import or an embed hides the path from the pass.
                if self.follows_scope(at) || self.follows_embed(at) {
                    return None;
                }
                self.comment_skip(at);
            }
            _ => {}
        }
        Some(())
    }

    /// The end of the string whose `"` stands at `at`, the path of an import or an embed noted.
    fn string_end(&mut self, at: usize) -> Option<usize> {
        let source = self.source;
        let before = source[..at].iter().rev();
        let word = at - before.take_while(|&&byte| is_identifier_continue(byte)).count();
        // `name"text"` is raw, R-195; a reserved word before a `"` is a word of its own.
        let is_prefix = is_identifier_start(source[word]) && TokenKind::keyword(&source[word..at]).is_none();
        let mut unread = self.structural.unread_from(at + 1);
        let end = loop {
            let found = self.structural.take(&mut unread)?;
            match source[found] {
                b'"' => break found + 1,
                b'\\' if !is_prefix || source.get(found + 1) == Some(&b'"') => {
                    unread = self.structural.unread_from(found + 2);
                }
                _ => {}
            }
        };
        if !is_prefix && self.follows_scope(at) {
            self.outline.imports.push([at as u32, end as u32]);
        }
        if self.follows_embed(word) {
            self.embed_push([word, end])?;
        }
        Some(end)
    }

    /// Whether the last word before `at`, whitespace alone between, is `scope` and no comment's.
    fn follows_scope(&self, at: usize) -> bool {
        let before = self.source[..at].trim_ascii_end();
        before.len() > self.comment_end && ends_with_word(before, b"scope")
    }

    /// Whether the word before `at` is `embed` and no comment's, whitespace and the `(` of a call alone between.
    fn follows_embed(&self, at: usize) -> bool {
        let before = self.source[..at].trim_ascii_end();
        let callee = before.strip_suffix(b"(").unwrap_or(before).trim_ascii_end();
        before.len() > self.comment_end && ends_with_word(callee, EMBED_NAME)
    }

    /// Notes the path of `name.embed("path")`, the way `std/` writes it; `None` for any other text around the string,
    /// where only a tree tells whether it is a call with this one argument.
    fn embed_push(&mut self, [start, end]: [usize; 2]) -> Option<()> {
        let callee = self.source[..start].trim_ascii_end().strip_suffix(b"(")?;
        let scope = callee.strip_suffix(EMBED_NAME)?.strip_suffix(b".")?;
        let name_length = scope.iter().rev().take_while(|&&byte| is_identifier_continue(byte)).count();
        let (before, name) = scope.split_at(scope.len() - name_length);
        let is_name = name.first().is_some_and(|&byte| is_identifier_start(byte)) && TokenKind::keyword(name).is_none();
        let rest = self.source[end..].trim_ascii_start();
        let after_comma = rest.strip_prefix(b",").map_or(rest, <[u8]>::trim_ascii_start);
        if !is_name || self.may_hold_label(before) || !after_comma.starts_with(b")") || self.source[start] != b'"' {
            return None;
        }
        self.outline.embeds.push([start as u32, end as u32]);
        Some(())
    }

    /// Whether a name after `before` may be a label, as in `break file.embed("path")`, which calls the enum literal
    /// `.embed`. What a comment hides may be the `break`. The label of a form, `while:file .embed("path")`, has a space
    /// after it, so no name touches the `.` there.
    fn may_hold_label(&self, before: &[u8]) -> bool {
        let before = before.trim_ascii_end();
        before.len() <= self.comment_end || ends_with_word(before, b"break")
    }

    /// Skips the bracket that opens here with all it holds.
    fn brackets_skip(&mut self) -> Option<()> {
        self.position += 1;
        self.brackets_close()
    }

    /// `@mark(arguments) pub const name := value;`, or with a type and then with a value or without.
    fn declaration(&mut self) -> Option<()> {
        let start = self.position;
        let head = self.head()?;
        if !self.eat(b':') {
            return None;
        }
        let typed = !self.eat(b'=');
        self.trivia_skip();
        let first = self.position;
        let mut value = (!typed).then_some(first);
        let mut closed = Closed { end: first, count: 0, type_count: 0 };
        loop {
            let at = self.structural_take()?;
            match self.source[at] {
                b';' => break,
                b'{' => {
                    let type_count = closed.type_count + u32::from(self.opens_type(at));
                    self.brackets_close()?;
                    closed = Closed { end: self.position, count: closed.count + 1, type_count };
                }
                // The first `=` outside brackets that is no comparison of a `requires` starts the value.
                b'=' if value.is_none() => {
                    if !self.is_comparison()? {
                        self.trivia_skip();
                        value = Some(self.position);
                        (closed.count, closed.type_count) = (0, 0);
                    }
                }
                _ => self.bracket_or_text_skip(at)?,
            }
        }
        let end = self.position;
        let kind = match value {
            Some(value) => self.value_kind(&head, [value, end], closed, typed)?,
            None if self.word_at(first) == b"fn" => DeclarationKind::Function,
            None => DeclarationKind::Constant,
        };
        if head.pattern_names.is_empty() {
            if value.is_none() && !head.implemented && head.owner_end > head.name[0] {
                self.outline.required.push(self.outline.entries.len() as u32);
            }
            self.entry_push([start, end], &head, kind);
            return Some(());
        }
        // A pattern over a value binds its parts, R-212, which only a tree tells apart.
        if typed || !matches!(kind, DeclarationKind::Alias | DeclarationKind::Import) {
            return None;
        }
        for &name in &head.pattern_names {
            let key = name_key([self.text(name)]);
            let bound = Head {
                name,
                key,
                owner_end: name[0],
                marked: head.marked,
                public: head.public,
                in_pattern: true,
                ..Head::default()
            };
            self.entry_push([start, end], &bound, DeclarationKind::Alias);
        }
        Some(())
    }

    /// The names that the scope pattern here binds, `.{ area, volume as size, solid = .{ cube } }`, R-021, the position
    /// left behind it; `None` for any other shape.
    fn pattern_names(&mut self) -> Option<Vec<[usize; 2]>> {
        let mut names = Vec::new();
        let mut depth = 0;
        loop {
            if self.eat(b'.') {
                if !self.eat(b'{') {
                    return None;
                }
                depth += 1;
            } else {
                match self.pattern_item()? {
                    PatternItem::Nested => continue,
                    PatternItem::Name(name) => names.push(name),
                }
                self.trivia_skip();
                if !self.eat(b',') && self.peek() != Some(b'}') {
                    return None;
                }
            }
            self.trivia_skip();
            while self.eat(b'}') {
                depth -= 1;
                if depth == 0 {
                    return (!names.is_empty()).then_some(names);
                }
                self.trivia_skip();
                self.eat(b',');
                self.trivia_skip();
            }
        }
    }

    /// One item of a scope pattern: `area`, `volume as size`, `volume = size` or the `solid = ` before a pattern.
    fn pattern_item(&mut self) -> Option<PatternItem> {
        let field = self.name_range()?;
        self.trivia_skip();
        let is_matched = self.eat(b'=');
        let is_renamed = !is_matched && self.word_at(self.position) == b"as";
        if is_renamed {
            self.word();
        }
        if !is_matched && !is_renamed {
            return Some(PatternItem::Name(field));
        }
        self.trivia_skip();
        if is_matched && self.peek() == Some(b'.') {
            return Some(PatternItem::Nested);
        }
        Some(PatternItem::Name(self.name_range()?))
    }

    /// Skips the name here and returns where it stands, `None` for anything else.
    fn name_range(&mut self) -> Option<[usize; 2]> {
        let start = self.position;
        let is_name = !self.name().is_empty();
        is_name.then_some([start, self.position])
    }

    /// Whether the `{` at `at` opens the members of a type written in place, not the block behind `is .struct`.
    fn opens_type(&self, at: usize) -> bool {
        let before = self.source[..at].trim_ascii_end();
        let word = before.len() - before.iter().rev().take_while(|&&byte| is_identifier_continue(byte)).count();
        let (behind, word) = before.split_at(word);
        before.len() > self.comment_end && !behind.ends_with(b".") && matches!(word, b"struct" | b"union" | b"enum")
    }

    /// Whether the `=` just passed is of a `==`, `!=`, `<=` or `>=`, itself passed whole; `None` for one of another
    /// symbol, which only the lexer takes apart.
    fn is_comparison(&mut self) -> Option<bool> {
        let at = self.position - 1;
        let start = at - self.source[..at].iter().rev().take_while(|&&byte| is_symbol(byte)).count();
        let end = run_end(self.source, at, is_symbol);
        self.position = end;
        match &self.source[start..end] {
            b"=" => Some(false),
            b"==" | b"!=" | b"<=" | b">=" => Some(true),
            _ => None,
        }
    }

    /// Skips a tag behind its `#`, `path.Name.{ field = value }`, R-073, which its declaration's copy holds.
    fn tag_skip(&mut self) -> Option<()> {
        if self.name().is_empty() {
            return None;
        }
        loop {
            let is_member = self.eat(b'.');
            match self.peek() {
                Some(b'(' | b'[') if !is_member => self.brackets_skip()?,
                Some(b'{') if is_member => self.brackets_skip()?,
                Some(byte) if is_member && is_identifier_start(byte) => {
                    self.word();
                }
                _ => return (!is_member).then_some(()),
            }
        }
    }

    /// Reads the name of a mark behind its `@` and says which it is; `None` for a mark of the scope line, or none.
    fn mark_read(&mut self) -> Option<Mark> {
        if self.eat_word(b"intrinsic") || self.eat_word(b"c_import") {
            return Some(Mark::Implementation);
        }
        if self.eat_word(b"precedence") {
            return Some(Mark::Precedence);
        }
        if self.eat_word(b"lang") {
            return Some(Mark::Item);
        }
        match self.word() {
            b"single" | b"override_syntax" | b"" => None,
            _ => Some(Mark::Other),
        }
    }

    /// Skips the word here and adds it to `key`; `None` for anything else.
    fn word_push(&mut self, key: &mut NameKey) -> Option<()> {
        self.peek().filter(|&byte| is_identifier_start(byte))?;
        for &byte in &self.source[self.position..] {
            if !WORD_BYTES[usize::from(byte)] {
                break;
            }
            key.push(byte);
            self.position += 1;
        }
        Some(())
    }

    /// The marks and tags, `pub`, `const` and the name.
    fn head(&mut self) -> Option<Head> {
        let mut head = Head::default();
        let mut is_tagged = false;
        loop {
            if self.eat(b'#') {
                is_tagged = true;
                self.tag_skip()?;
                self.trivia_skip();
                continue;
            }
            if !self.eat(b'@') {
                break;
            }
            let mark = self.mark_read()?;
            let arguments = self.position;
            if self.peek() == Some(b'(') {
                self.brackets_skip()?;
            }
            match mark {
                Mark::Item => head.marked = true,
                Mark::Implementation => head.implemented = true,
                Mark::Precedence => head.group = [arguments, self.position],
                Mark::Other => {}
            }
            self.trivia_skip();
        }
        if self.eat_word(b"pub") {
            head.public = true;
            self.trivia_skip();
        }
        if !self.eat_word(b"const") {
            return None;
        }
        self.trivia_skip();
        let start = self.position;
        head.owner_end = start;
        // The first name of a pattern alone holds its tags, which only a tree tells.
        if self.peek() == Some(b'.') && !is_tagged {
            head.pattern_names = self.pattern_names()?;
            head.name = [start, self.position];
            self.trivia_skip();
            return Some(head);
        }
        let mut key = NameKey::EMPTY;
        if self.peek() != Some(b'(') {
            // `type.(?_)` is the one name whose owner is a reserved word.
            self.word_push(&mut key)?;
            // The owner may be a path of its own, `time.Instant.to_sql`.
            while self.eat(b'.') {
                head.owner_end = self.position - 1;
                if self.peek() == Some(b'(') {
                    break;
                }
                key.push(b'.');
                self.word_push(&mut key)?;
            }
        }
        head.operator = self.peek() == Some(b'(');
        // Between an owner and its operator stands a `.`, which `const T(_ + _)` lacks.
        if head.operator && self.position > start && self.source[self.position - 1] != b'.' {
            return None;
        }
        if head.operator {
            self.brackets_skip()?;
            if head.owner_end == start && is_name_in_parentheses(self.text([start, self.position])) {
                return None;
            }
            let mut symbol = NameKey::EMPTY;
            for &byte in self.text([head.owner_end, self.position]).iter().filter(|&&byte| !is_whitespace(byte)) {
                symbol.push(byte);
                key.push(byte);
            }
            head.symbol = symbol.hash;
        }
        head.key = key.hash;
        head.name = [start, self.position];
        // `(_ // _)` is a comment, which the pass took for a part of the name.
        if self.comment_end > start {
            return None;
        }
        self.trivia_skip();
        Some(head)
    }

    /// What the value from `start` to its `;` before `end` declares; `None` where only a tree tells.
    fn value_kind(
        &mut self,
        head: &Head,
        [start, end]: [usize; 2],
        closed: Closed,
        typed: bool,
    ) -> Option<DeclarationKind> {
        // `fn() { ... }()`, `struct { ... }.name` and `struct { ... }.{ ... }` are values, no functions and types.
        let rest = self.text([closed.end, end - 1]).trim_ascii();
        let is_whole = rest.is_empty() || rest.starts_with(b"requires");
        // An attached name or an operator over a path is a constant of its own.
        let names = !(typed || head.operator || head.owner_end > head.name[0]);
        let kind = match TokenKind::keyword(self.word_at(start)) {
            Some(TokenKind::Fn) if closed.count == closed.type_count => {
                self.function_type_check([start, end])?;
                // Without a body it names a type, R-071, unless a mark says what runs in its place.
                if head.implemented { DeclarationKind::Function } else { DeclarationKind::Constant }
            }
            Some(TokenKind::Fn) => {
                let has_body = is_whole && closed.count == closed.type_count + 1;
                return has_body.then_some(DeclarationKind::Function);
            }
            Some(TokenKind::Struct) if closed.count > 1 => self.struct_literal_check([start, end])?,
            Some(TokenKind::Struct | TokenKind::Union | TokenKind::Enum) => {
                return (is_whole && closed.count == 1).then_some(DeclarationKind::Type);
            }
            Some(TokenKind::Distinct) => DeclarationKind::Type,
            Some(TokenKind::Pub) => {
                self.position = start + b"pub".len();
                self.trivia_skip();
                let kind = TokenKind::keyword(self.word_at(self.position));
                self.position = end;
                return (kind == Some(TokenKind::Distinct)).then_some(DeclarationKind::Type);
            }
            // A scope written in place, `scope { ... }`, is a value of a later phase.
            Some(TokenKind::Scope) if closed.count > 0 => {
                (is_whole && closed.count == 1).then_some(DeclarationKind::Constant)?
            }
            Some(TokenKind::Scope) => {
                self.import_check([start, end])?;
                DeclarationKind::Import
            }
            Some(_) => DeclarationKind::Constant,
            None if self.is_path(start, end) && names => DeclarationKind::Alias,
            None => DeclarationKind::Constant,
        };
        Some(kind)
    }

    /// `Some` where the value from `start` to its `;` before `end` is `scope "path"`, or that with arguments, R-218,
    /// and no more; a member of either is another name. The position is left at `end`.
    fn import_check(&mut self, [start, end]: [usize; 2]) -> Option<()> {
        // The first import behind `start`; its arguments may hold others.
        let path = *self.outline.imports.iter().rev().take_while(|import| import[0] as usize > start).last()?;
        self.position = path[1] as usize;
        let is_direct = self.text([start, path[0] as usize]).trim_ascii() == b"scope";
        self.trivia_skip();
        if self.peek() == Some(b'(') {
            self.brackets_repeat()?;
            self.trivia_skip();
        }
        let is_all = self.position == end - 1;
        self.position = end;
        (is_direct && is_all).then_some(())
    }

    /// A constant where the value from `start` to its `;` before `end` is a literal of a type written in place, `struct {
    /// ... }.{ ... }` or `struct { ... }[2].{ ... }`, and no more. The position is left at `end`.
    fn struct_literal_check(&mut self, [start, end]: [usize; 2]) -> Option<DeclarationKind> {
        self.position = start + b"struct".len();
        self.trivia_skip();
        self.brackets_repeat()?;
        while self.peek() == Some(b'[') {
            self.brackets_repeat()?;
        }
        if !self.eat(b'.') || self.peek() != Some(b'{') {
            return None;
        }
        self.brackets_repeat()?;
        self.trivia_skip();
        let is_all = self.position == end - 1;
        self.position = end;
        is_all.then_some(DeclarationKind::Constant)
    }

    /// `Some` where the function from `start` to its `;` before `end` has no body: behind its parameters stands nothing
    /// or what only a block may follow. The position is left at `end`.
    fn function_type_check(&mut self, [start, end]: [usize; 2]) -> Option<()> {
        self.position = start + b"fn".len();
        while matches!(self.peek(), Some(b'[' | b'(')) {
            self.brackets_repeat()?;
        }
        self.trivia_skip();
        let rest = self.text([self.position.min(end - 1), end - 1]);
        let is_bodiless = [b"->".as_slice(), b"requires", b"limit"].iter().any(|start| rest.starts_with(start));
        self.position = end;
        (rest.is_empty() || is_bodiless).then_some(())
    }

    /// `brackets_skip` over text the pass has read before, whose imports and embeds it has.
    fn brackets_repeat(&mut self) -> Option<()> {
        let known = [self.outline.imports.len(), self.outline.embeds.len()];
        self.brackets_skip()?;
        self.outline.imports.truncate(known[0]);
        self.outline.embeds.truncate(known[1]);
        Some(())
    }

    /// The word at a position, empty for anything else.
    fn word_at(&self, at: usize) -> &'source [u8] {
        self.text([at, self.word_end(at)])
    }

    /// Whether the value from `start` to its `;` before `end` is a path of names, in parentheses or not, the position
    /// left at `end`; one that calls `precedence_groups` is noted.
    fn is_path(&mut self, start: usize, end: usize) -> bool {
        self.position = start;
        let mut opened = 0;
        while self.eat(b'(') {
            opened += 1;
            self.trivia_skip();
        }
        let mut last = self.name();
        self.trivia_skip();
        while !last.is_empty() && self.eat(b'.') {
            self.trivia_skip();
            last = self.word();
            self.trivia_skip();
        }
        if last == GROUPS_FUNCTION && self.peek() == Some(b'(') {
            self.outline.groups.push(self.outline.entries.len() as u32);
        }
        while opened > 0 && self.eat(b')') {
            opened -= 1;
            self.trivia_skip();
        }
        let is_path = !last.is_empty() && opened == 0 && self.position == end - 1;
        self.position = end;
        is_path
    }

    fn entry_push(&mut self, span: [usize; 2], head: &Head, kind: DeclarationKind) {
        let index = self.outline.entries.len() as u32;
        if head.marked {
            self.outline.marked.push(index);
        }
        if head.operator {
            let group = self.text(head.group);
            let known = self.head_groups.get(&head.symbol);
            if known.is_none_or(|&known| !group.is_empty() && group != known) {
                self.head_groups.insert(head.symbol, group);
                self.outline.heads.push(index);
            }
        }
        self.outline.entries.push(OutlineEntry {
            key: head.key,
            span: span.map(|at| at as u32),
            name: head.name.map(|at| at as u32),
            owner_end: head.owner_end as u32,
            ordinal: 0,
            next: ENTRY_NONE,
            kind,
            public: head.public,
            operator: head.operator,
            in_pattern: head.in_pattern,
        });
    }
}

impl Outline {
    /// Links each entry behind those of its bucket and counts the ones of its name before it.
    fn index_build(&mut self) {
        self.buckets = vec![ENTRY_NONE; self.entries.len().next_power_of_two()];
        let count = u32::try_from(self.entries.len()).expect("a file has under 2^32 declarations");
        for index in 0..count {
            let key = self.entries[index as usize].key;
            let bucket = self.bucket(key);
            let (mut before, mut at, mut ordinal) = (ENTRY_NONE, self.buckets[bucket], 0);
            while at != ENTRY_NONE {
                let entry = &self.entries[at as usize];
                ordinal += u32::from(entry.key == key);
                (before, at) = (at, entry.next);
            }
            match before {
                ENTRY_NONE => self.buckets[bucket] = index,
                _ => self.entries[before as usize].next = index,
            }
            self.entries[index as usize].ordinal = ordinal;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic::FileId;
    use crate::lang::string_text;
    use crate::summary::summary_build;
    use crate::syntax::parse;

    const CORE: &str = include_str!("../../../lib/language/core.nl");
    const LIVERELOAD: &str = include_str!("../../../lib/std/http/livereload.nl");

    fn names(source: &str) -> Option<Vec<String>> {
        let outline = outline_read(source.as_bytes())?;
        let name = |entry: &OutlineEntry| source[entry.name[0] as usize..entry.name[1] as usize].to_owned();
        Some(outline.entries.iter().map(name).collect())
    }

    #[test]
    fn std_core_has_an_outline_that_finds_every_name() {
        let outline = outline_read(CORE.as_bytes()).expect("language/core has an outline");
        assert_eq!(&CORE[outline.scope_name[0] as usize..outline.scope_name[1] as usize], "core");
        let bounds = outline.named(name_key([b"u8.(_+_)".as_slice()])).collect::<Vec<_>>();
        assert_eq!(bounds.len(), 1, "an operator is found without its spaces");
        assert!(bounds[0].operator && bounds[0].public);
        for entry in &outline.entries {
            assert_eq!(outline.find(entry.key, entry.ordinal), Some(entry));
        }
        assert_eq!(outline.named(name_key([b"absent".as_slice()])).count(), 0);
        assert_eq!(outline.groups.len(), 1, "one constant calls precedence_groups");
    }

    #[test]
    fn an_operator_is_a_head_where_its_symbol_or_the_mark_of_it_is_new() {
        let source = "scope a;\nconst A.(_ + _): fn();\n@precedence(.add) const B.(_ + _): fn();\n\
                      const C.(_ + _): fn();\n@precedence(.shift) const D.(_ + _): fn();\nconst E.(+_): fn();";
        let outline = outline_read(source.as_bytes()).expect("the file has an outline");
        let owner = |&head: &u32| {
            let entry = &outline.entries[head as usize];
            &source[entry.name[0] as usize..entry.owner_end as usize]
        };
        assert_eq!(outline.heads.iter().map(owner).collect::<Vec<_>>(), ["A", "B", "D", "E"]);
    }

    #[test]
    fn declarations_end_at_the_semicolon_outside_strings_comments_and_brackets() {
        let source = "scope a;\nconst b := \"; }\"; // ;\nconst c := fn() { ';'; }; const d: u8[2];";
        assert_eq!(names(source), Some(["b", "c", "d"].map(str::to_owned).to_vec()));
    }

    /// The embedded paths of a file by its outline, `None` without one.
    fn embeds_outlined(source: &str) -> Option<Vec<String>> {
        let outline = outline_read(source.as_bytes())?;
        let path = |&[start, end]: &[u32; 2]| string_text(&source.as_bytes()[start as usize..end as usize]).ok();
        Some(outline.embeds.iter().filter_map(path).collect())
    }

    /// The embedded paths of a file by its tree.
    fn embeds_parsed(source: &str) -> Vec<String> {
        let tree = parse(source.as_bytes(), FileId(0), "a");
        summary_build(&tree, source.as_bytes(), true).embeds
    }

    #[test]
    fn the_outline_finds_the_embeds_that_the_tree_does() {
        for (source, wanted) in [
            (LIVERELOAD, ["livereload.js"].as_slice()),
            ("scope a;\nconst b := file.embed(\"c\");", &["c"]),
            ("scope a;\nconst b := std.file.embed(\n    \"c\",\n).count;", &["c"]),
            (
                "scope a;\nconst b := f(file.embed(\"c\"), file.embed(\"d\")) + file.embed(\"e\").count;",
                &["c", "d", "e"],
            ),
            ("scope a;\nconst b := fn() { if (c) { f(.{ d = file.embed(\"\\u{65}\") }); } };", &["e"]),
            ("scope a;\n// file.embed(\"c\")\nconst b := \"file.embed(\";\nconst d := file.embedded(\"e\");", &[]),
        ] {
            assert_eq!(embeds_parsed(source), wanted, "the tree of {source:?}");
            let wanted = wanted.iter().map(|&path| path.to_owned()).collect();
            assert_eq!(embeds_outlined(source), Some(wanted), "the outline of {source:?}");
        }
    }

    /// What stands around an `embed(` decides whether it is a call and of how many arguments. Where the outline does
    /// not tell, the tree says it all.
    #[test]
    fn an_embed_in_another_form_is_the_tree_s_to_find() {
        for value in [
            "embed(\"c\")",
            "file . embed ( \"c\" )",
            "file.embed(\"c\", 1)",
            "file.embed(\"c\" ++ \"d\")",
            "file.embed(\"c\".count)",
            "file.embed((\"c\"))",
            "file.embed(path = \"c\")",
            "file.embed(raw\"c\")",
            "file.embed(\"\\q\")",
            "file.embed(// c\n\"c\")",
            "file.embed // c\n(\"c\")",
            "file.embed(\"c\" // c\n)",
            "file. // c\nembed(\"c\")",
            "file // c\n.embed(\"c\")",
            "f().embed(\"c\")",
            ".file.embed(\"c\")",
            "f[1].embed(\"c\")",
            ".embed(\"c\")",
            "u8.embed(\"c\")",
            "type.embed(\"c\")",
            "1.embed(\"c\")",
            "raw\"d\".embed(\"c\")",
            "f(return .embed(\"c\"))",
            "(file.embed)(\"c\")",
            "file.embed[u8](\"c\")",
            "a and file.embed(\"c\") == file.embed(\"d\")",
            "fn() { return file.embed(\"c\"); }",
            "fn() { return switch a { case file.embed(\"c\"): { 1 }; case .embed(\"d\"): { 2 }; }; }",
            "fn() { #file.embed(\"c\") let d := 1; }",
            "fn() { @file.embed(\"c\") let d := 1; }",
            "fn() { quote { file.embed(\"c\"); }; }",
        ] {
            let source = format!("scope a;\nconst b := {value};");
            let Some(found) = embeds_outlined(&source) else { continue };
            assert_eq!(found, embeds_parsed(&source), "{source:?}");
        }
        for source in ["#file.embed(\"c\")\nconst b := 1;", "@file.embed(\"c\")\nconst b := 1;"] {
            let source = format!("scope a;\n{source}");
            let Some(found) = embeds_outlined(&source) else { continue };
            assert_eq!(found, embeds_parsed(&source), "{source:?}");
        }
    }

    /// A label takes the name before the `.`, so the call is on the enum literal `.embed`, and nothing is embedded.
    #[test]
    fn a_name_that_may_be_a_label_embeds_nothing() {
        for statements in [
            "block:file { break file.embed(\"c\"); }",
            "block:file { break // c\nfile.embed(\"c\"); }",
            "while:file .embed(\"c\") { }",
            "return quote { while:$file .embed(\"c\") { } };",
        ] {
            let source = format!("scope a;\nconst b := fn() {{ {statements} }};");
            let tree = parse(source.as_bytes(), FileId(0), "a");
            assert_eq!(tree.diagnostics, [], "{source:?} parses");
            assert_eq!(embeds_parsed(&source), [""; 0], "{source:?}");
            assert_eq!(embeds_outlined(&source), None, "only the tree tells of {source:?}");
        }
        let member = "scope a;\nconst b := fn() { block:c { break c d.file.embed(\"e\"); } };";
        assert_eq!(embeds_parsed(member), ["e"]);
        assert_eq!(embeds_outlined(member), Some(vec!["e".to_owned()]), "a scope before the name is no label");
    }

    #[test]
    fn a_scope_pattern_declares_each_name_it_binds() {
        let source = "scope a(b: u8) requires b > 0;\nconst .{ c, d as e, f = .{ g, h as i }, } := scope \"j\";\n\
                      const .{ k } := c.l;\nconst .{ m } := scope \"n\"(.{ o = 1 });";
        assert_eq!(names(source), Some(["c", "e", "g", "i", "k", "m"].map(str::to_owned).to_vec()));
        let outline = outline_read(source.as_bytes()).expect("the file has an outline");
        assert!(outline.entries.iter().all(|entry| entry.in_pattern));
        let kinds: Vec<DeclarationKind> = outline.entries[4..].iter().map(|entry| entry.kind).collect();
        assert_eq!(kinds, [DeclarationKind::Alias; 2], "with arguments or without");
    }

    #[test]
    fn a_function_ends_in_its_body_whatever_type_it_returns() {
        use DeclarationKind::{Constant, Function};
        for (value, kind) in [
            ("fn() -> struct { c: u8; } { }", Function),
            ("fn() -> union { c; } requires d { }", Function),
            ("fn(c: type) requires kind(c) is .struct { }", Function),
            ("fn() -> struct { c: u8; }", Constant),
            ("fn(c: u8) -> u8", Constant),
            ("fn(c: struct { d: u8; })", Constant),
            ("scope { const c := 1; }", Constant),
            ("struct { c: u8; }.{ c = 1 }", Constant),
            ("struct { c: struct { d: u8; }; }[1][_].{ .{} }", Constant),
        ] {
            let source = format!("scope a;\n#d.Tag.{{ e = 1 }}\nconst b := {value};");
            let outline = outline_read(source.as_bytes()).unwrap_or_else(|| panic!("{source:?} has an outline"));
            assert_eq!(outline.entries[0].kind, kind, "{source:?}");
        }
        let marked = "scope a;\n@intrinsic(\"c\") const b := fn() -> u8;";
        assert_eq!(outline_read(marked.as_bytes()).expect("an outline").entries[0].kind, Function);
    }

    #[test]
    fn a_file_the_pass_does_not_know_has_no_outline() {
        for source in [
            "",
            "const a := 1;",
            "scope a;\nconst b := 1",
            "scope a;\nconst .{ b } := c();",
            "scope a;\nconst .{ b.c } := d;",
            "scope a;\n#e const .{ b } := c;",
            "scope a;\nconst b := scope \"c\".d;",
            "scope a;\nconst b := fn(c: u8) c + 1;",
            "scope a;\nconst b := fn() -> struct { c: u8; } { }();",
            "scope a;\nconst b := (1;",
            "scope a;\nconst b := fn() { }();",
            "scope a;\nlet b := 1;",
            "scope a;\nconst b := \"open;",
            "scope a;\nconst b := struct { c: u8; }.{ c = 1 }.c;",
            "scope a;\nconst b := struct { c: u8; }.d[1];",
            "scope a;\nconst b := struct { } == struct { };",
            "scope a;\nconst b: fn() requires c <=> d;",
            "scope a;\nconst (_ // _)\n _) := fn(b: u8) { };",
            "scope a;\nconst b(_ + _): fn();",
        ] {
            assert_eq!(names(source), None, "{source:?}");
        }
    }
}
