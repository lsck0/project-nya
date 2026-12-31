//! `nya format`, R-004: the syntax tree back to text, in the one fixed style.
//!
//! `format` parses a file and formats its tree; `tree_format` formats a parsed one: `spellings_shorten` first gives
//! literals their one form, R-102, and then come the steps of `tree_layout`, the first five of them in `tree_text`:
//!
//! 1. `Layout::brackets_pair` finds each bracket's partner.
//! 2. `Layout::spacings_from_kinds` gives each token the space its kind asks for, `spacings_from_tree` what its place
//!    in the tree asks for; the second also collects the lists and pipelines that may break over lines.
//! 3. `Layout::broken_statements_keep` marks the statements that hold a syntax error, which stay as written.
//! 4. `Layout::breakables_order` sorts the lists and pipelines by where they start.
//! 5. `Layout::tokens_write` writes the tokens in one pass, each after its separator, and decides at the start of a
//!    list or pipeline whether it fits on its line.
//! 6. `parse` reads the output again, and `trees_differ` refuses it when it is not the same program.
//!
//! The layout changes only the space between tokens, the trailing commas of lists and the spelling of numbers:
//!
//! - four spaces per level;
//! - a list on one line when it fits in 120 columns, else one item per line with a trailing comma;
//! - a pipeline broken before each `|>` once it does not fit;
//! - every infix operator spaced on both sides, R-257;
//! - a function's `requires` and `limit` on lines of their own, every other clause after what it constrains;
//! - hex digits uppercase, base prefixes and exponents lowercase, R-262.
//!
//! Every other line break, the blank lines and the comments stay as written, so formatting twice changes nothing.

use std::fmt;
use std::ops::Range;

use harness::log::Level;
use harness::meter::{Owner, owner_enter};

use crate::diagnostic::{Code, Diagnostic, FileId};
use crate::syntax::{
    FieldName, Fixity, ItemPlace, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind, constants_find, number_fault,
    parse,
};

/// The column budget of a line, R-004.
pub const WIDTH_MAX: usize = 120;
/// The spaces of one indentation level, R-004.
pub const INDENT_WIDTH: usize = 4;

/// The source again from its tree, every token once in order through the spans the tree gives each node.
pub fn print(tree: &SyntaxTree, source: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::with_capacity(source.len());
    tree.spans_walk(|tokens: Range<u32>| {
        for index in tokens {
            output.extend_from_slice(tree.tokens.written(TokenIndex(index), source));
        }
    })?;
    Ok(output)
}

/// Parses `source` and checks that the tree's print gives it back byte for byte, the property of the `parse` fuzz
/// target.
pub fn lossless_check(source: &[u8]) -> Result<(), String> {
    let tree = parse(source, FileId(0), "main");
    tree_lossless_check(&tree, source)
}

fn tree_lossless_check(tree: &SyntaxTree, source: &[u8]) -> Result<(), String> {
    let printed = print(tree, source)?;
    let expected = &source[..source.len().min(crate::syntax::SOURCE_LENGTH_MAX)];
    if printed != expected {
        let at = printed.iter().zip(expected).position(|(left, right)| left != right).unwrap_or(printed.len());
        return Err(format!("the print differs from the source at byte {at}"));
    }
    Ok(())
}

/// The body of the `parse` fuzz target: any bytes parse to a tree whose print is the input, and a file that formats
/// formats again to itself.
pub fn parse_target(bytes: &[u8]) {
    let tree = parse(bytes, FileId(0), "main");
    if let Err(problem) = tree_lossless_check(&tree, bytes) {
        panic!("the lossless print fails: {problem}");
    }
    match tree_format(&tree, bytes, "main") {
        Ok(formatted) => match format(&formatted, FileId(0), "main") {
            Ok(again) => assert!(again == formatted, "formatting the formatted file changes it"),
            Err(refusal) => panic!("the formatted file is refused: {refusal}"),
        },
        Err(refusal) => panic!("the file is refused: {refusal}"),
    }
}

/// Why `nya format` leaves a file as it is: its output would not parse back to the same tree, comments and
/// diagnostics, a formatter fault, named. R-004 refuses a file whose comments it would lose.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Refusal {
    Unstable(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unstable(problem) => write!(formatter, "formatting would change the program: {problem}"),
        }
    }
}

/// Formats one file, R-004; a refusal leaves it as written.
pub fn format(source: &[u8], file: FileId, stem: &str) -> Result<Vec<u8>, Refusal> {
    tree_format(&parse(source, file, stem), source, stem)
}

/// Formats a parsed file; a statement holding a syntax error stays as written.
/// `stem` is the one the tree was parsed with, which the output's parse takes too.
pub fn tree_format(tree: &SyntaxTree, source: &[u8], stem: &str) -> Result<Vec<u8>, Refusal> {
    let _owner = owner_enter(Owner::Syntax);
    let bytes = source.len() as u64;
    let _span = harness::probe!("format", bytes);
    let formatted = match spellings_shorten(tree, source, stem) {
        Some(short) => tree_layout(&short.tree, &short.source, stem),
        None => tree_layout(tree, source, stem),
    };
    let lines = formatted.as_ref().map_or(0, |output| output.iter().filter(|&&byte| byte == b'\n').count() as u64);
    harness::log!(Level::Debug, "format.file", bytes, lines);
    harness::counter!("format.bytes", bytes);
    harness::counter!("format.lines", lines);
    formatted
}

/// The layout of a tree the parser did not give, a declaration's in core forms, R-275, which may nest deeper than the
/// parser reads and so is not compared with a parse of its output.
pub(crate) fn tree_text(tree: &SyntaxTree, source: &[u8]) -> Vec<u8> {
    let mut layout = Layout::new(tree, source);
    layout.brackets_pair();
    layout.spacings_from_kinds();
    layout.spacings_from_tree();
    layout.broken_statements_keep();
    layout.breakables_order();
    layout.tokens_write()
}

/// Bytes of the source that a shorter spelling leaves out, `text` standing there instead.
struct Shortening {
    removed: Range<u32>,
    text: &'static str,
}
const _: () = assert!(size_of::<Shortening>() == 24);

/// A program in its shorter spellings, with its tree.
struct Shortened {
    source: Vec<u8>,
    tree: SyntaxTree,
}

/// `source` with the one form of its literals, R-102: `let v := T.{ ... };` where the type stands before the `=`, and
/// `x` for the item `x = x`. `None` where nothing changes, and for a file that does not parse.
fn spellings_shorten(tree: &SyntaxTree, source: &[u8], stem: &str) -> Option<Shortened> {
    if tree.has_errors() {
        return None;
    }
    let declarations = (0..tree.count()).map(NodeIndex).filter(|&node| tree.kind(node) == NodeKind::Declaration);
    let mut shortenings: Vec<Shortening> =
        declarations.filter_map(|node| declared_type_shorten(tree, source, node)).flatten().collect();
    repeated_names_shorten(tree, source, &mut shortenings);
    if shortenings.is_empty() {
        return None;
    }
    shortenings.sort_unstable_by_key(|shortening| shortening.removed.start);
    let mut shortened = Vec::with_capacity(source.len());
    let mut copied = 0;
    for Shortening { removed, text } in shortenings {
        // What stands inside a longer piece goes with it.
        if removed.start < copied {
            continue;
        }
        shortened.extend_from_slice(&source[copied as usize..removed.start as usize]);
        shortened.extend_from_slice(text.as_bytes());
        copied = removed.end;
    }
    shortened.extend_from_slice(&source[copied as usize..]);
    let tree = parse(&shortened, FileId(0), stem);
    (!tree.has_errors()).then_some(Shortened { source: shortened, tree })
}

/// `let v: T = .{ ... }` and `let v: T = T.{ ... }`, unless `T` cannot stand before the `.{` as it is written, as `?u32`,
/// or a comment stands where the text goes.
fn declared_type_shorten(tree: &SyntaxTree, source: &[u8], node: NodeIndex) -> Option<[Shortening; 2]> {
    let declared = tree.slot(node, 1)?;
    let value = tree.slot(node, 2).filter(|&value| tree.kind(value) == NodeKind::Literal)?;
    let tokens = &tree.tokens;
    let is_written = match tree.slot(value, 0) {
        Some(repeated) => types_equal(ParsedText { tree, text: source }, declared, repeated),
        None => matches!(
            tree.kind(declared),
            NodeKind::Identifier
                | NodeKind::Member
                | NodeKind::Call
                | NodeKind::Index
                | NodeKind::Paren
                | NodeKind::Tuple
                | NodeKind::Struct
        ),
    };
    let last_before =
        |end: TokenIndex, kind: TokenKind| (0..end.0).rev().map(TokenIndex).find(|&token| tokens.kind(token) == kind);
    let colon = last_before(tree.main_token(declared), TokenKind::Colon)?;
    let items = last_before(tree.main_token(tree.slot(value, 1)?), TokenKind::Dot)?;
    if !is_written || comment_stands(tree, colon..items) {
        return None;
    }
    let type_bytes = tree.byte_range(declared);
    Some([
        Shortening { removed: tokens.range(colon).start..type_bytes.start, text: ":= " },
        Shortening { removed: type_bytes.end..tokens.range(items).start, text: "" },
    ])
}

