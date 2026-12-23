//! `nya format`, R-004: the lossless reprint of a tree, and the one fixed style. Formatting changes only the space
//! between tokens, the trailing commas of lists and the spelling of numbers: four spaces per level, a list on one line
//! when it fits in 120 columns and else one item per line with a trailing comma, a pipeline broken before each `|>`
//! once it does not fit, every infix operator spaced on both sides, R-257, a function's `requires` and `limit` on
//! their own lines between the signature and the body, every other clause after what it constrains, hex digits
//! uppercase and base prefixes and exponents lowercase, R-262. Every other line break, the blank lines and the
//! comments stay as written, so formatting is idempotent. A statement holding a syntax error is kept as written and
//! the rest of its file formatted around it, so no file is refused for its errors; only an output that would not parse
//! back to the same tree, tokens, comments and diagnostics is, a formatter fault.

use std::fmt;
use std::ops::Range;

use harness::log::Level;

use crate::diagnostic::{Code, FileId};
use crate::syntax::{Fixity, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind, parse};

/// The column budget of a line, R-004.
pub const WIDTH_MAX: usize = 120;
/// The spaces of one indentation level, R-004.
pub const INDENT_WIDTH: usize = 4;

/// The source again from its tree, every token once in order through the spans the tree gives each node.
pub fn print(tree: &SyntaxTree, source: &[u8]) -> Result<Vec<u8>, String> {
    let mut output = Vec::with_capacity(source.len());
    tree.spans_walk(|tokens: Range<u32>| {
        for index in tokens {
            output.extend_from_slice(tree.tokens.text(TokenIndex(index), source));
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
    let bytes = source.len() as u64;
    let _span = harness::probe!("format", bytes);
    let formatted = tree_layout(tree, source, stem);
    let lines = formatted.as_ref().map_or(0, |output| output.iter().filter(|&&byte| byte == b'\n').count() as u64);
    harness::log!(Level::Debug, "format.file", bytes, lines);
    harness::counter!("format.bytes", bytes);
    harness::counter!("format.lines", lines);
    formatted
}

fn tree_layout(tree: &SyntaxTree, source: &[u8], stem: &str) -> Result<Vec<u8>, Refusal> {
    let output = Layout::new(tree, source).run();
    let again = parse(&output, FileId(0), stem);
    if let Some(problem) = trees_differ(tree, source, &again, &output) {
        return Err(Refusal::Unstable(problem));
    }
    Ok(output)
}

/// What differs between a tree and the tree of its formatted output: the diagnostics' codes, the nodes, whose kinds,
/// data words and `extra` hold no token position and so are equal exactly when the structure is, an operator's fixity
/// among them, a significant token other than a comma, a number by its canonical spelling, or a comment.
fn trees_differ(tree: &SyntaxTree, source: &[u8], again: &SyntaxTree, output: &[u8]) -> Option<String> {
    let codes = |tree: &SyntaxTree| tree.diagnostics.iter().map(|diagnostic| diagnostic.code).collect::<Vec<Code>>();
    if codes(tree) != codes(again) {
        return Some(format!("the diagnostics change from {:?} to {:?}", codes(tree), codes(again)));
    }
    if tree.kinds != again.kinds || tree.data != again.data || tree.extra != again.extra {
        let at = (0..tree.count().min(again.count())).map(NodeIndex).find(|&node| {
            tree.kind(node) != again.kind(node)
                || tree.data(node) != again.data(node)
                || tree.slots(node).ne(again.slots(node))
        });
        return Some(format!(
            "the nodes differ from node {}",
            at.map_or(tree.count().min(again.count()), |node| node.0)
        ));
    }
    let mut after = tokens_compared(again);
    for before in tokens_compared(tree) {
        let Some(after) = after.next() else {
            return Some("the output lacks tokens".to_owned());
        };
        let (before_text, after_text) = (tree.tokens.text(before, source), again.tokens.text(after, output));
        let same = match tree.tokens.kind(before) {
            TokenKind::Number => number_canonical(before_text).eq(number_canonical(after_text)),
            _ => before_text == after_text,
        };
        if !same || tree.tokens.kind(before) != again.tokens.kind(after) {
            return Some(format!("token {} changes its text", before.0));
        }
    }
    if after.next().is_some() {
        return Some("the output has tokens the source lacks".to_owned());
    }
    if !comments_trimmed(tree, source).eq(comments_trimmed(again, output)) {
        return Some("the comments differ".to_owned());
    }
    None
}

/// The file's comments in order, each without the spaces at its end.
fn comments_trimmed<'tree>(tree: &'tree SyntaxTree, source: &'tree [u8]) -> impl Iterator<Item = &'tree [u8]> + 'tree {
    (0..tree.tokens.count())
        .map(TokenIndex)
        .filter(|&index| is_comment(tree.tokens.kind(index)))
        .map(|index| comment_trimmed(tree.tokens.text(index, source)))
}

/// The significant tokens formatting keeps, every one but the commas, whose trailing ones it may drop or add.
fn tokens_compared(tree: &SyntaxTree) -> impl Iterator<Item = TokenIndex> + '_ {
    (0..tree.tokens.count())
        .map(TokenIndex)
        .filter(|&index| !tree.tokens.kind(index).is_trivia() && tree.tokens.kind(index) != TokenKind::Comma)
}

/// A number literal's spelling as `nya format` writes it, R-262: hex digits uppercase, the base prefix and the
/// exponent letter lowercase, every other byte as written. A token that is no literal of R-262's forms stays as
/// written, since the checker reports it.
pub fn number_canonical(text: &[u8]) -> impl Iterator<Item = u8> + '_ {
    let valid = number_valid(text);
    let hexadecimal = valid && matches!(text.get(1), Some(b'x' | b'X'));
    let exponent = text.iter().position(|&byte| matches!(byte, b'p' | b'P')).filter(|_| hexadecimal);
    let digits_end = exponent.unwrap_or(text.len());
    text.iter().enumerate().map(move |(index, &byte)| match () {
        _ if !valid => byte,
        _ if hexadecimal && (2..digits_end).contains(&index) => byte.to_ascii_uppercase(),
        _ => byte.to_ascii_lowercase(),
    })
}