fn comment_stands(tree: &SyntaxTree, tokens: Range<TokenIndex>) -> bool {
    (tokens.start.0..tokens.end.0).any(|token| is_comment(tree.tokens.kind(TokenIndex(token))))
}

/// Whether two types are written with the same tokens.
fn types_equal(parsed: ParsedText<'_>, left: NodeIndex, right: NodeIndex) -> bool {
    let ParsedText { tree, text } = parsed;
    let texts = |node: NodeIndex| {
        let tokens = (tree.main_token(node).0..=tree.last_token(node).0).map(TokenIndex);
        let written = tokens.filter(|&token| !tree.tokens.kind(token).is_trivia());
        written.map(|token| tree.tokens.text(token, text))
    };
    texts(left).eq(texts(right))
}

/// Each `x = x` of a literal. One in a pattern matches the constant `x`, R-212, and so may an operand of a form or an
/// argument, which stays where the file has a constant of its name.
fn repeated_names_shorten(tree: &SyntaxTree, source: &[u8], shortenings: &mut Vec<Shortening>) {
    let text = |node: NodeIndex| tree.tokens.text(tree.main_token(node), source);
    let lists = (0..tree.count()).map(NodeIndex).filter(|&node| tree.kind(node) == NodeKind::ItemList);
    let mut constants = None;
    for item in lists.flat_map(|list| tree.children(list)) {
        let Some(FieldName { field, name }) = tree.field_named(item, source) else { continue };
        if text(field) != text(name) || comment_stands(tree, tree.main_token(field)..tree.main_token(name)) {
            continue;
        }
        let place = tree.named_items.binary_search_by_key(&item.0, |named| named.node.0);
        if let Ok(place) = place {
            let may_build = tree.named_items[place].place == ItemPlace::Unresolved;
            let known = constants.get_or_insert_with(|| constants_find(tree, source));
            if !may_build || known.contains_key(text(name)) {
                continue;
            }
        }
        let removed = tree.byte_range(field).end..tree.byte_range(name).end;
        shortenings.push(Shortening { removed, text: "" });
    }
}

/// The steps behind `tree_format` that follow its shorter spellings. An interface states each type, so `nya bind` lays
/// its own out with this alone.
pub fn tree_layout(tree: &SyntaxTree, source: &[u8], stem: &str) -> Result<Vec<u8>, Refusal> {
    let _owner = owner_enter(Owner::Syntax);
    let output = tree_text(tree, source);
    let output_tree = parse(&output, FileId(0), stem);
    if let Some(problem) = trees_differ(tree, source, &output_tree, &output) {
        return Err(Refusal::Unstable(problem));
    }
    Ok(output)
}

/// A tree and the text it was parsed from.
#[derive(Clone, Copy)]
struct ParsedText<'text> {
    tree: &'text SyntaxTree,
    text: &'text [u8],
}

/// What differs between a tree and the tree of its formatted output: the diagnostics' codes, the nodes, a significant
/// token other than a comma, a number by its canonical spelling, or a comment.
fn trees_differ(tree: &SyntaxTree, source: &[u8], output_tree: &SyntaxTree, output: &[u8]) -> Option<String> {
    let before = ParsedText { tree, text: source };
    let after = ParsedText { tree: output_tree, text: output };
    let codes_before = diagnostic_codes(before.tree);
    let codes_after = diagnostic_codes(after.tree);
    if codes_before != codes_after {
        return Some(format!("the diagnostics change from {codes_before:?} to {codes_after:?}"));
    }
    if let Some(difference) = node_difference(before.tree, after.tree) {
        return Some(difference);
    }
    if let Some(difference) = token_difference(before, after) {
        return Some(difference);
    }
    let comments_equal = comments_trimmed(before).eq(comments_trimmed(after));
    (!comments_equal).then(|| "the comments differ".to_owned())
}

fn diagnostic_codes(tree: &SyntaxTree) -> Vec<Code> {
    tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect()
}

/// The first node that differs. Kinds, data words and `extra` hold no token position, so they are equal exactly when
/// the structure is, an operator's fixity among it.
fn node_difference(before: &SyntaxTree, after: &SyntaxTree) -> Option<String> {
    if before.kinds == after.kinds && before.data == after.data && before.extra == after.extra {
        return None;
    }
    let shared_count = before.count().min(after.count());
    let differs = |node: &NodeIndex| {
        before.kind(*node) != after.kind(*node)
            || before.data(*node) != after.data(*node)
            || before.slots(*node).ne(after.slots(*node))
    };
    let first = (0..shared_count).map(NodeIndex).find(differs).map_or(shared_count, |node| node.0);
    Some(format!("the nodes differ from node {first}"))
}

fn token_difference(before: ParsedText<'_>, after: ParsedText<'_>) -> Option<String> {
    let mut tokens_after = tokens_compared(after.tree);
    for token_before in tokens_compared(before.tree) {
        let Some(token_after) = tokens_after.next() else {
            return Some("the output lacks tokens".to_owned());
        };
        let kind = before.tree.tokens.kind(token_before);
        let text_before = before.tree.tokens.written(token_before, before.text);
        let text_after = after.tree.tokens.written(token_after, after.text);
        let same_text = match kind {
            TokenKind::Number => number_canonical(text_before).eq(number_canonical(text_after)),
            _ => text_before == text_after,
        };
        if !same_text || kind != after.tree.tokens.kind(token_after) {
            return Some(format!("token {} changes its text", token_before.0));
        }
    }
    let has_more = tokens_after.next().is_some();
    has_more.then(|| "the output has tokens the source lacks".to_owned())
}

/// The file's comments in order, each without the spaces at its end.
fn comments_trimmed(file: ParsedText<'_>) -> impl Iterator<Item = &[u8]> {
    let tokens = &file.tree.tokens;
    (0..tokens.count())
        .map(TokenIndex)
        .filter(|&token| is_comment(tokens.kind(token)))
        .map(move |token| comment_trimmed(tokens.text(token, file.text)))
}

/// The significant tokens formatting keeps, every one but the commas, whose trailing ones it may drop or add.
fn tokens_compared(tree: &SyntaxTree) -> impl Iterator<Item = TokenIndex> + '_ {
    (0..tree.tokens.count())
        .map(TokenIndex)
        .filter(|&token| !tree.tokens.kind(token).is_trivia() && tree.tokens.kind(token) != TokenKind::Comma)
}

/// A number literal's spelling as `nya format` writes it, R-262: hex digits uppercase, the base prefix and the
/// exponent letter lowercase, every other byte as written. A token that is no literal of R-262's forms stays as
/// written, since the parser reports it.
pub fn number_canonical(text: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let is_literal = number_fault(text).is_none();
    let is_hexadecimal = is_literal && matches!(text.get(1), Some(b'x' | b'X'));
    let exponent = text.iter().position(|&byte| matches!(byte, b'p' | b'P'));
    let digits = match exponent {
        Some(exponent) if is_hexadecimal => 2..exponent,
        _ => 2..text.len(),
    };
    text.iter().enumerate().map(move |(position, &byte)| {
        if !is_literal {
            byte
        } else if is_hexadecimal && digits.contains(&position) {
            byte.to_ascii_uppercase()
        } else {
            byte.to_ascii_lowercase()
        }
    })
}

/// A comment without the spaces, tabs and `\r` at its end.
fn comment_trimmed(text: &[u8]) -> &[u8] {
    let end = text.iter().rposition(|&byte| !matches!(byte, b' ' | b'\t' | b'\r')).map_or(0, |last| last + 1);
    &text[..end]
}

/// One line of formatted output as `-compiler_dump format` shows it: its number from 1, indentation level and text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FormatLine<'output> {
    pub number: u32,
    pub level: u32,
    pub text: &'output [u8],
}

impl FormatLine<'_> {
    /// The fields of the line's `dump` event, R-336.
    pub fn fields(&self) -> serde_json::Map<String, serde_json::Value> {
        let mut fields = serde_json::Map::new();
        fields.insert("line".to_owned(), self.number.into());
        fields.insert("level".to_owned(), self.level.into());
        fields.insert("text".to_owned(), String::from_utf8_lossy(self.text).into_owned().into());
        fields
    }

    pub fn line(&self) -> String {
        let text: String = String::from_utf8_lossy(self.text).escape_debug().collect();
        format!("{} {} \"{text}\"", self.number, self.level)
    }
}

/// The lines of a formatted file, for `-compiler_dump format`.
pub fn lines(output: &[u8]) -> impl Iterator<Item = FormatLine<'_>> {
    let body = output.strip_suffix(b"\n").unwrap_or(output);
    let lines = if body.is_empty() { None } else { Some(body.split(|&byte| byte == b'\n')) };
    lines.into_iter().flatten().enumerate().map(|(index, text)| {
        let indent = text.iter().take_while(|&&byte| byte == b' ').count();
        FormatLine { number: index as u32 + 1, level: (indent / INDENT_WIDTH) as u32, text }
    })
}

/// What a token asks of the space on one side: nothing, none, or one space.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
#[repr(u8)]
enum Glue {
    #[default]
    Neutral,
    Touch,
    Space,
}

/// What a token asks of the space on both its sides.
#[derive(Clone, Copy)]
struct Sides {
    left: Glue,
    right: Glue,
}

impl Sides {
    const NEUTRAL: Self = Self { left: Glue::Neutral, right: Glue::Neutral };
    const SPACED: Self = Self { left: Glue::Space, right: Glue::Space };
    const TOUCHING: Self = Self { left: Glue::Touch, right: Glue::Touch };
}

/// Where a separator sits in the breakable that owns it.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
#[repr(u8)]
enum BreakPlace {
    #[default]
    None,
    AfterOpen,
    BeforeClose,
    AfterComma,
    BeforePipe,
    AfterPipe,
}

/// The token starts a statement, member, case, list item or annotation, so a line it starts is not a continuation.
const STARTS_ITEM: u8 = 1;
/// A function's `requires`, `limit` or the body after them: on a line of its own at the statement's level.
const CLAUSE: u8 = 2;
/// A `requires` outside a function: after what it constrains, on its line.
const JOINS_LINE: u8 = 4;
/// Inside an operator's name: the space before it as written.
const VERBATIM: u8 = 8;
/// A list's trailing comma, dropped on one line and kept when broken.
const TRAILING_COMMA: u8 = 16;
/// A list's opener: a line may end after it, so the width measured after a list stops there.
const LIST_OPENER: u8 = 32;
/// Inside a statement holding a syntax error: the token, its commas and the space before it as written.
const AS_WRITTEN: u8 = 64;
/// The first token of a statement kept as written, or the token after one: the space before it as written when the
/// source has no line break there.
const AS_WRITTEN_EDGE: u8 = 128;

/// What the layout knows of one token: its glue on each side, its flags, and the breakable owning the separator
/// before it.
#[derive(Clone, Copy, Default, Debug)]
struct TokenSpacing {
    left: Glue,
    right: Glue,
    flags: u8,
    place: BreakPlace,
    owner: u32,
}

const _: () = assert!(size_of::<TokenSpacing>() == 8);
const _: () = assert!(size_of::<Breakable>() == 20);
const _: () = assert!(size_of::<Bracket>() == 16);
const _: () = assert!(size_of::<LineBreaks>() == 1);

const NO_OWNER: u32 = u32::MAX;

/// A list or a pipeline, whose line breaks the layout decides.
#[derive(Clone, Copy, Debug)]
struct Breakable {
    start: u32,
    end: u32,
    /// The first and last token of the last item, a list's.
    last_item_start: u32,
    last_item_end: u32,
    is_pipeline: bool,
    /// The source has the comma after the last item, or the list takes none that its layout would add.
    trailing_comma: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum LineBreaks {
    Undecided,
    Flat,
    Broken,
}

/// The separator between two tokens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Separator {
    None,
    Space,
    Newline(usize),
}

/// What stands between two significant tokens in the source.
struct GapTrivia {
    newlines: usize,
    has_comment: bool,
}

/// An open bracket during the layout: its closer, the level of the line it opened on, and whether its content
/// started on a line of its own, which makes it a frame its lines indent under.
struct Bracket {
    closer: u32,
    line_level: usize,
    is_frame: bool,
    content_started: bool,
}

struct Layout<'tree> {
    tree: &'tree SyntaxTree,
    source: &'tree [u8],
    spacings: Vec<TokenSpacing>,
    /// The matching bracket of each bracket token.
    partners: Vec<u32>,
    breakables: Vec<Breakable>,
    modes: Vec<LineBreaks>,
    /// Breakable indices by start token, outer first, and how many of them are decided.
    breakables_by_start: Vec<u32>,
    breakables_decided: usize,
    output: Vec<u8>,
    /// The output's length after the blank lines the file starts with, which the content follows.
    content_start: usize,
    column: usize,
    line_level: usize,
    brackets: Vec<Bracket>,
    /// The lists open now, for the trailing comma the last item of a broken one gets.
    open_lists: Vec<u32>,
}

impl<'tree> Layout<'tree> {
    fn new(tree: &'tree SyntaxTree, source: &'tree [u8]) -> Self {
        let count = tree.tokens.count() as usize;
        Self {
            tree,
            source,
            spacings: vec![TokenSpacing { owner: NO_OWNER, ..TokenSpacing::default() }; count],
            partners: vec![u32::MAX; count],
            breakables: Vec::new(),
            modes: Vec::new(),
            breakables_by_start: Vec::new(),
            breakables_decided: 0,
            output: Vec::with_capacity(source.len() + source.len() / 8),
            column: 0,
            line_level: 0,
            brackets: Vec::new(),
            open_lists: Vec::new(),
            content_start: 0,
        }
    }

    fn breakables_order(&mut self) {
        self.modes = vec![LineBreaks::Undecided; self.breakables.len()];
        self.breakables_by_start = (0..self.breakables.len() as u32).collect();
        self.breakables_by_start.sort_by_key(|&index| self.breakables[index as usize].start);
    }

    fn kind(&self, token: u32) -> TokenKind {
        self.tree.tokens.kind(TokenIndex(token))
    }