/// Whether `text` is a number literal of R-262: decimal, `0x`, `0o` or `0b` integers, decimal floats with a fraction,
/// an exponent or both, and hexadecimal floats with their binary exponent, `_` only between two digits.
fn number_valid(text: &[u8]) -> bool {
    fn digits(text: &[u8], radix: u32) -> bool {
        let digit = |byte: &u8| char::from(*byte).is_digit(radix);
        text.first().is_some_and(digit)
            && text.last().is_some_and(digit)
            && text.iter().all(|byte| digit(byte) || *byte == b'_')
            && !text.windows(2).any(|pair| pair == b"__")
    }
    fn exponent(text: &[u8]) -> bool {
        digits(text.strip_prefix(b"+").or_else(|| text.strip_prefix(b"-")).unwrap_or(text), 10)
    }
    fn split(text: &[u8], at: impl Fn(u8) -> bool) -> (&[u8], Option<&[u8]>) {
        match text.iter().position(|&byte| at(byte)) {
            Some(position) => (&text[..position], Some(&text[position + 1..])),
            None => (text, None),
        }
    }
    match text {
        [b'0', b'x' | b'X', rest @ ..] => {
            let (mantissa, power) = split(rest, |byte| matches!(byte, b'p' | b'P'));
            let (whole, fraction) = split(mantissa, |byte| byte == b'.');
            digits(whole, 16)
                && fraction.is_none_or(|fraction| digits(fraction, 16) && power.is_some())
                && power.is_none_or(exponent)
        }
        [b'0', b'o' | b'O', rest @ ..] => digits(rest, 8),
        [b'0', b'b' | b'B', rest @ ..] => digits(rest, 2),
        _ => {
            let (mantissa, power) = split(text, |byte| matches!(byte, b'e' | b'E'));
            let (whole, fraction) = split(mantissa, |byte| byte == b'.');
            digits(whole, 10)
                && (whole == b"0" || !whole.starts_with(b"0"))
                && fraction.is_none_or(|fraction| digits(fraction, 10))
                && power.is_none_or(exponent)
        }
    }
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

/// Where a separator sits in the construct that owns it.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
#[repr(u8)]
enum Place {
    #[default]
    None,
    AfterOpen,
    BeforeClose,
    AfterComma,
    BeforePipe,
    AfterPipe,
}

/// The token starts a statement, member, case, list item or annotation, so a line it starts is not a continuation.
const UNIT: u8 = 1;
/// A function's `requires`, `limit` or the body after them: on a line of its own at the statement's level.
const CLAUSE: u8 = 2;
/// A `requires` outside a function: after what it constrains, on its line.
const JOIN: u8 = 4;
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

/// What the layout knows of one token: its glue on each side, its flags, and the construct owning the separator
/// before it.
#[derive(Clone, Copy, Default, Debug)]
struct Role {
    left: Glue,
    right: Glue,
    flags: u8,
    place: Place,
    owner: u32,
}

const _: () = assert!(size_of::<Role>() == 8);
const _: () = assert!(size_of::<Construct>() == 20);
const _: () = assert!(size_of::<Bracket>() == 16);
const _: () = assert!(size_of::<Mode>() == 1);

const NO_OWNER: u32 = u32::MAX;

/// A list or a pipeline, whose line breaks the layout decides.
#[derive(Clone, Copy, Debug)]
struct Construct {
    start: u32,
    end: u32,
    /// The first and last token of the last item, a list's.
    last_item_start: u32,
    last_item_end: u32,
    pipeline: bool,
    /// The source has the comma after the last item, or the list takes none that its layout would add.
    trailing_comma: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
enum Mode {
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

/// An open bracket during the layout: its closer, the level of the line it opened on, and whether its content
/// started on a line of its own, which makes it a frame its lines indent under.
struct Bracket {
    closer: u32,
    line_level: usize,
    frame: bool,
    content_started: bool,
}

struct Layout<'tree> {
    tree: &'tree SyntaxTree,
    source: &'tree [u8],
    roles: Vec<Role>,
    /// The matching bracket of each bracket token.
    partners: Vec<u32>,
    constructs: Vec<Construct>,
    modes: Vec<Mode>,
    /// Construct indices by start token, outer first.
    order: Vec<u32>,
    next_construct: usize,
    output: Vec<u8>,
    /// The output's length after the blank lines the file starts with, which the content follows.
    content_start: usize,
    column: usize,
    line_level: usize,
    brackets: Vec<Bracket>,
    /// The broken lists open now, for the trailing comma their last item gets.
    lists: Vec<u32>,
}

impl<'tree> Layout<'tree> {
    fn new(tree: &'tree SyntaxTree, source: &'tree [u8]) -> Self {
        let count = tree.tokens.count() as usize;
        let mut layout = Self {
            tree,
            source,
            roles: vec![Role { owner: NO_OWNER, ..Role::default() }; count],
            partners: vec![u32::MAX; count],
            constructs: Vec::new(),
            modes: Vec::new(),
            order: Vec::new(),
            next_construct: 0,
            output: Vec::with_capacity(source.len() + source.len() / 8),
            column: 0,
            line_level: 0,
            brackets: Vec::new(),
            lists: Vec::new(),
            content_start: 0,
        };
        layout.partners_find();
        layout.roles_default();
        layout.roles_from_tree();
        layout.as_written_mark();
        layout.modes = vec![Mode::Undecided; layout.constructs.len()];
        let mut order: Vec<u32> = (0..layout.constructs.len() as u32).collect();
        order.sort_by_key(|&index| layout.constructs[index as usize].start);
        layout.order = order;
        layout
    }

    fn kind(&self, token: u32) -> TokenKind {
        self.tree.tokens.kind(TokenIndex(token))
    }

    fn text(&self, token: u32) -> &'tree [u8] {
        self.tree.tokens.text(TokenIndex(token), self.source)
    }

    fn partners_find(&mut self) {
        let mut open: Vec<u32> = Vec::new();
        for token in 0..self.tree.tokens.count() {
            match self.kind(token) {
                TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => open.push(token),
                TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => {
                    if let Some(opener) = open.pop() {
                        self.partners[opener as usize] = token;
                        self.partners[token as usize] = opener;
                    }
                }
                _ => {}
            }
        }
    }

    /// Glue by token kind alone, before the tree refines it.
    fn roles_default(&mut self) {
        for token in 0..self.tree.tokens.count() {
            let (left, right) = match self.kind(token) {
                TokenKind::ParenOpen | TokenKind::BracketOpen => (Glue::Neutral, Glue::Touch),
                TokenKind::ParenClose | TokenKind::BracketClose => (Glue::Touch, Glue::Neutral),
                TokenKind::BraceOpen => (Glue::Space, Glue::Space),
                TokenKind::BraceClose => (Glue::Space, Glue::Neutral),
                TokenKind::Comma | TokenKind::Semicolon | TokenKind::Colon => (Glue::Touch, Glue::Space),
                TokenKind::ColonEqual | TokenKind::Symbol => (Glue::Space, Glue::Space),
                TokenKind::Dot | TokenKind::At | TokenKind::Hash | TokenKind::Dollar => (Glue::Neutral, Glue::Touch),
                _ => (Glue::Neutral, Glue::Neutral),
            };
            let role = &mut self.roles[token as usize];
            role.left = left;
            role.right = right;
        }
    }

    fn role(&mut self, token: u32) -> &mut Role {
        let last = self.roles.len() - 1;
        &mut self.roles[(token as usize).min(last)]
    }

    fn first(&self, node: NodeIndex) -> u32 {
        self.tree.main_token(node).0
    }

    fn last(&self, node: NodeIndex) -> u32 {
        self.tree.last_token(node).0
    }

    /// The first significant token after `token`.
    fn after(&self, token: u32) -> u32 {
        self.tree.tokens.significant(TokenIndex(token + 1)).0
    }

    /// The last significant token before `token`.
    fn before(&self, token: u32) -> u32 {
        (0..token).rev().find(|&index| !self.kind(index).is_trivia()).unwrap_or(0)
    }

    fn label_touch(&mut self, label: Option<NodeIndex>) {
        if let Some(label) = label {
            let colon = self.before(self.first(label));
            self.role(colon).left = Glue::Touch;
            self.role(colon).right = Glue::Touch;
        }
    }

    /// The opener of a list that must touch what stands before it.
    fn opener_touch(&mut self, list: Option<NodeIndex>) {
        if let Some(list) = list {
            let opener = self.first(list);
            self.role(opener).left = Glue::Touch;
        }
    }

    fn roles_from_tree(&mut self) {
        let tree = self.tree;
        let mut stack = vec![SyntaxTree::ROOT];
        let mut results = Vec::new();
        while let Some(node) = stack.pop() {
            let start = stack.len();
            stack.extend(tree.children(node));
            stack[start..].reverse();
            self.node_roles(node);
            if tree.kind(node) == NodeKind::Function
                && let (Some(parameters), Some(result)) = (tree.slot(node, 1), tree.slot(node, 2))
                && tree.children(parameters).next().is_some()
            {
                results.push(result);
            }
        }
        // A signature that does not fit breaks at its parameters, so no line ends within its result, `-> f64[N]`.
        for result in results {
            for token in self.first(result)..=self.last(result) {
                self.role(token).flags &= !LIST_OPENER;
            }
        }
    }

    /// Marks each statement holding a syntax error, a child of the file, a block or a struct's members, so it is kept
    /// as written and its file formatted around it: the innermost one holding an `Error` node, and the innermost ones
    /// on either side of each diagnostic's position. The scope line's own diagnostics, N0001 and N0006, leave
    /// the structure whole and mark nothing.
    fn as_written_mark(&mut self) {
        let tree = self.tree;
        let structural = |diagnostic: &&crate::diagnostic::Diagnostic| {
            !matches!(diagnostic.code, Code::MissingScopeLine | Code::DocCommentAboveScopeLine)
        };
        let has_errors = tree.kinds.contains(&NodeKind::Error);
        if !has_errors && !tree.diagnostics.iter().any(|diagnostic| structural(&diagnostic)) {
            return;
        }
        let count = tree.tokens.count() as usize;
        let mut statement_of = vec![NO_OWNER; count];
        // Children are stored before their parents, so the root and then descending indices visit every statement
        // list before the lists inside it, and the innermost statement holding a token is the last to claim it.
        for node in std::iter::once(SyntaxTree::ROOT).chain((1..tree.count()).rev().map(NodeIndex)) {
            if matches!(tree.kind(node), NodeKind::File | NodeKind::Block | NodeKind::Members) {
                for child in tree.children(node) {
                    let (first, last) = (self.first(child) as usize, self.last(child) as usize);
                    statement_of[first..=last.min(count - 1)].fill(child.0);
                }
            }
        }
        let mut marked: Vec<u32> = (0..tree.count())
            .map(NodeIndex)
            .filter(|&node| tree.kind(node) == NodeKind::Error)
            .map(|node| statement_of[self.first(node) as usize])
            .collect();
        for diagnostic in tree.diagnostics.iter().filter(structural) {
            let Some(label) = diagnostic.labels.iter().find(|label| label.primary) else { continue };
            let at = tree.tokens.starts.partition_point(|&start| start <= label.span.start).saturating_sub(1);
            let after = tree.tokens.significant(TokenIndex(at as u32)).0;
            for token in [self.before(after), after] {
                marked.push(statement_of[token as usize]);
            }
        }
        marked.sort_unstable();
        marked.dedup();
        for statement in marked.into_iter().filter(|&statement| statement != NO_OWNER) {
            let (first, last) = (self.first(NodeIndex(statement)), self.last(NodeIndex(statement)));
            for token in first..=last {
                self.role(token).flags |= AS_WRITTEN;
            }
            self.role(first).flags |= AS_WRITTEN_EDGE;
            let next = self.after(last);
            if self.kind(next) != TokenKind::Eof {
                self.role(next).flags |= AS_WRITTEN_EDGE;
            }
        }
    }

    fn node_roles(&mut self, node: NodeIndex) {
        let tree = self.tree;
        let kind = tree.kind(node);
        let first = self.first(node);
        match kind {
            NodeKind::File | NodeKind::Block | NodeKind::Members | NodeKind::Annotations => {
                for child in tree.children(node) {
                    let token = self.first(child);
                    self.role(token).flags |= UNIT;
                }
            }
            NodeKind::Switch => {
                for child in tree.children(node).skip(1) {
                    let token = self.first(child);
                    self.role(token).flags |= UNIT;
                }
            }
            NodeKind::Annotated => {
                if let Some(item) = tree.slot(node, 1) {
                    let token = self.first(item);
                    self.role(token).flags |= UNIT;
                }
            }
            NodeKind::ArgumentList
            | NodeKind::ParameterList
            | NodeKind::CaptureList
            | NodeKind::ItemList
            | NodeKind::Tuple => self.list_roles(node),
            NodeKind::Chain => self.pipeline_roles(node),
            NodeKind::Operator => {
                let (left, right) = match Fixity::from_word(tree.data(node)[0]) {
                    Fixity::Infix => (Glue::Space, Glue::Space),
                    // A word operator stands apart from its operand: in `not!b` the `!` would be infix, R-257.
                    Fixity::Prefix if self.kind(first) == TokenKind::Not => (Glue::Neutral, Glue::Space),
                    Fixity::Prefix => (Glue::Neutral, Glue::Touch),
                    Fixity::Postfix => (Glue::Touch, Glue::Neutral),
                    Fixity::Nullary => (Glue::Neutral, Glue::Neutral),
                };
                let role = self.role(first);
                role.left = left;
                role.right = right;
            }
            NodeKind::Postfix => {
                if let Some(operator) = tree.slot(node, 1) {
                    let token = self.first(operator);
                    self.role(token).left = Glue::Touch;
                    self.role(token).right = Glue::Touch;
                }
            }
            NodeKind::Member | NodeKind::MemberOperator | NodeKind::Convert => {
                if let Some(object) = tree.slot(node, 0) {
                    let dot = self.after(self.last(object));
                    self.role(dot).left = Glue::Touch;
                    let next = self.after(dot);
                    // `888. 731` touching would lex as the number `888.731`, a number without a `.` taking one, R-262.
                    let fraction = tree.kind(object) == NodeKind::Number
                        && !self.text(self.first(object)).contains(&b'.')
                        && self.text(next).first().is_some_and(u8::is_ascii_digit);
                    if fraction {
                        self.role(dot).right = Glue::Neutral;
                    } else {
                        self.role(next).left = Glue::Touch;
                    }
                }
            }
            NodeKind::Literal => {
                if let Some(object) = tree.slot(node, 0) {
                    let dot = self.after(self.last(object));
                    self.role(dot).left = Glue::Touch;
                }
            }
            NodeKind::EnumLiteral => {
                let name = self.after(first);
                self.role(name).left = Glue::Touch;
            }
            NodeKind::Call | NodeKind::Index => self.opener_touch(tree.slot(node, 1)),
            NodeKind::Defer => self.opener_touch(tree.slot(node, 0)),
            NodeKind::ScopeImport => self.opener_touch(tree.slot(node, 1)),
            NodeKind::ScopeLine | NodeKind::Struct | NodeKind::Union | NodeKind::Enum | NodeKind::Distinct => {
                let parameters = if kind == NodeKind::ScopeLine { 1 } else { 0 };
                self.opener_touch(tree.slot(node, parameters));
                if let Some(limit) = tree.children(node).last().filter(|&child| tree.kind(child) == NodeKind::Limit) {
                    let token = self.first(limit);
                    self.role(token).flags |= JOIN;
                }
            }
            NodeKind::Asm => {
                self.opener_touch(tree.slot(node, 0));
                self.opener_touch(tree.slot(node, 1));
            }
            NodeKind::Function => self.function_roles(node),
            NodeKind::Requires => {
                self.role(first).flags |= JOIN;
            }
            NodeKind::Word | NodeKind::LabeledBlock => self.label_touch(tree.slot(node, 0)),
            NodeKind::Loop => self.label_touch(tree.slot(node, 0)),
            NodeKind::OperatorName => {
                for token in first + 1..=self.last(node) {
                    self.role(token).flags |= VERBATIM;
                }
            }
            _ => {}
        }
    }

    fn function_roles(&mut self, node: NodeIndex) {
        let tree = self.tree;
        let captures = tree.slot(node, 0);
        self.opener_touch(captures);
        if let Some(parameters) = tree.slot(node, 1) {
            let opener = self.first(parameters);
            self.role(opener).left = Glue::Touch;
        }
        let requires = tree.slot(node, 3);
        let limit = tree.slot(node, 4);
        for clause in [requires, limit].into_iter().flatten() {
            let token = self.first(clause);
            self.role(token).flags |= CLAUSE;
        }
        let body = tree.slot(node, 5).filter(|&body| tree.kind(body) == NodeKind::Block);
        if let Some(body) = body.filter(|_| requires.is_some() || limit.is_some()) {
            let token = self.first(body);
            self.role(token).flags |= CLAUSE;
        }
    }

    fn list_roles(&mut self, node: NodeIndex) {
        let tree = self.tree;
        let opener = self.first(node);
        let closer = self.last(node);
        let index = self.constructs.len() as u32;
        let mut count: usize = 0;
        let mut last_item = None;
        for item in tree.children(node) {
            let token = self.first(item);
            let role = self.role(token);
            role.flags |= UNIT;
            role.owner = index;
            role.place = if count == 0 { Place::AfterOpen } else { Place::AfterComma };
            count += 1;
            last_item = Some(item);
        }
        let before_close = self.before(closer);
        let trailing_comma = self.kind(before_close) == TokenKind::Comma && count > 0;
        let single_tuple = tree.kind(node) == NodeKind::Tuple && count == 1;
        // An index, stored right after its list, holds one value and no comma, R-270.
        let parent = NodeIndex(node.0 + 1);
        let is_index =
            parent.0 < tree.count() && tree.kind(parent) == NodeKind::Index && tree.slot(parent, 1) == Some(node);
        let (last_item_start, last_item_end) = match last_item {
            Some(last) => (self.first(last), self.last(last)),
            None => (closer, closer),
        };
        self.role(opener).flags |= LIST_OPENER;
        self.constructs.push(Construct {
            start: opener,
            end: closer,
            last_item_start,
            last_item_end,
            pipeline: false,
            trailing_comma: trailing_comma || single_tuple || is_index,
        });
        if trailing_comma && !single_tuple {
            self.role(before_close).flags |= TRAILING_COMMA;
        }
        let role = self.role(closer);
        role.owner = index;
        role.place = if count == 0 { Place::AfterOpen } else { Place::BeforeClose };
    }

    /// A chain holding `|>` breaks before each of them once it does not fit.
    fn pipeline_roles(&mut self, node: NodeIndex) {
        let tree = self.tree;
        let mut index = None;
        for child in tree.children(node) {
            let pipe = self.first(child);
            let infix =
                tree.kind(child) == NodeKind::Operator && Fixity::from_word(tree.data(child)[0]) == Fixity::Infix;
            if !infix || self.text(pipe) != b"|>" {
                continue;
            }
            let owner = *index.get_or_insert_with(|| {
                let end = self.last(node);
                let start = self.first(node);
                self.constructs.push(Construct {
                    start,
                    end,
                    last_item_start: end,
                    last_item_end: end,
                    pipeline: true,
                    trailing_comma: false,
                });
                self.constructs.len() as u32 - 1
            });
            let role = self.role(pipe);
            role.owner = owner;
            role.place = Place::BeforePipe;
            let next = self.after(pipe);
            let role = self.role(next);
            role.owner = owner;
            role.place = Place::AfterPipe;
        }
    }

    // The separators.

    /// Newlines in the trivia between two tokens, and whether a comment stands there.
    fn trivia(&self, previous: u32, next: u32) -> (usize, bool) {
        let mut newlines = 0;
        let mut comment = false;
        for token in previous + 1..next {
            match self.kind(token) {
                TokenKind::Whitespace => newlines += self.text(token).iter().filter(|&&byte| byte == b'\n').count(),
                kind if kind.is_trivia() => comment = true,
                _ => {}
            }
        }
        (newlines, comment)
    }

    /// The source between two tokens when it is kept as written: always inside a statement holding a syntax error, and
    /// at such a statement's edges when it holds no line break.
    #[inline]
    fn gap_as_written(&self, previous: u32, next: u32) -> Option<&'tree [u8]> {
        let flags = self.roles[next as usize].flags;
        if flags & (AS_WRITTEN | AS_WRITTEN_EDGE) == 0 {
            return None;
        }
        self.gap_as_written_copy(previous, next, flags)
    }

    #[cold]
    fn gap_as_written_copy(&self, previous: u32, next: u32, flags: u8) -> Option<&'tree [u8]> {
        if self.before(next) != previous {
            return None;
        }
        let (end, start) =
            (self.tree.tokens.range(TokenIndex(previous)).end, self.tree.tokens.range(TokenIndex(next)).start);
        let gap = self.source.get(end as usize..start as usize)?;
        let interior = flags & AS_WRITTEN_EDGE == 0;
        (interior || !gap.contains(&b'\n')).then_some(gap)
    }

    /// The separator a pair of tokens with no comment between gets, `newlines` the line breaks in the source.
    fn separator(&self, previous: u32, next: u32, newlines: usize) -> Separator {
        let role = self.roles[next as usize];
        if role.flags & (AS_WRITTEN_EDGE | VERBATIM | CLAUSE) != 0 {
            if role.flags & AS_WRITTEN_EDGE != 0 && newlines > 0 {
                return Separator::Newline(newlines);
            }
            if role.flags & VERBATIM != 0 {
                return if previous + 1 < next { Separator::Space } else { Separator::None };
            }
            if role.flags & CLAUSE != 0 {
                return Separator::Newline(newlines.max(1));
            }
        }
        if role.owner != NO_OWNER {
            let broken = self.modes[role.owner as usize] == Mode::Broken;
            return match role.place {
                Place::AfterOpen | Place::BeforeClose if broken && self.partners[previous as usize] != next => {
                    Separator::Newline(newlines.max(1))
                }
                Place::AfterComma | Place::BeforePipe if broken => Separator::Newline(newlines.max(1)),
                Place::AfterComma | Place::BeforePipe | Place::AfterPipe => Separator::Space,
                _ => self.glue(previous, next),
            };
        }
        if role.flags & JOIN != 0 {
            return Separator::Space;
        }
        if newlines > 0 {
            return Separator::Newline(newlines);
        }
        self.glue(previous, next)
    }

    fn glue(&self, previous: u32, next: u32) -> Separator {
        if self.partners[previous as usize] == next {
            return Separator::None;
        }
        let touch = self.roles[previous as usize].right == Glue::Touch || self.roles[next as usize].left == Glue::Touch;
        if !touch {
            return Separator::Space;
        }
        let spaced = previous + 1 < next;
        let (Some(&last), Some(&first)) = (self.text(previous).last(), self.text(next).first()) else {
            return Separator::None;
        };
        if spaced && texts_join(last, first) { Separator::Space } else { Separator::None }
    }

    /// The token is a trailing comma the list's mode drops.
    fn comma_dropped(&self, token: u32) -> bool {
        if self.roles[token as usize].flags & (TRAILING_COMMA | AS_WRITTEN) != TRAILING_COMMA {
            return false;
        }
        let closer = self.after(token);
        let owner = self.roles[closer as usize].owner;
        owner == NO_OWNER || self.modes[owner as usize] != Mode::Broken
    }

    // Measuring.

    /// The width from `from` to `to` on one line, `None` when a line break is forced between them; past `WIDTH_MAX`
    /// it stops, so a construct is measured in time bounded by a line's width, not by its length.
    fn measure(&self, from: u32, to: u32) -> Option<usize> {
        let mut width = 0;
        let mut previous: Option<u32> = None;
        let mut token = from;
        while token <= to && self.kind(token) != TokenKind::Eof && width <= WIDTH_MAX {
            if self.kind(token).is_trivia() || (previous.is_some() && self.comma_dropped(token)) {
                token += 1;
                continue;
            }
            if let Some(previous) = previous {
                width += self.flat_separator(previous, token)?;
            }
            let text = self.text(token);
            if text.contains(&b'\n') {
                return None;
            }
            width += text_width(text);
            previous = Some(token);
            token += 1;
        }
        Some(width)
    }

    /// The width of the separator on one line, `None` where a line break is forced: a comment, a kept line break, a
    /// clause, or a position of a construct already broken.
    fn flat_separator(&self, previous: u32, next: u32) -> Option<usize> {
        if let Some(gap) = self.gap_as_written(previous, next) {
            return (!gap.contains(&b'\n')).then(|| text_width(gap));
        }
        let (newlines, comment) = self.trivia(previous, next);
        if comment {
            return None;
        }
        let role = self.roles[next as usize];
        let decided = role.owner != NO_OWNER && self.modes[role.owner as usize] != Mode::Undecided;
        let separator = if role.owner != NO_OWNER && !decided {
            match role.place {
                Place::AfterOpen | Place::BeforeClose => self.glue(previous, next),
                _ => Separator::Space,
            }
        } else {
            self.separator(previous, next, newlines)
        };
        match separator {
            Separator::Newline(_) => None,
            Separator::Space => Some(1),
            Separator::None => Some(0),
        }
    }

    /// The width of what follows `end` on its line, up to the first place a line may break: a forced break, the
    /// opener of a list, or a `|>` of a pipeline not yet laid out; past `WIDTH_MAX` it stops.
    fn suffix_width(&self, end: u32) -> usize {
        let mut width = 0;
        let mut previous = end;
        let mut token = self.after(end);
        while self.kind(token) != TokenKind::Eof && width <= WIDTH_MAX {
            if self.comma_dropped(token) {
                token = self.after(token);
                continue;
            }
            let role = self.roles[token as usize];
            let open = role.owner != NO_OWNER && self.modes[role.owner as usize] == Mode::Undecided;
            if open && role.place == Place::BeforePipe {
                break;
            }
            match self.flat_separator(previous, token) {
                Some(gap) => width += gap,
                None => return width + usize::from(self.comma_inserted_before(token)),
            }
            let text = self.text(token);
            if let Some(line_end) = text.iter().position(|&byte| byte == b'\n') {
                return width + text_width(&text[..line_end]);
            }
            width += text_width(text);
            if role.flags & LIST_OPENER != 0 {
                break;
            }
            previous = token;
            token = self.after(token);
        }
        width
    }

    /// A broken list closes at `token` and gets a trailing comma its source lacks, after its last item.
    fn comma_inserted_before(&self, token: u32) -> bool {
        let role = self.roles[token as usize];
        if role.owner == NO_OWNER || role.place != Place::BeforeClose {
            return false;
        }
        let construct = &self.constructs[role.owner as usize];
        self.modes[role.owner as usize] == Mode::Broken && !construct.trailing_comma && !construct.pipeline
    }

    /// A list or pipeline stays on one line when it and the rest of its line fit, and else breaks, R-004; a comment
    /// or blank line between its items breaks it.
    fn decide(&mut self, index: u32) {
        let construct = self.constructs[index as usize];
        let fits = |width: usize| self.column + width + self.suffix_width(construct.end) <= WIDTH_MAX;
        let flat = self.measure(construct.start, construct.end).is_some_and(fits) && !self.construct_breaks(index);
        self.modes[index as usize] = if flat { Mode::Flat } else { Mode::Broken };
        if !construct.pipeline {
            self.lists.push(index);
        }
    }

    /// A comment at one of the construct's own separators or before a list's `,`, or a blank line where a broken
    /// construct keeps it: after its opener or a `,`, before its closer or a `|>`. After a `|>` and before a `,` the
    /// layout fixes the line, so a blank line there is dropped and breaks nothing.
    fn construct_breaks(&self, index: u32) -> bool {
        let construct = self.constructs[index as usize];
        let mut token = construct.start;
        while token < construct.end {
            let next = self.after(token);
            let role = self.roles[next as usize];
            if role.owner == index {
                let (newlines, comment) = self.trivia(token, next);
                if comment || (newlines > 1 && role.place != Place::AfterPipe) {
                    return true;
                }
                if self.kind(token) == TokenKind::Comma && self.trivia(self.before(token), token).1 {
                    return true;
                }
            }
            token = next;
        }
        false
    }

    // Emission.

    /// Lays the file out; the blank lines it starts and ends with stay as written, R-004, and a file with content ends
    /// in a line break.
    fn run(mut self) -> Vec<u8> {
        let count = self.tree.tokens.count();
        let leading = (0..count).take_while(|&token| self.kind(token) == TokenKind::Whitespace);
        let leading_newlines: usize = leading.map(|token| self.newlines(token)).sum();
        self.output.resize(leading_newlines, b'\n');
        self.content_start = self.output.len();
        let mut previous: Option<u32> = None;
        let mut trailing_newlines = 0;
        let mut token = 0;
        while token < count {
            let kind = self.kind(token);
            if kind.is_trivia() {
                token += 1;
                continue;
            }
            if kind == TokenKind::Eof {
                if let Some(gap) = previous.and_then(|previous| self.end_as_written(previous, token)) {
                    self.output.extend_from_slice(gap);
                    return self.output;
                }
                trailing_newlines = self.comments_emit(previous, token);
                break;
            }
            if previous.is_some() && self.comma_dropped(token) {
                token += 1;
                continue;
            }
            self.separator_emit(previous, token);
            while let Some(&index) = self.order.get(self.next_construct) {
                if self.constructs[index as usize].start != token {
                    break;
                }
                self.next_construct += 1;
                if self.roles[token as usize].flags & AS_WRITTEN == 0 {
                    self.decide(index);
                }
            }
            self.token_emit(token);
            previous = Some(token);
            token += 1;
        }
        if !self.content_empty() {
            let length = self.output.len() + trailing_newlines.max(1);
            self.output.resize(length, b'\n');
        }
        self.output
    }

    /// The file's end after a statement kept as written, up to `Eof`, when no comment stands there: as written, so a
    /// token running to the end, an unterminated string, gains no line break.
    fn end_as_written(&self, previous: u32, eof: u32) -> Option<&'tree [u8]> {
        if self.roles[previous as usize].flags & AS_WRITTEN == 0
            || (previous + 1..eof).any(|token| is_comment(self.kind(token)))
        {
            return None;
        }
        self.source.get(self.tree.tokens.range(TokenIndex(previous)).end as usize..)
    }

    /// Nothing but the file's leading blank lines is written yet.
    fn content_empty(&self) -> bool {
        self.output.len() == self.content_start
    }

    fn newlines(&self, token: u32) -> usize {
        self.text(token).iter().filter(|&&byte| byte == b'\n').count()
    }

    fn token_emit(&mut self, token: u32) {
        if let Some(top) = self.brackets.last_mut().filter(|top| !top.content_started && top.closer != token) {
            top.content_started = true;
        }
        let text = self.text(token);
        let as_written = self.roles[token as usize].flags & AS_WRITTEN != 0;
        if self.kind(token) == TokenKind::Number && !as_written {
            self.output.extend(number_canonical(text));
        } else {
            self.output.extend_from_slice(text);
        }
        match text.iter().rposition(|&byte| byte == b'\n') {
            Some(line_end) => self.column = text_width(&text[line_end + 1..]),
            None => self.column += text_width(text),
        }
        match self.kind(token) {
            TokenKind::ParenOpen | TokenKind::BracketOpen | TokenKind::BraceOpen => self.brackets.push(Bracket {
                closer: self.partners[token as usize],
                line_level: self.line_level,
                frame: false,
                content_started: false,
            }),
            TokenKind::ParenClose | TokenKind::BracketClose | TokenKind::BraceClose => {
                if self.brackets.last().is_some_and(|top| top.closer == token) {
                    self.brackets.pop();
                }
                if self.lists.last().is_some_and(|&list| self.constructs[list as usize].end == token) {
                    self.lists.pop();
                }
            }
            _ => {}
        }
        if let Some(&list) = self.lists.last() {
            let construct = self.constructs[list as usize];
            let broken = self.modes[list as usize] == Mode::Broken;
            if broken
                && !as_written
                && !construct.trailing_comma
                && construct.last_item_end == token
                && construct.last_item_start != construct.end
            {
                self.output.push(b',');
                self.column += 1;
            }
        }
    }

    /// The comments and line breaks between two tokens, then the separator.
    fn separator_emit(&mut self, previous: Option<u32>, next: u32) {
        if let Some(gap) = previous.and_then(|previous| self.gap_as_written(previous, next)) {
            self.output.extend_from_slice(gap);
            match gap.iter().rposition(|&byte| byte == b'\n') {
                Some(line_end) => self.column = text_width(&gap[line_end + 1..]),
                None => self.column += text_width(gap),
            }
            return;
        }
        let from = previous.map_or(0, |token| token + 1);
        let has_comment = (from..next).any(|token| is_comment(self.kind(token)));
        if has_comment || previous.is_none() {
            let newlines = self.comments_emit(previous, next);
            if previous.is_some() || !self.content_empty() {
                self.newline_emit(newlines.max(1), Some(next));
            }
            return;
        }
        let Some(previous) = previous else { return };
        let (newlines, _) = self.trivia(previous, next);
        match self.separator(previous, next, newlines) {
            Separator::None => {}
            Separator::Space => {
                self.output.push(b' ');
                self.column += 1;
            }
            Separator::Newline(count) => self.newline_emit(count, Some(next)),
        }
    }

    /// Emits the comments between `previous` and `next`, one on the line of `previous` with its spacing as written,
    /// the others on lines of their own with the blank lines between as written; returns the line breaks after the
    /// last comment.
    fn comments_emit(&mut self, previous: Option<u32>, next: u32) -> usize {
        let from = previous.map_or(0, |token| token + 1);
        let mut newlines = 0;
        let mut spaces: &[u8] = &[];
        let mut seen_any = previous.is_some();
        for token in from..next {
            let text = self.text(token);
            if !self.kind(token).is_trivia() {
                continue;
            }
            if self.kind(token) == TokenKind::Whitespace {
                newlines += text.iter().filter(|&&byte| byte == b'\n').count();
                spaces = text;
                continue;
            }
            let comment = comment_trimmed(text);
            if newlines == 0 && seen_any && !self.content_empty() {
                let gap_start = self.output.len();
                self.output.extend(spaces.iter().copied().filter(|&byte| byte == b' ' || byte == b'\t'));
                if self.output.len() == gap_start {
                    self.output.push(b' ');
                }
                self.column += self.output.len() - gap_start;
            } else if !self.content_empty() {
                self.newline_emit(newlines.max(1), None);
            }
            self.output.extend_from_slice(comment);
            self.column += text_width(comment);
            newlines = 0;
            spaces = &[];
            seen_any = true;
        }
        newlines
    }

    /// Line breaks, then the indentation of the line `token` starts, a comment's when `None`.
    fn newline_emit(&mut self, count: usize, token: Option<u32>) {
        if let Some(top) = self.brackets.last_mut().filter(|top| !top.content_started) {
            top.frame = true;
            top.content_started = true;
        }
        let level = self.level(token);
        for _ in 0..count {
            self.output.push(b'\n');
        }
        for _ in 0..level * INDENT_WIDTH {
            self.output.push(b' ');
        }
        self.column = level * INDENT_WIDTH;
        self.line_level = level;
    }

    /// A closer at a line's start stands at its opener's line's level; a statement, item, clause or comment at the
    /// level of the innermost frame; any other line continues one level deeper.
    fn level(&self, token: Option<u32>) -> usize {
        if let Some(top) = self.brackets.last().filter(|top| token == Some(top.closer)) {
            return top.line_level;
        }
        let base = self.brackets.iter().rev().find(|bracket| bracket.frame).map_or(0, |bracket| bracket.line_level + 1);
        match token {
            Some(token) if self.roles[token as usize].flags & (UNIT | CLAUSE) == 0 => base + 1,
            _ => base,
        }
    }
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

/// Two tokens' edge characters that would lex as one token if touching: two name characters, two symbol characters,
/// `//`, or a name before a `"`.
fn texts_join(last: u8, first: u8) -> bool {
    let name = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    (name(last) && (name(first) || first == b'"')) || (symbol_edge(last) && symbol_edge(first))
}

/// A byte a symbol run may hold or join: R-257's symbol characters, `.` and `:`.
fn symbol_edge(byte: u8) -> bool {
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
            "scope main;\nconst f := fn() {\nif a {\nswitch b {\ncase _ { go(); }\n}\n} else {\nstop();\n}\n};\n";
        assert_eq!(
            stable(source),
            "scope main;\nconst f := fn() {\n    if a {\n        switch b {\n            case _ { go(); }\n        }\n    } else {\n        stop();\n    }\n};\n"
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