    fn text(&self, token: u32) -> &'tree [u8] {
        self.tree.tokens.written(TokenIndex(token), self.source)
    }

    fn brackets_pair(&mut self) {
        let mut open_brackets: Vec<u32> = Vec::new();
        for token in 0..self.tree.tokens.count() {
            let kind = self.kind(token);
            if is_opener(kind) {
                open_brackets.push(token);
            } else if is_closer(kind)
                && let Some(opener) = open_brackets.pop()
            {
                self.partners[opener as usize] = token;
                self.partners[token as usize] = opener;
            }
        }
    }

    /// Glue by token kind alone, before the tree refines it.
    fn spacings_from_kinds(&mut self) {
        for token in 0..self.tree.tokens.count() {
            let sides = match self.kind(token) {
                TokenKind::ParenOpen | TokenKind::BracketOpen => Sides { left: Glue::Neutral, right: Glue::Touch },
                TokenKind::ParenClose | TokenKind::BracketClose => Sides { left: Glue::Touch, right: Glue::Neutral },
                TokenKind::BraceOpen => Sides::SPACED,
                TokenKind::BraceClose => Sides { left: Glue::Space, right: Glue::Neutral },
                TokenKind::Comma | TokenKind::Semicolon | TokenKind::Colon => {
                    Sides { left: Glue::Touch, right: Glue::Space }
                }
                TokenKind::ColonEqual | TokenKind::Symbol => Sides::SPACED,
                TokenKind::Dot | TokenKind::At | TokenKind::Hash | TokenKind::Dollar => {
                    Sides { left: Glue::Neutral, right: Glue::Touch }
                }
                _ => Sides::NEUTRAL,
            };
            self.sides_set(token, sides);
        }
    }

    fn spacing_mut(&mut self, token: u32) -> &mut TokenSpacing {
        let last = self.spacings.len() - 1;
        &mut self.spacings[(token as usize).min(last)]
    }

    fn sides_set(&mut self, token: u32, sides: Sides) {
        let spacing = self.spacing_mut(token);
        spacing.left = sides.left;
        spacing.right = sides.right;
    }

    fn flag_set(&mut self, token: u32, flag: u8) {
        self.spacing_mut(token).flags |= flag;
    }

    /// Whether the token has one of `flags`.
    fn is_flagged(&self, token: u32, flags: u8) -> bool {
        self.spacings[token as usize].flags & flags != 0
    }

    fn first_token(&self, node: NodeIndex) -> u32 {
        self.tree.main_token(node).0
    }

    fn last_token(&self, node: NodeIndex) -> u32 {
        self.tree.last_token(node).0
    }

    /// The first significant token after `token`.
    fn token_after(&self, token: u32) -> u32 {
        self.tree.tokens.significant(TokenIndex(token + 1)).0
    }

    /// The last significant token before `token`.
    fn token_before(&self, token: u32) -> u32 {
        (0..token).rev().find(|&index| !self.kind(index).is_trivia()).unwrap_or(0)
    }

    // --------------------------------------------------------------------------------------------- roles from the tree

    fn spacings_from_tree(&mut self) {
        let tree = self.tree;
        let mut nodes_left = vec![SyntaxTree::ROOT];
        let mut result_types = Vec::new();
        while let Some(node) = nodes_left.pop() {
            let children_start = nodes_left.len();
            nodes_left.extend(tree.children(node));
            nodes_left[children_start..].reverse();
            self.node_spacings_set(node);
            if tree.kind(node) == NodeKind::Function
                && let (Some(parameters), Some(result_type)) = (tree.slot(node, 1), tree.slot(node, 2))
                && tree.children(parameters).next().is_some()
            {
                result_types.push(result_type);
            }
        }
        // A signature that does not fit breaks at its parameters, so no line ends within its result, `-> f64[N]`.
        for result_type in result_types {
            for token in self.first_token(result_type)..=self.last_token(result_type) {
                self.spacing_mut(token).flags &= !LIST_OPENER;
            }
        }
    }

    fn node_spacings_set(&mut self, node: NodeIndex) {
        let tree = self.tree;
        match tree.kind(node) {
            // The one statement behind a `:`, on the line of what holds it.
            NodeKind::Block if tree.is_short_body(node) => self.flag_set(self.first_token(node), JOINS_LINE),
            NodeKind::File | NodeKind::Block | NodeKind::Members | NodeKind::Annotations => {
                self.items_start_lines(tree.children(node));
            }
            // The cases, after the scrutinee.
            NodeKind::Switch => self.items_start_lines(tree.children(node).skip(1)),
            NodeKind::Case => {
                if let Some(body) = tree.child_last(node) {
                    self.flag_set(self.first_token(body), JOINS_LINE);
                }
            }
            NodeKind::WholePattern => {
                if let Some(name) = tree.slot(node, 0) {
                    self.sides_set(self.token_after(self.last_token(name)), Sides::SPACED);
                }
            }
            NodeKind::Annotated => self.items_start_lines(tree.slot(node, 1)),
            NodeKind::ArgumentList
            | NodeKind::ParameterList
            | NodeKind::CaptureList
            | NodeKind::ItemList
            | NodeKind::Tuple => self.list_spacings_set(node),
            NodeKind::Chain => self.pipeline_spacings_set(node),
            NodeKind::Operator => self.operator_spacings_set(node),
            NodeKind::Postfix => self.postfix_spacings_set(node),
            NodeKind::Member | NodeKind::MemberOperator | NodeKind::Convert => self.member_spacings_set(node),
            NodeKind::Literal => self.typed_literal_spacings_set(node),
            NodeKind::EnumLiteral => {
                let name = self.token_after(self.first_token(node));
                self.spacing_mut(name).left = Glue::Touch;
            }
            NodeKind::Call | NodeKind::Index | NodeKind::ScopeImport => self.opener_touches_name(tree.slot(node, 1)),
            NodeKind::Defer => self.opener_touches_name(tree.slot(node, 0)),
            NodeKind::ScopeLine => self.parameterized_spacings_set(node, tree.slot(node, 1)),
            NodeKind::Struct | NodeKind::Union | NodeKind::Enum | NodeKind::Distinct => {
                self.parameterized_spacings_set(node, tree.slot(node, 0));
            }
            NodeKind::Asm => {
                self.opener_touches_name(tree.slot(node, 0));
                self.opener_touches_name(tree.slot(node, 1));
            }
            NodeKind::Function => self.function_spacings_set(node),
            NodeKind::Requires => self.flag_set(self.first_token(node), JOINS_LINE),
            NodeKind::Word if self.kind(self.first_token(node)) == TokenKind::Colon => {
                self.sides_set(self.first_token(node), Sides { left: Glue::Touch, right: Glue::Space });
            }
            NodeKind::Word | NodeKind::LabeledBlock | NodeKind::Loop => self.label_touches_word(tree.slot(node, 0)),
            NodeKind::OperatorName => {
                for token in self.first_token(node) + 1..=self.last_token(node) {
                    self.flag_set(token, VERBATIM);
                }
            }
            _ => {}
        }
    }

    fn items_start_lines(&mut self, nodes: impl IntoIterator<Item = NodeIndex>) {
        for node in nodes {
            self.flag_set(self.first_token(node), STARTS_ITEM);
        }
    }

    /// The opener of a list that must touch what stands before it.
    fn opener_touches_name(&mut self, list: Option<NodeIndex>) {
        if let Some(list) = list {
            self.spacing_mut(self.first_token(list)).left = Glue::Touch;
        }
    }

    fn label_touches_word(&mut self, label: Option<NodeIndex>) {
        if let Some(label) = label {
            let colon = self.token_before(self.first_token(label));
            self.sides_set(colon, Sides::TOUCHING);
        }
    }

    fn operator_spacings_set(&mut self, operator: NodeIndex) {
        let token = self.first_token(operator);
        let sides = match Fixity::from_word(self.tree.data(operator)[0]) {
            Fixity::Infix => Sides::SPACED,
            // A word operator stands apart from its operand: in `not!b` the `!` would be infix, R-257.
            Fixity::Prefix if self.kind(token) == TokenKind::Not => Sides { left: Glue::Neutral, right: Glue::Space },
            Fixity::Prefix => Sides { left: Glue::Neutral, right: Glue::Touch },
            Fixity::Postfix => Sides { left: Glue::Touch, right: Glue::Neutral },
            Fixity::Nullary => Sides::NEUTRAL,
        };
        self.sides_set(token, sides);
    }

    fn postfix_spacings_set(&mut self, postfix: NodeIndex) {
        if let Some(operator) = self.tree.slot(postfix, 1) {
            self.sides_set(self.first_token(operator), Sides::TOUCHING);
        }
    }

    /// `object.name`, `object.(value)`: the `.` touches both.
    fn member_spacings_set(&mut self, member: NodeIndex) {
        let Some(object) = self.tree.slot(member, 0) else { return };
        let dot = self.token_after(self.last_token(object));
        let name = self.token_after(dot);
        self.spacing_mut(dot).left = Glue::Touch;
        // `888. 731` touching would lex as the number `888.731`, a number without a `.` taking one, R-262.
        let joins_as_fraction = self.tree.kind(object) == NodeKind::Number
            && !self.text(self.first_token(object)).contains(&b'.')
            && self.text(name).first().is_some_and(u8::is_ascii_digit);
        if joins_as_fraction {
            self.spacing_mut(dot).right = Glue::Neutral;
        } else {
            self.spacing_mut(name).left = Glue::Touch;
        }
    }

    /// `Type.{ ... }`: the `.` touches the type.
    fn typed_literal_spacings_set(&mut self, literal: NodeIndex) {
        if let Some(literal_type) = self.tree.slot(literal, 0) {
            let dot = self.token_after(self.last_token(literal_type));
            self.spacing_mut(dot).left = Glue::Touch;
        }
    }

    /// A scope line or a type: its parameters touch its name or keyword, and a `limit` stays on its line.
    fn parameterized_spacings_set(&mut self, node: NodeIndex, parameters: Option<NodeIndex>) {
        let tree = self.tree;
        self.opener_touches_name(parameters);
        let last_child = tree.children(node).last();
        if let Some(limit) = last_child.filter(|&child| tree.kind(child) == NodeKind::Limit) {
            self.flag_set(self.first_token(limit), JOINS_LINE);
        }
    }

    fn function_spacings_set(&mut self, function: NodeIndex) {
        let tree = self.tree;
        self.opener_touches_name(tree.slot(function, 0));
        self.opener_touches_name(tree.slot(function, 1));
        let requires = tree.slot(function, 3);
        let limit = tree.slot(function, 4);
        for clause in [requires, limit].into_iter().flatten() {
            self.flag_set(self.first_token(clause), CLAUSE);
        }
        let has_clause = requires.is_some() || limit.is_some();
        if let Some(body) = tree.slot(function, 5)
            && has_clause
            && tree.kind(body) == NodeKind::Block
        {
            self.flag_set(self.first_token(body), CLAUSE);
        }
    }

    fn list_spacings_set(&mut self, list: NodeIndex) {
        let tree = self.tree;
        let opener = self.first_token(list);
        let closer = self.last_token(list);
        let owner = self.breakables.len() as u32;
        let mut item_count: usize = 0;
        let mut last_item = None;
        for item in tree.children(list) {
            let spacing = self.spacing_mut(self.first_token(item));
            spacing.flags |= STARTS_ITEM;
            spacing.owner = owner;
            spacing.place = if item_count == 0 { BreakPlace::AfterOpen } else { BreakPlace::AfterComma };
            item_count += 1;
            last_item = Some(item);
        }
        let before_closer = self.token_before(closer);
        let has_trailing_comma = item_count > 0 && self.kind(before_closer) == TokenKind::Comma;
        let is_single_tuple = tree.kind(list) == NodeKind::Tuple && item_count == 1;
        self.breakables.push(Breakable {
            start: opener,
            end: closer,
            last_item_start: last_item.map_or(closer, |item| self.first_token(item)),
            last_item_end: last_item.map_or(closer, |item| self.last_token(item)),
            is_pipeline: false,
            trailing_comma: has_trailing_comma || is_single_tuple || self.is_index_list(list),
        });
        self.flag_set(opener, LIST_OPENER);
        if has_trailing_comma && !is_single_tuple {
            self.flag_set(before_closer, TRAILING_COMMA);
        }
        let spacing = self.spacing_mut(closer);
        spacing.owner = owner;
        spacing.place = if item_count == 0 { BreakPlace::AfterOpen } else { BreakPlace::BeforeClose };
    }

    /// The list of an index, which is stored right after it: it holds one value and no comma, R-270.
    fn is_index_list(&self, list: NodeIndex) -> bool {
        let parent = NodeIndex(list.0 + 1);
        parent.0 < self.tree.count()
            && self.tree.kind(parent) == NodeKind::Index
            && self.tree.slot(parent, 1) == Some(list)
    }

    /// A chain holding `|>` breaks before each of them once it does not fit.
    fn pipeline_spacings_set(&mut self, chain: NodeIndex) {
        let tree = self.tree;
        let owner = self.breakables.len() as u32;
        let mut has_pipe = false;
        for child in tree.children(chain) {
            let pipe = self.first_token(child);
            let is_infix =
                tree.kind(child) == NodeKind::Operator && Fixity::from_word(tree.data(child)[0]) == Fixity::Infix;
            if !is_infix || self.text(pipe) != b"|>" {
                continue;
            }
            has_pipe = true;
            let spacing = self.spacing_mut(pipe);
            spacing.owner = owner;
            spacing.place = BreakPlace::BeforePipe;
            let spacing = self.spacing_mut(self.token_after(pipe));
            spacing.owner = owner;
            spacing.place = BreakPlace::AfterPipe;
        }
        if has_pipe {
            let end = self.last_token(chain);
            self.breakables.push(Breakable {
                start: self.first_token(chain),
                end,
                last_item_start: end,
                last_item_end: end,
                is_pipeline: true,
                trailing_comma: false,
            });
        }
    }

    // -------------------------------------------------------------------------------------- statements kept as written

    /// Marks each statement holding a syntax error, a child of the file, a block or a struct's members, so it is kept
    /// as written and its file formatted around it: the innermost one holding an `Error` node, and the innermost ones
    /// on either side of each diagnostic's position.
    fn broken_statements_keep(&mut self) {
        let tree = self.tree;
        if !tree.kinds.contains(&NodeKind::Error) && !tree.diagnostics.iter().any(breaks_structure) {
            return;
        }
        let statement_of_token = self.statement_of_each_token();
        let mut broken: Vec<u32> = (0..tree.count())
            .map(NodeIndex)
            .filter(|&node| tree.kind(node) == NodeKind::Error)
            .map(|error| statement_of_token[self.first_token(error) as usize])
            .collect();
        for diagnostic in tree.diagnostics.iter().filter(|diagnostic| breaks_structure(diagnostic)) {
            let Some(label) = diagnostic.labels.iter().find(|label| label.primary) else { continue };
            let reported = tree.tokens.starts.partition_point(|&start| start <= label.span.start).saturating_sub(1);
            let token = tree.tokens.significant(TokenIndex(reported as u32)).0;
            broken.push(statement_of_token[self.token_before(token) as usize]);
            broken.push(statement_of_token[token as usize]);
        }
        broken.sort_unstable();
        broken.dedup();
        for statement in broken {
            if statement != NO_OWNER {
                self.statement_keep_as_written(NodeIndex(statement));
            }
        }
    }

    /// The innermost statement each token stands in, `NO_OWNER` outside any.
    fn statement_of_each_token(&self) -> Vec<u32> {
        let tree = self.tree;
        let count = tree.tokens.count() as usize;
        let mut statement_of_token = vec![NO_OWNER; count];
        // Children are stored before their parents, so the root and then descending indices visit every statement
        // list before the lists inside it, and the innermost statement holding a token is the last to claim it.
        for node in std::iter::once(SyntaxTree::ROOT).chain((1..tree.count()).rev().map(NodeIndex)) {
            if !matches!(tree.kind(node), NodeKind::File | NodeKind::Block | NodeKind::Members) {
                continue;
            }
            for statement in tree.children(node) {
                let first = self.first_token(statement) as usize;
                let last = (self.last_token(statement) as usize).min(count - 1);
                statement_of_token[first..=last].fill(statement.0);
            }
        }
        statement_of_token
    }

    fn statement_keep_as_written(&mut self, statement: NodeIndex) {
        let first = self.first_token(statement);
        let last = self.last_token(statement);
        for token in first..=last {
            self.flag_set(token, AS_WRITTEN);
        }
        self.flag_set(first, AS_WRITTEN_EDGE);
        let next = self.token_after(last);
        if self.kind(next) != TokenKind::Eof {
            self.flag_set(next, AS_WRITTEN_EDGE);
        }
    }

    // ------------------------------------------------------------------------------------------------------ separators

    fn trivia_between(&self, previous: u32, next: u32) -> GapTrivia {
        let mut trivia = GapTrivia { newlines: 0, has_comment: false };
        for token in previous + 1..next {
            let kind = self.kind(token);
            if kind == TokenKind::Whitespace {
                trivia.newlines += newline_count(self.text(token));
            } else if kind.is_trivia() {
                trivia.has_comment = true;
            }
        }
        trivia
    }

    /// The source between two tokens when it is kept as written: always inside a statement holding a syntax error, and
    /// at such a statement's edges when it holds no line break.
    #[inline]
    fn gap_as_written(&self, previous: u32, next: u32) -> Option<&'tree [u8]> {
        if !self.is_flagged(next, AS_WRITTEN | AS_WRITTEN_EDGE) {
            return None;
        }
        self.gap_of_broken_statement(previous, next)
    }

    #[cold]
    fn gap_of_broken_statement(&self, previous: u32, next: u32) -> Option<&'tree [u8]> {
        if self.token_before(next) != previous {
            return None;
        }
        let gap_start = self.tree.tokens.range(TokenIndex(previous)).end;
        let gap_end = self.tree.tokens.range(TokenIndex(next)).start;
        let gap = self.source.get(gap_start as usize..gap_end as usize)?;
        let is_edge = self.is_flagged(next, AS_WRITTEN_EDGE);
        if is_edge && gap.contains(&b'\n') {
            return None;
        }
        Some(gap)
    }

    /// The separator a pair of tokens with no comment between gets, `newlines` the line breaks in the source.
    fn separator(&self, previous: u32, next: u32, newlines: usize) -> Separator {
        let spacing = self.spacings[next as usize];
        if spacing.flags & (AS_WRITTEN_EDGE | VERBATIM | CLAUSE) != 0 {
            if spacing.flags & AS_WRITTEN_EDGE != 0 && newlines > 0 {
                return Separator::Newline(newlines);
            }
            if spacing.flags & VERBATIM != 0 {
                let is_spaced = previous + 1 < next;
                return if is_spaced { Separator::Space } else { Separator::None };
            }
            if spacing.flags & CLAUSE != 0 {
                return Separator::Newline(newlines.max(1));
            }
        }
        if spacing.owner != NO_OWNER {
            return self.breakable_separator(previous, next, newlines);
        }
        if spacing.flags & JOINS_LINE != 0 {
            return Separator::Space;
        }
        if newlines > 0 {
            return Separator::Newline(newlines);
        }
        self.glue_separator(previous, next)
    }

    /// The separator before a token of a list or pipeline, by how that is laid out.
    fn breakable_separator(&self, previous: u32, next: u32, newlines: usize) -> Separator {
        let spacing = self.spacings[next as usize];
        let is_broken = self.modes[spacing.owner as usize] == LineBreaks::Broken;
        let is_empty_pair = self.partners[previous as usize] == next;
        match spacing.place {
            BreakPlace::AfterOpen | BreakPlace::BeforeClose if is_broken && !is_empty_pair => {
                Separator::Newline(newlines.max(1))
            }
            BreakPlace::AfterComma | BreakPlace::BeforePipe if is_broken => Separator::Newline(newlines.max(1)),
            BreakPlace::AfterComma | BreakPlace::BeforePipe | BreakPlace::AfterPipe => Separator::Space,
            BreakPlace::None | BreakPlace::AfterOpen | BreakPlace::BeforeClose => self.glue_separator(previous, next),
        }
    }

    /// The separator two tokens ask for by their glue alone.
    fn glue_separator(&self, previous: u32, next: u32) -> Separator {
        if self.partners[previous as usize] == next {
            return Separator::None;
        }
        let touches =
            self.spacings[previous as usize].right == Glue::Touch || self.spacings[next as usize].left == Glue::Touch;
        if !touches {
            return Separator::Space;
        }
        let is_spaced = previous + 1 < next;
        if is_spaced && texts_join(self.text(previous), self.text(next)) {
            return Separator::Space;
        }
        Separator::None
    }

    /// The token is a trailing comma the list's mode drops.
    fn is_comma_dropped(&self, token: u32) -> bool {
        if !self.is_flagged(token, TRAILING_COMMA) || self.is_flagged(token, AS_WRITTEN) {
            return false;
        }
        let closer = self.token_after(token);
        let owner = self.spacings[closer as usize].owner;
        owner == NO_OWNER || self.modes[owner as usize] != LineBreaks::Broken
    }

    // ------------------------------------------------------------------------------------------------------- measuring

    /// The width from `from` to `to` on one line, `None` when a line break is forced between them; past `WIDTH_MAX`
    /// it stops, so a breakable is measured in time bounded by a line's width, not by its length.
    fn flat_width(&self, from: u32, to: u32) -> Option<usize> {
        let mut width = 0;
        let mut previous: Option<u32> = None;
        for token in from..=to {
            let kind = self.kind(token);
            if kind == TokenKind::Eof || width > WIDTH_MAX {
                break;
            }
            if kind.is_trivia() || (previous.is_some() && self.is_comma_dropped(token)) {
                continue;
            }
            if let Some(previous) = previous {
                width += self.flat_separator_width(previous, token)?;
            }
            let text = self.text(token);
            if text.contains(&b'\n') {
                return None;
            }
            width += text_width(text);
            previous = Some(token);
        }
        Some(width)
    }

    /// The width of the separator on one line, `None` where a line break is forced: a comment, a kept line break, a
    /// clause, or a position of a breakable already broken.
    fn flat_separator_width(&self, previous: u32, next: u32) -> Option<usize> {
        if let Some(gap) = self.gap_as_written(previous, next) {
            return if gap.contains(&b'\n') { None } else { Some(text_width(gap)) };
        }
        let trivia = self.trivia_between(previous, next);
        if trivia.has_comment {
            return None;
        }
        let place = self.spacings[next as usize].place;
        let separator = if !self.is_in_undecided_breakable(next) {
            self.separator(previous, next, trivia.newlines)
        } else if matches!(place, BreakPlace::AfterOpen | BreakPlace::BeforeClose) {
            self.glue_separator(previous, next)
        } else {
            Separator::Space
        };
        match separator {
            Separator::Newline(_) => None,
            Separator::Space => Some(1),
            Separator::None => Some(0),
        }
    }

    fn is_in_undecided_breakable(&self, token: u32) -> bool {
        let owner = self.spacings[token as usize].owner;
        owner != NO_OWNER && self.modes[owner as usize] == LineBreaks::Undecided
    }

    /// The width of what follows `end` on its line, up to the first place a line may break: a forced break, the
    /// opener of a list, or a `|>` of a pipeline not yet laid out; past `WIDTH_MAX` it stops.
    fn suffix_width(&self, end: u32) -> usize {
        let mut width = 0;
        let mut previous = end;
        let mut token = self.token_after(end);
        while self.kind(token) != TokenKind::Eof && width <= WIDTH_MAX {
            if self.is_comma_dropped(token) {
                token = self.token_after(token);
                continue;
            }
            let is_pipe = self.spacings[token as usize].place == BreakPlace::BeforePipe;
            if is_pipe && self.is_in_undecided_breakable(token) {
                break;
            }
            let Some(separator_width) = self.flat_separator_width(previous, token) else {
                return width + usize::from(self.is_comma_inserted_before(token));
            };
            width += separator_width;
            let text = self.text(token);
            if let Some(line_end) = text.iter().position(|&byte| byte == b'\n') {
                return width + text_width(&text[..line_end]);
            }
            width += text_width(text);
            if self.is_flagged(token, LIST_OPENER) {
                break;
            }
            previous = token;
            token = self.token_after(token);
        }
        width
    }

    /// A broken list closes at `token` and gets a trailing comma its source lacks, after its last item.
    fn is_comma_inserted_before(&self, token: u32) -> bool {
        let spacing = self.spacings[token as usize];
        if spacing.owner == NO_OWNER || spacing.place != BreakPlace::BeforeClose {
            return false;
        }
        let breakable = &self.breakables[spacing.owner as usize];
        let is_broken = self.modes[spacing.owner as usize] == LineBreaks::Broken;
        is_broken && !breakable.trailing_comma && !breakable.is_pipeline
    }

    /// A list or pipeline stays on one line when it and the rest of its line fit, and else breaks, R-004; a comment
    /// or blank line between its items breaks it.
    fn breakable_decide(&mut self, index: u32) {
        let breakable = self.breakables[index as usize];
        let fits = match self.flat_width(breakable.start, breakable.end) {
            Some(width) => self.column + width + self.suffix_width(breakable.end) <= WIDTH_MAX,
            None => false,
        };
        let is_flat = fits && !self.is_broken_by_trivia(index);
        self.modes[index as usize] = if is_flat { LineBreaks::Flat } else { LineBreaks::Broken };
        if !breakable.is_pipeline {
            self.open_lists.push(index);
        }
    }

    /// A comment at one of the breakable's own separators or before a list's `,`, or a blank line where a broken
    /// breakable keeps it: after its opener or a `,`, before its closer or a `|>`. After a `|>` and before a `,` the
    /// layout fixes the line, so a blank line there is dropped and breaks nothing.
    fn is_broken_by_trivia(&self, index: u32) -> bool {
        let breakable = self.breakables[index as usize];
        let mut previous = breakable.start;
        while previous < breakable.end {
            let token = self.token_after(previous);
            let spacing = self.spacings[token as usize];
            if spacing.owner == index {
                let trivia = self.trivia_between(previous, token);
                let keeps_blank_line = trivia.newlines > 1 && spacing.place != BreakPlace::AfterPipe;
                if trivia.has_comment || keeps_blank_line {
                    return true;
                }
                let is_after_comma = self.kind(previous) == TokenKind::Comma;
                if is_after_comma && self.trivia_between(self.token_before(previous), previous).has_comment {
                    return true;
                }
            }
            previous = token;
        }
        false
    }

    // --------------------------------------------------------------------------------------------------------- writing

    /// Lays the file out; the blank lines it starts and ends with stay as written, R-004, and a file with content ends
    /// in a line break.
    fn tokens_write(mut self) -> Vec<u8> {
        self.leading_newlines_write();
        let eof = self.tree.tokens.count() - 1;
        let mut previous: Option<u32> = None;
        for token in 0..eof {
            if self.kind(token).is_trivia() || (previous.is_some() && self.is_comma_dropped(token)) {
                continue;
            }
            self.separator_write(previous, token);
            self.breakables_decide_at(token);
            self.token_write(token);
            previous = Some(token);
        }
        if let Some(gap) = previous.and_then(|previous| self.end_as_written(previous, eof)) {
            self.output.extend_from_slice(gap);
            return self.output;
        }
        let trailing_newlines = self.comments_write(previous, eof);
        if !self.is_content_empty() {
            let length = self.output.len() + trailing_newlines.max(1);
            self.output.resize(length, b'\n');
        }
        self.output
    }

    fn leading_newlines_write(&mut self) {
        let leading_newlines = (0..self.tree.tokens.count())
            .take_while(|&token| self.kind(token) == TokenKind::Whitespace)
            .map(|token| newline_count(self.text(token)))
            .sum();
        self.output.resize(leading_newlines, b'\n');
        self.content_start = self.output.len();
    }

    /// Decides the lists and pipelines that start at `token`, outer first, now that its column is known.
    fn breakables_decide_at(&mut self, token: u32) {
        while let Some(&index) = self.breakables_by_start.get(self.breakables_decided) {
            if self.breakables[index as usize].start != token {
                break;
            }
            self.breakables_decided += 1;
            if !self.is_flagged(token, AS_WRITTEN) {
                self.breakable_decide(index);
            }
        }
    }

    /// The file's end after a statement kept as written, up to `Eof`, when no comment stands there: as written, so a
    /// token running to the end, an unterminated string, gains no line break.
    fn end_as_written(&self, previous: u32, eof: u32) -> Option<&'tree [u8]> {
        if !self.is_flagged(previous, AS_WRITTEN) || self.trivia_between(previous, eof).has_comment {
            return None;
        }
        self.source.get(self.tree.tokens.range(TokenIndex(previous)).end as usize..)
    }

    /// Nothing but the file's leading blank lines is written yet.
    fn is_content_empty(&self) -> bool {
        self.output.len() == self.content_start
    }

    fn token_write(&mut self, token: u32) {
        if let Some(bracket) = self.brackets.last_mut()
            && bracket.closer != token
        {
            bracket.content_started = true;
        }
        let text = self.text(token);
        if self.kind(token) == TokenKind::Number && !self.is_flagged(token, AS_WRITTEN) {
            self.output.extend(number_canonical(text));
        } else {
            self.output.extend_from_slice(text);
        }
        self.column_advance(text);
        self.brackets_update(token);
        self.trailing_comma_write(token);
    }

    /// Moves the column past `text`, which was just written.
    fn column_advance(&mut self, text: &[u8]) {
        match text.iter().rposition(|&byte| byte == b'\n') {
            Some(line_end) => self.column = text_width(&text[line_end + 1..]),
            None => self.column += text_width(text),
        }
    }

    /// Opens or closes the bracket and the list `token` is the bracket of.
    fn brackets_update(&mut self, token: u32) {
        let kind = self.kind(token);
        if is_opener(kind) {
            self.brackets.push(Bracket {
                closer: self.partners[token as usize],
                line_level: self.line_level,
                is_frame: false,
                content_started: false,
            });
        } else if is_closer(kind) {
            if self.brackets.last().is_some_and(|bracket| bracket.closer == token) {
                self.brackets.pop();
            }
            if self.open_lists.last().is_some_and(|&list| self.breakables[list as usize].end == token) {
                self.open_lists.pop();
            }
        }
    }

    /// The trailing comma a broken list lacks, after its last item's last `token`.
    fn trailing_comma_write(&mut self, token: u32) {
        let Some(&list) = self.open_lists.last() else { return };
        let breakable = self.breakables[list as usize];
        let has_item = breakable.last_item_start != breakable.end;
        let ends_last_item = has_item && breakable.last_item_end == token;
        let is_broken = self.modes[list as usize] == LineBreaks::Broken;
        if ends_last_item && is_broken && !breakable.trailing_comma && !self.is_flagged(token, AS_WRITTEN) {
            self.output.push(b',');
            self.column += 1;
        }
    }

    /// The comments and line breaks between two tokens, then the separator.
    fn separator_write(&mut self, previous: Option<u32>, next: u32) {
        let Some(previous) = previous else {
            let newlines = self.comments_write(None, next);
            if !self.is_content_empty() {
                self.newlines_write(newlines.max(1), Some(next));
            }
            return;
        };
        if let Some(gap) = self.gap_as_written(previous, next) {
            self.output.extend_from_slice(gap);
            self.column_advance(gap);
            return;
        }
        let trivia = self.trivia_between(previous, next);
        if trivia.has_comment {
            let newlines = self.comments_write(Some(previous), next);
            self.newlines_write(newlines.max(1), Some(next));
            return;
        }
        match self.separator(previous, next, trivia.newlines) {
            Separator::None => {}
            Separator::Space => {
                self.output.push(b' ');
                self.column += 1;
            }
            Separator::Newline(count) => self.newlines_write(count, Some(next)),
        }
    }

    /// Emits the comments between `previous` and `next`, one on the line of `previous` with its spacing as written,
    /// the others on lines of their own with the blank lines between as written; returns the line breaks after the
    /// last comment.
    fn comments_write(&mut self, previous: Option<u32>, next: u32) -> usize {
        let from = previous.map_or(0, |token| token + 1);
        let mut newlines = 0;
        let mut spaces: &[u8] = &[];
        for token in from..next {
            let kind = self.kind(token);
            if kind == TokenKind::Whitespace {
                spaces = self.text(token);
                newlines += newline_count(spaces);
                continue;
            }
            if !kind.is_trivia() {
                continue;
            }
            if !self.is_content_empty() {
                if newlines == 0 {
                    self.comment_spaces_write(spaces);
                } else {
                    self.newlines_write(newlines, None);
                }
            }
            let comment = comment_trimmed(self.text(token));
            self.output.extend_from_slice(comment);
            self.column += text_width(comment);
            newlines = 0;
            spaces = &[];
        }
        newlines
    }

    /// The spaces before a comment on the line of the token before it, as written, one at least.
    fn comment_spaces_write(&mut self, spaces: &[u8]) {
        let start = self.output.len();
        self.output.extend(spaces.iter().copied().filter(|&byte| byte == b' ' || byte == b'\t'));
        if self.output.len() == start {
            self.output.push(b' ');
        }
        self.column += self.output.len() - start;
    }

    /// Line breaks, then the indentation of the line `token` starts, a comment's when `None`.
    fn newlines_write(&mut self, count: usize, token: Option<u32>) {
        if let Some(bracket) = self.brackets.last_mut()
            && !bracket.content_started
        {
            bracket.is_frame = true;
            bracket.content_started = true;
        }
        let level = self.line_level_of(token);
        self.output.resize(self.output.len() + count, b'\n');
        self.output.resize(self.output.len() + level * INDENT_WIDTH, b' ');
        self.column = level * INDENT_WIDTH;
        self.line_level = level;
    }

    /// A closer at a line's start stands at its opener's line's level; a statement, item, clause or comment at the
    /// level of the innermost frame; any other line continues one level deeper.
    fn line_level_of(&self, token: Option<u32>) -> usize {
        if let Some(bracket) = self.brackets.last()
            && token == Some(bracket.closer)
        {
            return bracket.line_level;
        }
        let innermost_frame = self.brackets.iter().rev().find(|bracket| bracket.is_frame);
        let frame_level = innermost_frame.map_or(0, |frame| frame.line_level + 1);
        let is_continuation = token.is_some_and(|token| !self.is_flagged(token, STARTS_ITEM | CLAUSE));
        if is_continuation { frame_level + 1 } else { frame_level }
    }
}

/// Whether the diagnostic's statement has no whole structure. The scope line's own, N0001 and N0006, and a malformed
/// number's, N0010, leave it whole.
fn breaks_structure(diagnostic: &Diagnostic) -> bool {
    !matches!(diagnostic.code, Code::MissingScopeLine | Code::DocCommentAboveScopeLine | Code::LiteralInvalid)
}

fn is_opener(kind: TokenKind) -> bool {
    matches!(kind, TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen)
}

fn is_closer(kind: TokenKind) -> bool {
    matches!(kind, TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose)
}

fn newline_count(text: &[u8]) -> usize {
    text.iter().filter(|&&byte| byte == b'\n').count()
}

fn is_comment(kind: TokenKind) -> bool {
    kind.is_trivia() && kind != TokenKind::Whitespace
}

/// Columns a text takes, one per character.
fn text_width(text: &[u8]) -> usize {
    match std::str::from_utf8(text) {
        Ok(text) => text.chars().count(),
        Err(_) => text.len(),
    }
}

/// Whether two tokens would lex as one if they touched, by their edge characters: two name characters, two symbol
/// characters, `//`, or a name before a `"`.
fn texts_join(left: &[u8], right: &[u8]) -> bool {
    let (Some(&last), Some(&first)) = (left.last(), right.first()) else { return false };
    let is_name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let names_join = is_name(last) && (is_name(first) || first == b'"');
    let symbols_join = is_symbol_edge(last) && is_symbol_edge(first);
    names_join || symbols_join
}

/// A byte a symbol run may hold or join: R-257's symbol characters, `.` and `:`.
fn is_symbol_edge(byte: u8) -> bool {
    matches!(
        byte,
        b'+' | b'-' | b'*' | b'/' | b'%' | b'<' | b'>' | b'=' | b'!' | b'?' | b'&' | b'|' | b'^' | b'~' | b'.' | b':'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn formatted(source: &str) -> String {
        match format(source.as_bytes(), FileId(0), "main") {
            Ok(output) => String::from_utf8_lossy(&output).into_owned(),
            Err(refusal) => panic!("{source:?} is refused: {refusal}"),
        }
    }

    /// Formats `source`, checks the output formats to itself, and returns it.
    fn stable(source: &str) -> String {
        let output = formatted(source);
        assert_eq!(formatted(&output), output, "formatting {source:?} twice changes it");
        output
    }

    #[test]
    fn print_gives_the_source_back() {
        for source in ["scope main;\n// a\nconst x := f(1,  2) ;\n", "\t \n", "", "scope main;\nconst x := (;\n}"] {
            let tree = parse(source.as_bytes(), FileId(0), "main");
            assert_eq!(print(&tree, source.as_bytes()).as_deref(), Ok(source.as_bytes()));
            assert_eq!(lossless_check(source.as_bytes()), Ok(()));
        }
    }

    #[test]
    fn spacing_is_canonical_and_keeps_fixity() {
        assert_eq!(stable("scope main;\nconst x:=a+b *  -c;\n"), "scope main;\nconst x := a + b * -c;\n");
        assert_eq!(stable("scope main;\nconst y := x!.bytes( ) ;\n"), "scope main;\nconst y := x!.bytes();\n");
        assert_eq!(stable("scope main;\nconst s := t[ .. ] ;\n"), "scope main;\nconst s := t[..];\n");
        assert_eq!(stable("scope main;\nconst p := .{x=1,y = 2};\n"), "scope main;\nconst p := .{ x = 1, y = 2 };\n");
        let renamed = "scope main;\nconst .{ println as say, io = .{ x as y } } := s;\n";
        assert_eq!(stable("scope main;\nconst .{println  as\tsay,io=.{x as y}}:=s;\n"), renamed);
        assert_eq!(stable("scope main;\nconst e := .{};\n"), "scope main;\nconst e := .{};\n");
        assert_eq!(stable("scope main;\nconst t := (a,);\n"), "scope main;\nconst t := (a,);\n");
        assert_eq!(
            stable("scope main;\nconst f := fn[a](b:u32)->u32{return b;};\n"),
            "scope main;\nconst f := fn[a](b: u32) -> u32 { return b; };\n"
        );
        assert_eq!(stable("scope main;\nconst (_ +  _) := f;\n"), "scope main;\nconst (_ + _) := f;\n");
        assert_eq!(
            stable("scope main;\nconst n := not  x and a - -b;\n"),
            "scope main;\nconst n := not x and a - -b;\n"
        );
        for kept in ["not *p", "not -p", "a and not *p", "not not *p", "&mut *p", "return not *p == 1"] {
            let source = format!("scope main;\nconst f := fn() {{\n    {kept};\n}};\n");
            assert_eq!(stable(&source), source);
        }
        assert_eq!(
            stable("scope main;\n@c_import( .{ library = \"c\" } )\nconst g: fn();\n"),
            "scope main;\n@c_import(.{ library = \"c\" })\nconst g: fn();\n"
        );
    }

    #[test]
    fn lists_join_when_they_fit_and_break_one_item_per_line() {
        assert_eq!(stable("scope main;\nconst x := f(\n    a,\n    b,\n);\n"), "scope main;\nconst x := f(a, b);\n");
        let long = format!("scope main;\nconst x := f({});\n", ["argument_with_a_long_name"; 5].join(", "));
        assert_eq!(
            stable(&long),
            format!("scope main;\nconst x := f(\n{}\n);\n", ["    argument_with_a_long_name,"; 5].join("\n"))
        );
        let nested = format!("scope main;\nconst x := f(g({}), h);\n", ["argument_name"; 7].join(", "));
        assert_eq!(
            stable(&nested),
            format!("scope main;\nconst x := f(\n    g({}),\n    h,\n);\n", ["argument_name"; 7].join(", "))
        );
    }

    #[test]
    fn a_list_holding_a_line_break_breaks_one_item_per_line() {
        let source = "scope main;\nconst x := run(a, fn() {\n    go();\n});\n";
        assert_eq!(stable(source), "scope main;\nconst x := run(\n    a,\n    fn() {\n        go();\n    },\n);\n");
        let items: Vec<String> =
            (0..12).map(|index| format!(".group_{index} = .{{ higher = .{{ .other }} }}")).collect();
        let source = format!("scope main;\nconst G := groups(.{{ {} }});\n", items.join(", "));
        let broken: Vec<String> = items.iter().map(|item| format!("        {item},")).collect();
        assert_eq!(
            stable(&source),
            format!("scope main;\nconst G := groups(\n    .{{\n{}\n    }},\n);\n", broken.join("\n"))
        );
    }

    #[test]
    fn numbers_take_their_canonical_spelling() {
        assert_eq!(
            stable("scope main;\nconst x := 0XffP3 + 1E9 + 0B101 + 0O17 + 0xabc_def + 0x1.8P-3 + 2.5E+3;\n"),
            "scope main;\nconst x := 0xFFp3 + 1e9 + 0b101 + 0o17 + 0xABC_DEF + 0x1.8p-3 + 2.5e+3;\n"
        );
        for kept in ["12km", "0xfg", "1e", "0755", "1__0", "0x1.8", "0b2", "1_"] {
            let canonical: Vec<u8> = number_canonical(kept.as_bytes()).collect();
            assert_eq!(canonical, kept.as_bytes(), "{kept} is no literal of R-262's forms and stays as written");
        }
        let canonical: Vec<u8> = number_canonical(b"0xdeadBEEFp+12").collect();
        assert_eq!(canonical, b"0xDEADBEEFp+12");
    }

    #[test]
    fn trees_differ_names_a_changed_structure_token_or_number() {
        let source = b"scope main;\nconst x := f(a, 0xff);\n";
        let tree = parse(source, FileId(0), "main");
        assert_eq!(trees_differ(&tree, source, &tree, source), None);
        let canonical = b"scope main;\nconst x := f(a, 0xFF);\n";
        assert_eq!(trees_differ(&tree, source, &parse(canonical, FileId(0), "main"), canonical), None);
        let renamed = b"scope main;\nconst x := f(b, 0xff);\n";
        let problem = trees_differ(&tree, source, &parse(renamed, FileId(0), "main"), renamed);
        assert!(problem.is_some_and(|problem| problem.contains("changes its text")));
        let mut reshaped = tree.clone();
        let list = (0..tree.count()).find(|&index| tree.kind(NodeIndex(index)) == NodeKind::ArgumentList).unwrap_or(0);
        let [start, _] = tree.data(NodeIndex(list));
        reshaped.extra.swap(start as usize, start as usize + 1);
        let problem = trees_differ(&tree, source, &reshaped, source);
        assert!(problem.is_some_and(|problem| problem.contains("nodes differ")));
    }

    #[test]
    fn pipelines_break_before_each_pipe_once_too_long() {
        assert_eq!(
            stable("scope main;\nconst n := xs\n    |> iter.count();\n"),
            "scope main;\nconst n := xs |> iter.count();\n"
        );
        let stage = "iter.filter(fn(entity) entity.health < threshold)";
        let source = format!("scope main;\nconst n := entities |> {stage} |> {stage} |> iter.sum();\n");
        assert_eq!(
            stable(&source),
            format!("scope main;\nconst n := entities\n    |> {stage}\n    |> {stage}\n    |> iter.sum();\n")
        );
    }

    #[test]
    fn loop_label_touches_and_stands_before_the_limit() {
        assert_eq!(
            stable("scope main;\nconst f := fn() {\n loop:outer   limit  iterations 3{ continue outer ; }\n};\n"),
            "scope main;\nconst f := fn() {\n    loop:outer limit iterations 3 { continue outer; }\n};\n"
        );
    }

    #[test]
    fn a_membership_test_in_parentheses_is_spaced_as_one_outside_them() {
        assert_eq!(
            stable("scope main;\nconst S := struct(T: type) { a: T; } requires not  T:A+B and( T :A or T==b8 );\n"),
            "scope main;\nconst S := struct(T: type) { a: T; } requires not T: A + B and (T: A or T == b8);\n"
        );
    }

    #[test]
    fn a_types_limit_stays_on_the_line_of_its_requires() {
        for kept in [
            "scope main;\nconst S := struct(T: type) { a: T; } requires a > 0 limit depth 3;\n",
            "scope main;\nconst D := distinct(T: type) T requires value > 0 limit depth 3;\n",
        ] {
            assert_eq!(stable(kept), kept);
        }
    }

    #[test]
    fn a_forms_block_keeps_its_captures_after_a_space() {
        let source = "scope main;\nconst f := fn() {\n    if ready [total,mut x]{ go(); }\n};\n";
        assert_eq!(stable(source), "scope main;\nconst f := fn() {\n    if ready [total, mut x] { go(); }\n};\n");
    }

    #[test]
    fn function_clauses_stand_on_their_own_lines() {
        assert_eq!(
            stable("scope main;\nconst f := fn(x: u32) -> u32 requires x > 0 limit depth 8 {\n    return x;\n};\n"),
            "scope main;\nconst f := fn(x: u32) -> u32\nrequires x > 0\nlimit depth 8\n{\n    return x;\n};\n"
        );
        assert_eq!(
            stable(
                "scope main;\nconst S := struct { a: u32; }\nrequires a > 0;\nconst h: u32 = 1\n    requires h < 2;\n"
            ),
            "scope main;\nconst S := struct { a: u32; } requires a > 0;\nconst h: u32 = 1 requires h < 2;\n"
        );
    }

    #[test]
    fn comments_blank_lines_and_breaks_stay_as_written() {
        let source = "//! file\n\nscope main;\n\n\n// above\nconst x := 1;   // after, aligned\n\nconst y := fn() {\n    // inside\n    go();\n\n    stop();\n};\n";
        assert_eq!(stable(source), source);
        assert_eq!(stable("\n\nscope main;   \n\tconst x := 1;\t\n\n"), "\n\nscope main;\nconst x := 1;\n\n");
        assert_eq!(stable("\n \n"), "\n\n");
        assert_eq!(stable("// only\n\n\n"), "// only\n\n\n");
        assert_eq!(
            stable("scope main;\nconst x := f(a, // first\n    b);\n"),
            "scope main;\nconst x := f(\n    a, // first\n    b,\n);\n"
        );
        assert_eq!(stable("scope main;\nconst x := a +\nb;\n"), "scope main;\nconst x := a +\n    b;\n");
    }

    #[test]
    fn blocks_indent_four_spaces_per_level() {
        let source =
            "scope main;\nconst f := fn() {\nif a {\nswitch b {\ncase _: { go(); };\n}\n} else {\nstop();\n}\n};\n";
        assert_eq!(
            stable(source),
            "scope main;\nconst f := fn() {\n    if a {\n        switch b {\n            case _: { go(); };\n        }\n    } else {\n        stop();\n    }\n};\n"
        );
    }

    #[test]
    fn statements_with_syntax_errors_stay_as_written_and_the_rest_formats() {
        assert_eq!(stable("scope main;\nconst x := (;\n"), "scope main;\nconst x := (;\n");
        assert_eq!(
            stable("scope main;\nconst  a:=1;\nconst x :=  1 2 ;\nconst b:=2;\n"),
            "scope main;\nconst a := 1;\nconst x :=  1 2 ;\nconst b := 2;\n"
        );
        assert_eq!(
            stable("scope main;\nconst f := fn() {\n  go( );\n  let y :=  x'c' ;\n  stop( );\n};\n"),
            "scope main;\nconst f := fn() {\n    go();\n    let y :=  x'c' ;\n    stop();\n};\n"
        );
        assert_eq!(stable("scope main;\n}  const b:=2;\n"), "scope main;\n}  const b := 2;\n");
        assert_eq!(stable("scope  if;\nconst b:=2;\n"), "scope  if;\nconst b := 2;\n");
        assert_eq!(format(b"const x:=1;", FileId(0), "main").as_deref(), Ok(&b"const x := 1;\n"[..]));
        assert_eq!(format(b"", FileId(0), "main").as_deref(), Ok(&b""[..]));
        assert!(Refusal::Unstable("a fault".to_owned()).to_string().contains("a fault"));
    }

    #[test]
    fn lines_dump_numbers_and_levels() {
        let output = b"scope main;\nconst f := fn() {\n    go();\n};\n";
        let dumped: Vec<String> = lines(output).map(|line| line.line()).collect();
        assert_eq!(dumped, ["1 0 \"scope main;\"", "2 0 \"const f := fn() {\"", "3 1 \"    go();\"", "4 0 \"};\""]);
        assert_eq!(lines(b"").count(), 0);
        let fields = lines(output).nth(2).map(|line| line.fields()).unwrap_or_default();
        assert_eq!(fields.get("level").and_then(serde_json::Value::as_u64), Some(1));
    }

    #[test]
    fn parse_target_holds_on_any_bytes() {
        for bytes in [&b"scope main;\nconst x := f(a,b);\n"[..], b"\xff(", b"{{{", b"", b"scope main;\n@"] {
            parse_target(bytes);
        }
    }
}
