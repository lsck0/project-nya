//! The precedence stage, R-269: `file_precedence` reads a file's group literals and operator heads out of its
//! declarations' copies, `precedence_table` joins every file's into one graph of groups and one group per symbol, and
//! `expression_fold` folds each flat chain of a declaration into a tree by them. Syntax alone, before any name
//! resolves, any type is read or any template expands: a missing import or an import cycle leaves the fold whole.
//!
//! The fold is precedence climbing with an explicit stack over a partial order, one comparison per operator pushed
//! and one per operator popped, so a chain of any length folds in linear time and without recursion. A tree is
//! `FoldNode`s in post-order beside the syntax tree, whose nodes stay as they were parsed. A chain that does not fold
//! gives one diagnostic, or none where a file or an import that failed already gave its own, R-380, and no root.
//!
//! Every position here is in the declaration's copy, R-381; `Database::file_fold_diagnostics` moves them to the file.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use harness::log::Level;

use crate::check::{self, Db};
use crate::database::{
    self as queries, Declaration, DeclarationEntry, DeclarationKind, DeclarationSyntax, Program, ScopeTarget,
    SourceFile,
};
use crate::diagnostic::{Applicability, Code, Diagnostic, FileId, Span};
use crate::lang;
use crate::syntax::{Fixity, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind};

/// The import and the name that make a call a group literal, `meta.precedence_groups(.{ ... })`.
const META_PATH: &str = "std/meta";
const GROUPS_FUNCTION: &str = "precedence_groups";
const GROUP_MARK: &str = "precedence";

/// `=` and R-116's compound assignments, which fold in a built-in group looser than every other, R-269.
const ASSIGNMENTS: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];
/// The prefixes the language itself reads, never declared, R-192.
const BUILT_IN_PREFIXES: &[&str] = &["&", "*"];

// ------------------------------------------------------------------------------------------------ what a file declares

/// A range of a text, `[start, end)`; empty for none.
type TextRange = [u32; 2];

/// How a group folds two of its operators beside each other, R-269: from the left, from the right, or not at all.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Associativity {
    Left,
    Right,
    None,
}

/// Bytes of a declaration's copy.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    pub declaration: Declaration,
    pub span: TextRange,
}
const _: () = assert!(size_of::<Place>() == 12);

/// A group as a mark or a relation names it, `.add` or `ops.combine`, its texts in `FilePrecedence::text`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct GroupName {
    qualifier: TextRange,
    name: TextRange,
    place: Place,
}
const _: () = assert!(size_of::<GroupName>() == 28);

/// An entry of a group literal, `.name = .{ ... }`, at its key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct GroupEntry {
    name: TextRange,
    place: Place,
    associativity: Associativity,
    public: bool,
    /// A part of the entry did not read, which its one diagnostic says.
    unread: bool,
}
const _: () = assert!(size_of::<GroupEntry>() == 24);

/// A group an entry names in `higher_than` or, when not `higher`, in `lower_than`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct RelationEntry {
    /// The entry's index in `FilePrecedence::groups`.
    group: u32,
    higher: bool,
    target: GroupName,
}
const _: () = assert!(size_of::<RelationEntry>() == 36);

/// What an operator declaration says of its group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HeadGroup {
    Unmarked,
    /// A `@precedence` naming no group, which the checker reports at the mark.
    Malformed,
    Named(GroupName),
}

/// An operator declaration of one symbol, `(_ + _)`, `(not _)` or `(_ ..)`, at its `const`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct OperatorHead {
    symbol: TextRange,
    fixity: Fixity,
    group: HeadGroup,
    place: Place,
}
const _: () = assert!(size_of::<OperatorHead>() == 56);

/// `const name := scope "path";`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ImportBinding {
    name: TextRange,
    path: TextRange,
}
const _: () = assert!(size_of::<ImportBinding>() == 16);

/// An error in a group literal or an operator's head.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Problem {
    pub place: Place,
    pub label: &'static str,
    pub message: String,
    /// The other declaration the error is about.
    pub other: Option<Place>,
}
const _: () = assert!(size_of::<Problem>() == 72);

/// What a file declares of precedence, position-free, so a body edit leaves it equal and the table unread.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FilePrecedence {
    /// The file did not read or parse; it declares nothing here and what it would declare is not missed aloud, R-380.
    broken: bool,
    /// An entry or a whole literal did not read as far as its name, so a group missing here may be the one it declares.
    partial: bool,
    /// A declaration binds the names of a pattern over a value, which P6 reads, so one declared nowhere else may be one
    /// of them.
    patterns: bool,
    /// The names scope patterns bind, R-142, whose scopes the table follows at P6 with every other pattern's.
    pattern_names: Vec<TextRange>,
    /// The import whose `precedence_groups` a literal calls that is not `std/meta`'s, by its index: where the program
    /// does not hold it, it may be a misspelt one, and the file is partial.
    literal_import: Option<u32>,
    /// The stated name of its scope.
    scope: TextRange,
    imports: Vec<ImportBinding>,
    groups: Vec<GroupEntry>,
    relations: Vec<RelationEntry>,
    heads: Vec<OperatorHead>,
    problems: Vec<Problem>,
    text: String,
}

/// A copy's tree with its source.
#[derive(Clone, Copy)]
struct View<'syntax> {
    tree: &'syntax SyntaxTree,
    source: &'syntax [u8],
}

impl<'syntax> View<'syntax> {
    fn new(syntax: &'syntax DeclarationSyntax) -> Self {
        Self { tree: &syntax.tree, source: &syntax.source }
    }

    fn token(&self, token: TokenIndex) -> &'syntax str {
        std::str::from_utf8(self.tree.tokens.text(token, self.source)).unwrap_or_default()
    }

    /// The node's first token's text.
    fn first(&self, node: NodeIndex) -> &'syntax str {
        self.token(self.tree.main_token(node))
    }

    /// The node's last token's text, a member's or an enum literal's name.
    fn last(&self, node: NodeIndex) -> &'syntax str {
        self.token(self.tree.last_token(node))
    }

    fn text(&self, range: Range<u32>) -> &'syntax str {
        let bytes = self.source.get(range.start as usize..range.end as usize).unwrap_or_default();
        std::str::from_utf8(bytes).unwrap_or_default()
    }

    fn span(&self, node: NodeIndex) -> TextRange {
        let range = self.tree.byte_range(node);
        [range.start, range.end]
    }

    /// The operand of the first `@precedence` before the declaration: its one argument, or `None` for another shape.
    fn group_mark(&self) -> Option<Option<NodeIndex>> {
        let tree = self.tree;
        let annotations = Some(SyntaxTree::ROOT)
            .filter(|&root| tree.kind(root) == NodeKind::Annotated)
            .and_then(|root| tree.slot(root, 0))?;
        let marks = tree.children(annotations).filter(|&node| tree.kind(node) == NodeKind::Mark);
        let operand = marks.filter_map(|mark| tree.slot(mark, 0)).find(|&operand| self.first(operand) == GROUP_MARK)?;
        let arguments = tree.slot(operand, 1).filter(|_| tree.kind(operand) == NodeKind::Call);
        let mut arguments = arguments.into_iter().flat_map(|list| tree.children(list));
        Some(arguments.next().filter(|_| arguments.next().is_none()))
    }

    /// The one symbol and fixity an operator's name declares; `None` for a form, an index or a nullary operator, which
    /// no chain holds between or beside operands.
    fn operator_symbol(&self, name: NodeIndex) -> Option<(&'syntax str, Fixity)> {
        let tokens = &self.tree.tokens;
        let inner = self.tree.main_token(name).0 + 1..self.tree.last_token(name).0;
        let mut texts = inner
            .map(TokenIndex)
            .filter(|&token| !tokens.kind(token).is_trivia())
            .map(|token| (tokens.kind(token), self.token(token)));
        let symbol = |(kind, text): (TokenKind, &'syntax str)| {
            matches!(
                kind,
                TokenKind::Symbol | TokenKind::And | TokenKind::Or | TokenKind::Not | TokenKind::In | TokenKind::Is
            )
            .then_some(text)
        };
        match [texts.next(), texts.next(), texts.next(), texts.next()] {
            [Some((_, "_")), Some(operator), Some((_, "_")), None] => Some((symbol(operator)?, Fixity::Infix)),
            [Some((_, "_")), Some(operator), None, _] => Some((symbol(operator)?, Fixity::Postfix)),
            [Some(operator), Some((_, "_")), None, _] => Some((symbol(operator)?, Fixity::Prefix)),
            _ => None,
        }
    }

    /// The key and the value of `key = value`; `Err` at an item of another shape.
    fn pair(&self, item: NodeIndex) -> Result<(NodeIndex, NodeIndex), NodeIndex> {
        let mut children = self.tree.children(item);
        match (children.next(), children.next(), children.next(), children.next()) {
            (Some(key), Some(operator), Some(value), None)
                if self.tree.kind(item) == NodeKind::Chain && self.first(operator) == "=" =>
            {
                Ok((key, value))
            }
            _ => Err(item),
        }
    }

    /// The items of `.{ ... }`; `Err` at a node that is no such literal.
    fn items(&self, literal: NodeIndex) -> Result<Vec<NodeIndex>, NodeIndex> {
        if self.tree.kind(literal) != NodeKind::Literal || self.tree.slot(literal, 0).is_some() {
            return Err(literal);
        }
        Ok(self.tree.slot(literal, 1).map(|list| self.tree.children(list).collect()).unwrap_or_default())
    }
}

impl FilePrecedence {
    fn text_of(&self, range: TextRange) -> &str {
        &self.text[range[0] as usize..range[1] as usize]
    }

    /// `.name` or `scope.name`; `None` for another shape.
    fn group_name(&mut self, view: &View<'_>, declaration: Declaration, node: NodeIndex) -> Option<GroupName> {
        let qualifier = match view.tree.kind(node) {
            NodeKind::EnumLiteral => "",
            NodeKind::Member => {
                let object =
                    view.tree.slot(node, 0).filter(|&object| view.tree.kind(object) == NodeKind::Identifier)?;
                view.first(object)
            }
            _ => return None,
        };
        Some(GroupName {
            qualifier: text_push(&mut self.text, qualifier),
            name: text_push(&mut self.text, view.last(node)),
            place: Place { declaration, span: view.span(node) },
        })
    }

    /// Ends the run at a name that a pattern binds, or may bind where nothing else declares it.
    fn pattern_refuse(&self, name: &str, declared: bool) {
        let mut bound = self.pattern_names.iter();
        if self.patterns && !declared || bound.any(|&bound| self.text_of(bound) == name) {
            harness::not_supported("P6");
        }
    }

    fn head_read(&mut self, view: &View<'_>, declaration: Declaration, node: NodeIndex) {
        let name = view.tree.slot(node, 0).and_then(|name| match view.tree.kind(name) {
            NodeKind::MemberOperator => view.tree.slot(name, 1),
            NodeKind::OperatorName => Some(name),
            _ => {
                self.patterns = true;
                None
            }
        });
        let Some((symbol, fixity)) = name.and_then(|name| view.operator_symbol(name)) else { return };
        let group = match view.group_mark() {
            None => HeadGroup::Unmarked,
            Some(argument) => argument
                .and_then(|argument| self.group_name(view, declaration, argument))
                .map_or(HeadGroup::Malformed, HeadGroup::Named),
        };
        let first = view.tree.tokens.range(view.tree.main_token(node));
        let head = OperatorHead {
            symbol: text_push(&mut self.text, symbol),
            fixity,
            group,
            place: Place { declaration, span: [first.start, first.end] },
        };
        self.heads.push(head);
    }

    /// The groups of a constant whose value is `meta.precedence_groups(.{ ... })`, `meta` binding `std/meta`. A name
    /// the file does not declare, `declares`, has its own diagnostic and hides the groups, R-380, unless a pattern may
    /// bind it.
    fn groups_read(
        &mut self,
        view: &View<'_>,
        declaration: Declaration,
        node: NodeIndex,
        public: bool,
        declares: impl Fn(&str) -> bool,
    ) {
        let tree = view.tree;
        let Some(call) = tree.slot(node, 2).filter(|&value| tree.kind(value) == NodeKind::Call) else { return };
        let Some(callee) = tree.slot(call, 0).filter(|&callee| view.last(callee) == GROUPS_FUNCTION) else { return };
        let scope = match tree.kind(callee) {
            NodeKind::Identifier => callee,
            NodeKind::Member => match tree.slot(callee, 0) {
                Some(object) if tree.kind(object) == NodeKind::Identifier => object,
                _ => return,
            },
            _ => return,
        };
        let name = view.first(scope);
        let import = self.imports.iter().position(|import| self.text_of(import.name) == name);
        let Some(import) = import.filter(|_| scope != callee) else {
            self.pattern_refuse(name, declares(name));
            self.partial |= !declares(name);
            return;
        };
        if self.text_of(self.imports[import].path) != META_PATH {
            self.literal_import = Some(import as u32);
            return;
        }
        let arguments: Vec<NodeIndex> = tree.slot(call, 1).into_iter().flat_map(|list| tree.children(list)).collect();
        match arguments.as_slice() {
            [literal] => self.literal_read(view, declaration, *literal, public),
            _ => self.unread(view, declaration, call, true),
        }
    }

    /// Reports a node that is not of a group literal's shape; `nameless` when it may hide a group's name.
    fn unread(&mut self, view: &View<'_>, declaration: Declaration, node: NodeIndex, nameless: bool) {
        let message = "a group literal is read without running code: `.{ .name = .{ higher_than = .{ .group }, \
                       lower_than = .{ .group }, associativity = .none } }`";
        self.problems.push(Problem {
            place: Place { declaration, span: view.span(node) },
            label: "not read",
            message: message.to_owned(),
            other: None,
        });
        self.partial |= nameless;
    }

    /// Reads the literal's entries, one diagnostic for each that is not of its shape.
    fn literal_read(&mut self, view: &View<'_>, declaration: Declaration, literal: NodeIndex, public: bool) {
        let items = match view.items(literal) {
            Ok(items) => items,
            Err(node) => return self.unread(view, declaration, node, true),
        };
        for item in items {
            let (key, value) = match view.pair(item) {
                Ok((key, value)) if view.tree.kind(key) == NodeKind::EnumLiteral => (key, value),
                Ok((node, _)) | Err(node) => {
                    self.unread(view, declaration, node, true);
                    continue;
                }
            };
            let group = self.groups.len();
            let name = text_push(&mut self.text, view.last(key));
            let place = Place { declaration, span: view.span(key) };
            self.groups.push(GroupEntry { name, place, associativity: Associativity::Left, public, unread: false });
            if let Err(node) = self.entry_read(view, declaration, group, value) {
                self.groups[group].unread = true;
                self.unread(view, declaration, node, false);
            }
        }
    }

    /// Reads one entry's fields; `Err` at the first node that is not of its shape, the fields before it kept.
    fn entry_read(
        &mut self,
        view: &View<'_>,
        declaration: Declaration,
        group: usize,
        entry: NodeIndex,
    ) -> Result<(), NodeIndex> {
        for item in view.items(entry)? {
            let (field, value) = view.pair(item)?;
            let higher = match view.first(field) {
                "higher_than" => true,
                "lower_than" => false,
                "associativity" if view.tree.kind(value) == NodeKind::EnumLiteral => {
                    self.groups[group].associativity = match view.last(value) {
                        "left" => Associativity::Left,
                        "right" => Associativity::Right,
                        "none" => Associativity::None,
                        _ => return Err(value),
                    };
                    continue;
                }
                "associativity" => return Err(value),
                _ => return Err(field),
            };
            for node in view.items(value)? {
                let target = self.group_name(view, declaration, node).ok_or(node)?;
                self.relations.push(RelationEntry { group: group as u32, higher, target });
            }
        }
        Ok(())
    }
}

fn text_push(text: &mut String, pushed: &str) -> TextRange {
    let start = text.len() as u32;
    text.push_str(pushed);
    [start, text.len() as u32]
}

/// `file_precedence`'s body.
pub(crate) fn file_precedence_build(db: Db<'_>, file: SourceFile) -> FilePrecedence {
    let mut read = FilePrecedence { broken: check::file_broken(db, file), ..FilePrecedence::default() };
    let summary = queries::file_summary(db, file);
    read.scope = text_push(&mut read.text, summary.scope_name());
    if read.broken {
        return read;
    }
    let copies = |kinds: &'static [DeclarationKind], operators: bool| {
        summary
            .entries
            .iter()
            .zip(&summary.declarations)
            .filter(move |(entry, _)| kinds.contains(&entry.kind) && (entry.name[0] == entry.name[1]) == operators)
            .filter_map(move |(entry, &declaration)| {
                let syntax = queries::signature_syntax(db, declaration)?;
                let root = SyntaxTree::ROOT;
                let node = match syntax.tree.kind(root) {
                    NodeKind::Annotated => syntax.tree.slot(root, 1)?,
                    _ => root,
                };
                Some((entry, declaration, syntax, node))
            })
    };
    for (entry, _, syntax, node) in copies(&[DeclarationKind::Import], false) {
        let view = View::new(&syntax);
        let path = view.tree.slot(node, 2).and_then(|import| view.tree.slot(import, 0));
        let path = path.map(|path| lang::string_text(view.first(path).as_bytes()).unwrap_or_default());
        let name = text_push(&mut read.text, summary.text_of(entry.name));
        let path = text_push(&mut read.text, &path.unwrap_or_default());
        read.imports.push(ImportBinding { name, path });
    }
    for (entry, _, syntax, node) in copies(&[DeclarationKind::Alias], false) {
        if syntax.tree.slot(node, 0).is_some_and(|name| syntax.tree.kind(name) != NodeKind::Identifier) {
            let name = text_push(&mut read.text, summary.text_of(entry.name));
            read.pattern_names.push(name);
        }
    }
    // An operator's name and mark say how it folds; whether its value is a function, `(_ <+> _) := join`, is typed.
    for (_, declaration, syntax, node) in copies(&[DeclarationKind::Function, DeclarationKind::Constant], true) {
        read.head_read(&View::new(&syntax), declaration, node);
    }
    let pattern = |entry: &DeclarationEntry| entry.kind == DeclarationKind::Import && entry.name[0] == entry.name[1];
    read.patterns |= summary.entries.iter().any(pattern);
    for (entry, declaration, syntax, node) in copies(&[DeclarationKind::Constant], false) {
        let declares = |name: &str| summary.entries.iter().any(|entry| summary.text_of(entry.name) == name);
        read.groups_read(&View::new(&syntax), declaration, node, entry.public, declares);
    }
    read
}

// ---------------------------------------------------------------------------------------------------------- the table

/// A group of the program: one of the four below, or a declared one, by its place in `PrecedenceTable::groups` after
/// them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GroupId(u32);

impl GroupId {
    /// The group of an operator that joined none: tighter than every group, R-269.
    const TIGHTEST: Self = Self(0);
    /// `=` and the compound assignments: looser than every group.
    const ASSIGNMENT: Self = Self(1);
    /// A group a failed file, import, literal or mark hides: no comparison with it says anything.
    const UNKNOWN: Self = Self(2);
    /// An infix operator no scope declares, an error where a chain holds it.
    const UNDECLARED: Self = Self(3);
    const DECLARED_START: usize = 4;

    fn declared(index: usize) -> Self {
        Self((index + Self::DECLARED_START) as u32)
    }

    /// The index in `PrecedenceTable::groups`, `None` for the four built in.
    fn index(self) -> Option<usize> {
        (self.0 as usize).checked_sub(Self::DECLARED_START)
    }
}
const _: () = assert!(size_of::<GroupId>() == 4);

/// A declared group, its name and its scope's stated name in `PrecedenceTable::text`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Group {
    name: TextRange,
    scope: TextRange,
}
const _: () = assert!(size_of::<Group>() == 16);

/// How a group stands to the group of an operator after it.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    Tighter,
    Looser,
    /// One group, folding from the left.
    SameLeft,
    /// One group, folding from the right.
    SameRight,
    /// One group, not chaining.
    SameNone,
    /// No path between them.
    Unrelated,
    Unknown,
}
const _: () = assert!(size_of::<Order>() == 1);

/// A symbol in one fixity and its group: the symbol's bytes from the lowest, then the fixity's word plus one, so no
/// key is 0, an empty slot's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct SymbolSlot {
    key: u64,
    group: GroupId,
}
const _: () = assert!(size_of::<SymbolSlot>() == 16);

/// A symbol longer than a key holds, its text in `PrecedenceTable::text`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct LongSymbol {
    symbol: TextRange,
    fixity: Fixity,
    group: GroupId,
}
const _: () = assert!(size_of::<LongSymbol>() == 16);

const SYMBOL_KEY_BYTES: usize = 7;
const SYMBOL_KEY_BITS: u32 = 8 * SYMBOL_KEY_BYTES as u32;
/// The odd 64-bit integer nearest 2^64 over the golden ratio, which spreads a key into the product's high bits.
const SYMBOL_HASH_FACTOR: u64 = 0x9E37_79B9_7F4A_7C15;

/// The key of the symbol at `range` of `source`, `None` for one of more than `SYMBOL_KEY_BYTES` bytes.
fn symbol_key(source: &[u8], range: Range<usize>, fixity: Fixity) -> Option<u64> {
    let length = range.end - range.start;
    if length > SYMBOL_KEY_BYTES {
        return None;
    }
    let bytes = match source.get(range.start..).and_then(|rest| rest.first_chunk::<8>()) {
        Some(chunk) => u64::from_le_bytes(*chunk) & ((1 << (8 * length)) - 1),
        None => source.get(range)?.iter().rev().fold(0, |key, &byte| key << 8 | u64::from(byte)),
    };
    Some(bytes | (fixity as u64 + 1) << SYMBOL_KEY_BITS)
}

/// The groups of the program, how each stands to each, and every operator symbol's group.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PrecedenceTable {
    groups: Vec<Group>,
    /// A row per `GroupId` of the left operator, a column per one of the right.
    orders: Vec<Order>,
    order_width: usize,
    /// Open addressing over a power of two of slots, at most a quarter of them used.
    symbols: Vec<SymbolSlot>,
    symbols_long: Vec<LongSymbol>,
    /// A file or an import failed, so a symbol nothing declares may be one it would have, R-380.
    incomplete: bool,
    text: String,
    problems: Vec<Problem>,
}

/// The transitive closure of a relation over `count` groups, one bit per pair, a row per group.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct Reach {
    count: usize,
    rows: Vec<u64>,
}

impl Reach {
    fn new(count: usize) -> Self {
        Self { count, rows: vec![0; count * count.div_ceil(64)] }
    }

    fn row(&self, from: usize) -> Range<usize> {
        let words = self.count.div_ceil(64);
        from * words..(from + 1) * words
    }

    fn has(&self, from: usize, to: usize) -> bool {
        self.rows[self.row(from).start + to / 64] >> (to % 64) & 1 == 1
    }

    /// Adds `from` over `to`, and with it whatever reaches `from` over whatever `to` reaches.
    fn add(&mut self, from: usize, to: usize) {
        let mut below = self.rows[self.row(to)].to_vec();
        below[to / 64] |= 1 << (to % 64);
        for above in 0..self.count {
            if above == from || self.has(above, from) {
                let row = self.row(above);
                self.rows[row].iter_mut().zip(&below).for_each(|(word, below)| *word |= below);
            }
        }
    }
}

impl PrecedenceTable {
    pub fn problems(&self) -> &[Problem] {
        &self.problems
    }

    fn text_of(&self, range: TextRange) -> &str {
        &self.text[range[0] as usize..range[1] as usize]
    }

    /// The group of the operator symbol at `range` of `source`. One nothing declares is unknown while a file is
    /// missing; else a prefix or a postfix is tightest, which the checker reports, and an infix undeclared.
    fn symbol_group(&self, source: &[u8], range: Range<usize>, fixity: Fixity) -> GroupId {
        let found = match symbol_key(source, range.clone(), fixity) {
            Some(key) => self.slot_group(key),
            None => {
                let symbol = source.get(range).unwrap_or_default();
                let same =
                    |entry: &&LongSymbol| entry.fixity == fixity && self.text_of(entry.symbol).as_bytes() == symbol;
                self.symbols_long.iter().find(same).map(|entry| entry.group)
            }
        };
        found.unwrap_or(match fixity {
            _ if self.incomplete => GroupId::UNKNOWN,
            Fixity::Infix => GroupId::UNDECLARED,
            _ => GroupId::TIGHTEST,
        })
    }

    /// Whether the language or a scope declares the symbol in this fixity.
    fn declares(&self, symbol: &str, fixity: Fixity) -> bool {
        match symbol_key(symbol.as_bytes(), 0..symbol.len(), fixity) {
            Some(key) => self.slot_group(key).is_some(),
            None => {
                self.symbols_long.iter().any(|entry| entry.fixity == fixity && self.text_of(entry.symbol) == symbol)
            }
        }
    }

    fn slot_group(&self, key: u64) -> Option<GroupId> {
        let mut index = symbol_slot(key, self.symbols.len());
        loop {
            let slot = self.symbols.get(index)?;
            if slot.key == key {
                return Some(slot.group);
            }
            if slot.key == 0 {
                return None;
            }
            index = (index + 1) & (self.symbols.len() - 1);
        }
    }

    /// Fills the symbol slots; of two entries of one symbol and fixity the first stands.
    fn symbols_fill(&mut self, entries: &[(&str, Fixity, GroupId)]) {
        let empty = SymbolSlot { key: 0, group: GroupId::UNKNOWN };
        self.symbols = vec![empty; (4 * entries.len()).next_power_of_two()];
        let count = self.symbols.len();
        for &(symbol, fixity, group) in entries {
            let Some(key) = symbol_key(symbol.as_bytes(), 0..symbol.len(), fixity) else {
                let symbol = text_push(&mut self.text, symbol);
                self.symbols_long.push(LongSymbol { symbol, fixity, group });
                continue;
            };
            let mut index = symbol_slot(key, count);
            while self.symbols[index].key != 0 && self.symbols[index].key != key {
                index = (index + 1) & (count - 1);
            }
            if self.symbols[index].key == 0 {
                self.symbols[index] = SymbolSlot { key, group };
            }
        }
    }

    fn order(&self, left: GroupId, right: GroupId) -> Order {
        self.orders[left.0 as usize * self.order_width + right.0 as usize]
    }

    /// The group as a message writes it, under its scope's stated name, R-269.
    fn group_name(&self, group: GroupId) -> String {
        match (group, group.index()) {
            (_, Some(index)) => {
                let group = self.groups[index];
                format!("`{}.{}`", self.text_of(group.scope), self.text_of(group.name))
            }
            (GroupId::TIGHTEST, None) => "no group, which binds tighter than every group".to_owned(),
            (GroupId::ASSIGNMENT, None) => "the assignments".to_owned(),
            (_, None) => "an unknown group".to_owned(),
        }
    }
}

/// The first of `count` slots, a power of two, to look for a key at: the high bits of the product, which every bit of
/// the key reaches.
fn symbol_slot(key: u64, count: usize) -> usize {
    ((u128::from(key.wrapping_mul(SYMBOL_HASH_FACTOR)) * count as u128) >> 64) as usize
}

/// What an entry lost with an error of its own: a group it stands above, in `higher_than`, one it stands below, so that
/// a pair no path joins may be joined by it, R-380, or its associativity.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Missing {
    below: bool,
    above: bool,
    associativity: bool,
}
const _: () = assert!(size_of::<Missing>() == 3);

impl Missing {
    fn relations(&mut self) {
        (self.below, self.above) = (true, true);
    }
}

/// What an import names, R-021.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Imported {
    /// A file, by its position in the table's order.
    File(usize),
    /// A directory's scope, which holds scopes and declares no group.
    Directory,
}

/// Joins the files' groups and heads into the table.
struct TableBuilder<'files> {
    files: &'files [Arc<FilePrecedence>],
    /// The file each import of each file names: `None` when the program does not hold it.
    imported: Vec<Vec<Option<Imported>>>,
    /// The first file is the prelude, whose groups every file sees.
    has_prelude: bool,
    /// Each group's index by its file and name.
    by_name: BTreeMap<(usize, &'files str), usize>,
    /// Each group's file and entry.
    entries: Vec<(usize, GroupEntry)>,
    /// Per file, whether groups it may declare are missing after a diagnostic.
    partial: Vec<bool>,
    /// Per group, what its entry left unsaid after a diagnostic.
    missing: Vec<Missing>,
    table: PrecedenceTable,
}

impl<'files> TableBuilder<'files> {
    fn problem(&mut self, place: Place, label: &'static str, message: String, other: Option<Place>) {
        self.table.problems.push(Problem { place, label, message, other });
    }

    /// The group a name means in `file`: its own, then the prelude's, as every name resolves, R-258, or the imported
    /// scope's; `None` after the diagnostic, or without one where a failed file or import has its own.
    fn resolve(&mut self, file: usize, name: GroupName) -> Option<usize> {
        let files = self.files;
        let read = &files[file];
        let written = read.text_of(name.name);
        let qualifier = read.text_of(name.qualifier);
        let message = if qualifier.is_empty() {
            let own = self.by_name.get(&(file, written));
            let prelude = || self.by_name.get(&(0, written)).filter(|_| self.has_prelude);
            if let Some(&group) = own.or_else(prelude) {
                return Some(group);
            }
            if self.partial[file] || self.has_prelude && (files[0].broken || self.partial[0]) {
                return None;
            }
            format!("no precedence group is named `{written}` here or in `std/core`")
        } else {
            match read.imports.iter().position(|import| read.text_of(import.name) == qualifier) {
                None => {
                    read.pattern_refuse(qualifier, false);
                    format!("no scope named `{qualifier}` is imported here")
                }
                Some(import) => match self.imported[file][import]? {
                    Imported::Directory => format!("`{qualifier}` declares no precedence group `{written}`"),
                    Imported::File(target) if files[target].broken => return None,
                    Imported::File(target) => match self.by_name.get(&(target, written)) {
                        None if self.partial[target] => return None,
                        Some(&group) if self.entries[group].1.public => return Some(group),
                        Some(_) => format!("the literal declaring `{qualifier}.{written}` is not `pub`"),
                        None => format!("`{qualifier}` declares no precedence group `{written}`"),
                    },
                },
            }
        };
        self.problem(name.place, "names no group", message, None);
        None
    }

    fn groups_join(&mut self) {
        let files = self.files;
        for (file, read) in files.iter().enumerate() {
            let scope = text_push(&mut self.table.text, read.text_of(read.scope));
            for entry in &read.groups {
                let name = read.text_of(entry.name);
                if let Some(&first) = self.by_name.get(&(file, name)) {
                    let other = self.entries[first].1.place;
                    self.missing[first] = Missing { below: true, above: true, associativity: true };
                    let message = format!("this scope declares the precedence group `{name}` twice");
                    self.problem(entry.place, "declared again", message, Some(other));
                    continue;
                }
                self.by_name.insert((file, name), self.entries.len());
                self.entries.push((file, *entry));
                // Beside a nameless entry each group of the literal may be one it was placed by.
                let unsaid = entry.unread || self.partial[file];
                self.missing.push(Missing { below: unsaid, above: unsaid, associativity: entry.unread });
                let name = text_push(&mut self.table.text, name);
                self.table.groups.push(Group { name, scope });
            }
        }
    }

    /// Adds every relation that closes no cycle, each group's first one that would an error at the group.
    fn relations_join(&mut self) {
        let files = self.files;
        let mut tighter = Reach::new(self.entries.len());
        let mut edges: Vec<Edge> = Vec::new();
        for (file, read) in files.iter().enumerate() {
            let mut refused = None;
            for relation in &read.relations {
                let entry = read.groups[relation.group as usize];
                let name = read.text_of(entry.name);
                let own = self.by_name.get(&(file, name)).copied();
                // A second entry of one name is reported and relates nothing.
                let Some(own) = own.filter(|&own| self.entries[own].1 == entry && refused != Some(own)) else {
                    continue;
                };
                let Some(target) = self.resolve(file, relation.target) else {
                    let missing = &mut self.missing[own];
                    *(if relation.higher { &mut missing.below } else { &mut missing.above }) = true;
                    continue;
                };
                let edge = Edge { file, own, target, higher: relation.higher };
                let [from, to] = edge.ends();
                if from == to || tighter.has(to, from) {
                    let message =
                        format!("the precedence group `{name}` closes a cycle: it would bind tighter than itself");
                    self.problem(entry.place, "closes the cycle", message, Some(relation.target.place));
                    self.missing[own].relations();
                    refused = Some(own);
                    continue;
                }
                tighter.add(from, to);
                edges.push(edge);
            }
        }
        // Where a relation is missing, so may be a path that joined two groups.
        let lost = self.edges_lost();
        if lost.is_empty() && !self.partial.contains(&true) && !self.table.incomplete {
            self.imported_pairs_check(&tighter, &edges);
        }
        let mut unbridged = Vec::new();
        if !lost.is_empty() {
            edges.extend(lost);
            let below = self.edges_below(&edges);
            unbridged = (0..self.entries.len()).map(|from| self.below_unbridged(&below, from)).collect();
        }
        self.orders_fill(&tighter, &unbridged);
    }

    /// A library's group may stand between two imported ones and never relate two that no path joined, R-269. Whether
    /// that is an error or a relation of the declaring file alone is a question in `TODO.md`, and libraries' groups
    /// are P2's, so such a group ends the run there. Only the groups a file's own relations name can be the two it
    /// relates: a path it opens enters and leaves its groups at them.
    fn imported_pairs_check(&self, tighter: &Reach, edges: &[Edge]) {
        let mut edges_below = None;
        for file in usize::from(self.has_prelude)..self.files.len() {
            let own = edges.iter().filter(|edge| edge.file == file);
            let mut named: Vec<usize> =
                own.map(|edge| edge.target).filter(|&target| self.entries[target].0 != file).collect();
            named.sort_unstable();
            named.dedup();
            for &from in &named {
                let mut below = named.iter().filter(|&&to| tighter.has(from, to)).peekable();
                if below.peek().is_some() {
                    let joined = self.below_unbridged(edges_below.get_or_insert_with(|| self.edges_below(edges)), from);
                    if below.any(|&to| !joined[to]) {
                        harness::not_supported("P2");
                    }
                }
            }
        }
    }

    /// Per group, whether a path leads down to it from `from` that no file bridges: one that nowhere both enters and
    /// leaves a file's groups by that file's own relations. An import cycle lets an imported group place itself on the
    /// importing file's, and what lies beyond is then its own placement.
    fn below_unbridged(&self, edges_below: &[Vec<Edge>], from: usize) -> Vec<bool> {
        // Each group twice: reached otherwise, and in its file's groups by a relation of that file.
        let mut reached = vec![[false; 2]; self.entries.len()];
        reached[from][0] = true;
        let mut open = vec![(from, false)];
        while let Some((group, entered)) = open.pop() {
            for edge in &edges_below[group] {
                let [_, to] = edge.ends();
                let inside = self.entries[group].0 == self.entries[to].0;
                if !inside && entered && edge.file == self.entries[group].0 {
                    continue;
                }
                let entered = if inside { entered } else { edge.file == self.entries[to].0 };
                if !std::mem::replace(&mut reached[to][usize::from(entered)], true) {
                    open.push((to, entered));
                }
            }
        }
        reached.into_iter().map(|[otherwise, entered]| otherwise || entered).collect()
    }

    /// Per group, the relations whose tighter side it is.
    fn edges_below(&self, edges: &[Edge]) -> Vec<Vec<Edge>> {
        let mut below = vec![Vec::new(); self.entries.len()];
        for &edge in edges {
            below[edge.ends()[0]].push(edge);
        }
        below
    }

    /// Every relation an entry may have lost: to any group its file may name, the prelude's only to the prelude's.
    fn edges_lost(&self) -> Vec<Edge> {
        let mut lost = Vec::new();
        for (own, missing) in self.missing.iter().enumerate() {
            let file = self.entries[own].0;
            for higher in
                [(missing.below, true), (missing.above, false)].iter().filter(|lost| lost.0).map(|lost| lost.1)
            {
                let named = |&target: &usize| {
                    target != own && (!self.has_prelude || file > 0 || self.entries[target].0 == file)
                };
                lost.extend((0..self.entries.len()).filter(named).map(|target| Edge { file, own, target, higher }));
            }
        }
        lost
    }

    /// `unbridged` holds per group what a legal program's relations may put below it beside the lost ones, so an order
    /// between two it joins is unknown; it is empty when none is lost.
    fn orders_fill(&mut self, tighter: &Reach, unbridged: &[Vec<bool>]) {
        let may_join = |left: usize, right: usize| {
            unbridged.get(left).is_some_and(|below| below[right])
                || unbridged.get(right).is_some_and(|below| below[left])
        };
        let width = self.entries.len() + GroupId::DECLARED_START;
        let order = |left: GroupId, right: GroupId| match (left.index(), right.index()) {
            _ if [left, right].iter().any(|group| [GroupId::UNKNOWN, GroupId::UNDECLARED].contains(group)) => {
                Order::Unknown
            }
            (Some(left), Some(right)) if left == right => match self.entries[left].1.associativity {
                _ if self.missing[left].associativity => Order::Unknown,
                Associativity::Left => Order::SameLeft,
                Associativity::Right => Order::SameRight,
                Associativity::None => Order::SameNone,
            },
            (Some(left), Some(right)) if tighter.has(left, right) => Order::Tighter,
            (Some(left), Some(right)) if tighter.has(right, left) => Order::Looser,
            (Some(left), Some(right)) if may_join(left, right) => Order::Unknown,
            (Some(_), Some(_)) => Order::Unrelated,
            // Two unary operators around an operand: the postfix binds first.
            _ if left == right => {
                if left == GroupId::TIGHTEST {
                    Order::SameRight
                } else {
                    Order::SameNone
                }
            }
            _ if left == GroupId::TIGHTEST || right == GroupId::ASSIGNMENT => Order::Tighter,
            _ => Order::Looser,
        };
        let ids = || (0..width as u32).map(GroupId);
        self.table.orders =
            ids().flat_map(|left| ids().map(move |right| (left, right))).map(|(l, r)| order(l, r)).collect();
        self.table.order_width = width;
    }

    /// One group per symbol, whatever its fixity, R-269: the first a declaration names, a declaration naming another an
    /// error, and so is one naming any for a prefix or a postfix the prelude leaves without. Another may join none; an
    /// infix symbol none of whose declarations names one is an error at the first, unless a failed file may hold the one
    /// that does.
    fn symbols_join(&mut self) {
        let files = self.files;
        let mut named: BTreeMap<&str, (Place, GroupId)> = BTreeMap::new();
        let mut symbols: BTreeMap<(u32, &str), (OperatorHead, Option<GroupId>)> = BTreeMap::new();
        for (file, read) in files.iter().enumerate() {
            // What the prelude leaves without a group no library it cannot see gives one.
            let unmarked = (self.has_prelude && file == 0).then_some(GroupId::TIGHTEST);
            for head in &read.heads {
                let symbol = read.text_of(head.symbol);
                if let HeadGroup::Named(name) = head.group
                    && file > 0
                    && let Some(&(first, Some(GroupId::TIGHTEST))) = symbols.get(&(head.fixity as u32, symbol))
                {
                    let message =
                        format!("`{symbol}` joins no precedence group in `std/core`, so none may join it here");
                    self.problem(name.place, "a group for it", message, Some(first.place));
                    continue;
                }
                let group = match head.group {
                    HeadGroup::Unmarked => unmarked.filter(|_| head.fixity != Fixity::Infix),
                    HeadGroup::Malformed => Some(GroupId::UNKNOWN),
                    HeadGroup::Named(name) => {
                        Some(self.resolve(file, name).map_or(GroupId::UNKNOWN, GroupId::declared))
                    }
                };
                let (_, joined) = symbols.entry((head.fixity as u32, symbol)).or_insert((*head, None));
                let Some(declared) = group.filter(|group| group.index().is_some()) else {
                    *joined = joined.or(group);
                    continue;
                };
                let &mut (place, known) = named.entry(symbol).or_insert((head.place, declared));
                if known == declared {
                    *joined = group;
                    continue;
                }
                *joined = joined.or(Some(GroupId::UNKNOWN));
                let message = format!(
                    "`{symbol}` joins {} here and {} in another declaration; a symbol has one group in the \
                     whole program",
                    self.table.group_name(declared),
                    self.table.group_name(known)
                );
                self.problem(head.place, "a second group", message, Some(place));
            }
        }
        // The language's own first, which no declaration changes.
        let assignments = ASSIGNMENTS.iter().map(|&symbol| (symbol, Fixity::Infix, GroupId::ASSIGNMENT));
        let prefixes = BUILT_IN_PREFIXES.iter().map(|&symbol| (symbol, Fixity::Prefix, GroupId::TIGHTEST));
        let mut entries: Vec<(&str, Fixity, GroupId)> = assignments.chain(prefixes).collect();
        for ((_, symbol), (head, group)) in symbols {
            let infix = head.fixity == Fixity::Infix;
            if group.is_none() && infix && !self.table.incomplete && !ASSIGNMENTS.contains(&symbol) {
                let message = format!("the infix operator `{symbol}` joins no precedence group: `@precedence(.add)`");
                self.problem(head.place, "names no group", message, None);
            }
            let ungrouped = if infix || self.table.incomplete { GroupId::UNKNOWN } else { GroupId::TIGHTEST };
            entries.push((symbol, head.fixity, group.unwrap_or(ungrouped)));
        }
        self.table.symbols_fill(&entries);
        harness::log!(Level::Debug, "fold.table", self.entries.len() as u64, entries.len() as u64);
    }
}

/// A relation between two groups, declared by `own`'s entry in `file`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Edge {
    file: usize,
    own: usize,
    target: usize,
    higher: bool,
}
const _: () = assert!(size_of::<Edge>() == 32);

impl Edge {
    /// The tighter group, then the looser.
    fn ends(&self) -> [usize; 2] {
        if self.higher { [self.own, self.target] } else { [self.target, self.own] }
    }
}

/// `precedence_table`'s body: the prelude's groups first, then every file's in path order.
pub(crate) fn precedence_table_build(db: Db<'_>) -> PrecedenceTable {
    let program = Program::get(db);
    let prelude = check::prelude(db);
    let others = program.files(db).iter().copied().filter(|&file| Some(file) != prelude);
    let order: Vec<SourceFile> = prelude.into_iter().chain(others).collect();
    let positions: BTreeMap<_, usize> =
        order.iter().enumerate().map(|(position, &file)| (file.path(db).as_path(), position)).collect();
    let files: Vec<Arc<FilePrecedence>> = order.iter().map(|&file| queries::file_precedence(db, file)).collect();
    let import_find = |path: &str| match check::import_scope(db, path)? {
        ScopeTarget::File(file) => positions.get(file.path(db).as_path()).copied().map(Imported::File),
        ScopeTarget::Directory(_) => Some(Imported::Directory),
    };
    let imported: Vec<Vec<Option<Imported>>> = files
        .iter()
        .map(|read| read.imports.iter().map(|import| import_find(read.text_of(import.path))).collect())
        .collect();
    let partial = files.iter().zip(&imported).map(|(read, imported)| {
        read.partial || read.literal_import.is_some_and(|import| imported[import as usize].is_none())
    });
    let partial = partial.collect();
    let mut builder = TableBuilder {
        files: &files,
        has_prelude: prelude.is_some(),
        by_name: BTreeMap::new(),
        entries: Vec::new(),
        partial,
        missing: Vec::new(),
        table: PrecedenceTable {
            incomplete: files.iter().any(|read| read.broken) || imported.iter().flatten().any(Option::is_none),
            problems: files.iter().flat_map(|read| read.problems.iter().cloned()).collect(),
            ..PrecedenceTable::default()
        },
        imported,
    };
    builder.groups_join();
    builder.relations_join();
    builder.symbols_join();
    let table = builder.table;
    harness::counter!("fold.groups", table.groups.len() as u64);
    table
}

// ----------------------------------------------------------------------------------------------------------- the fold

/// An operand of a folded operator: absent, a node of the declaration's syntax tree, or a `FoldNode`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FoldRef(u32);
const _: () = assert!(size_of::<FoldRef>() == 4);

/// What a `FoldRef` names.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Folded {
    /// The side a prefix or a postfix operator has no operand on.
    Absent,
    /// An operand as parsed, a nullary operator among them.
    Syntax(NodeIndex),
    /// An index of `FoldedChains::nodes`.
    Operator(u32),
}

impl FoldRef {
    const ABSENT: Self = Self(0);
    /// Set for an index of `FoldedChains::nodes`; a syntax tree's indices stay below it.
    const OPERATOR_BIT: u32 = 1 << 31;

    fn operator(index: usize) -> Self {
        Self(index as u32 | Self::OPERATOR_BIT)
    }

    pub fn get(self) -> Folded {
        match self {
            Self::ABSENT => Folded::Absent,
            Self(word) if word & Self::OPERATOR_BIT != 0 => Folded::Operator(word & !Self::OPERATOR_BIT),
            Self(word) => Folded::Syntax(NodeIndex(word)),
        }
    }
}

/// One operator of a folded chain and its operands, the left absent for a prefix, the right for a postfix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FoldNode {
    /// The chain's `Operator` node, which holds the fixity.
    pub operator: NodeIndex,
    pub left: FoldRef,
    pub right: FoldRef,
}
const _: () = assert!(size_of::<FoldNode>() == 12);

/// A `Chain` node and its tree's root, `None` for a chain that did not fold: an error node the checker does not type,
/// R-380.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FoldedChain {
    pub chain: NodeIndex,
    pub root: Option<FoldRef>,
}
const _: () = assert!(size_of::<FoldedChain>() == 12);

/// Every chain of a declaration, folded: `expression_fold`'s result.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FoldedChains {
    /// In node order, one per `Chain` node of the copy.
    pub chains: Vec<FoldedChain>,
    /// The chains' trees one after another, each in post-order, its root last.
    pub nodes: Vec<FoldNode>,
    /// At most one per chain, positioned in the copy.
    pub diagnostics: Vec<Diagnostic>,
}

impl FoldedChains {
    /// The root of the tree a `Chain` node folded into; `None` when it did not, its error reported.
    pub fn root(&self, chain: NodeIndex) -> Option<FoldRef> {
        let found = self.chains.binary_search_by_key(&chain, |folded| folded.chain).ok()?;
        self.chains[found].root
    }

    /// The bytes a tree spans in the copy, its operators included.
    pub fn span(&self, tree: &SyntaxTree, folded: FoldRef) -> TextRange {
        [self.edge(tree, folded, |node| node.left)[0], self.edge(tree, folded, |node| node.right)[1]]
    }

    /// The bytes of the outermost token run on the side `child` descends.
    fn edge(&self, tree: &SyntaxTree, mut folded: FoldRef, child: impl Fn(&FoldNode) -> FoldRef) -> TextRange {
        loop {
            let node = match folded.get() {
                Folded::Absent => return [0, 0],
                Folded::Syntax(node) => node,
                Folded::Operator(index) => {
                    let node = &self.nodes[index as usize];
                    if child(node) != FoldRef::ABSENT {
                        folded = child(node);
                        continue;
                    }
                    node.operator
                }
            };
            let range = tree.byte_range(node);
            return [range.start, range.end];
        }
    }

    /// The tree written with every pair of parentheses, its operands as the source writes them, `((a * b) + c)`.
    pub fn text(&self, syntax: &DeclarationSyntax, root: FoldRef) -> String {
        enum Piece {
            Tree(FoldRef),
            Text(&'static str),
            Operator(NodeIndex),
        }
        let view = View::new(syntax);
        let mut text = String::new();
        let mut pieces = vec![Piece::Tree(root)];
        while let Some(piece) = pieces.pop() {
            let folded = match piece {
                Piece::Text(piece) => {
                    text.push_str(piece);
                    continue;
                }
                Piece::Operator(operator) => {
                    text.push_str(view.first(operator));
                    continue;
                }
                Piece::Tree(folded) => folded,
            };
            match folded.get() {
                Folded::Absent => {}
                Folded::Syntax(node) => text.push_str(view.text(view.tree.byte_range(node))),
                Folded::Operator(index) => {
                    let node = self.nodes[index as usize];
                    let word = view.first(node.operator).starts_with(|first: char| first.is_alphabetic());
                    let infix = node.left != FoldRef::ABSENT && node.right != FoldRef::ABSENT;
                    let before = if infix { " " } else { "" };
                    let after = if infix || word { " " } else { "" };
                    let written = [
                        Piece::Text("("),
                        Piece::Tree(node.left),
                        Piece::Text(before),
                        Piece::Operator(node.operator),
                        Piece::Text(after),
                        Piece::Tree(node.right),
                        Piece::Text(")"),
                    ];
                    pieces.extend(written.into_iter().rev());
                }
            }
        }
        text
    }
}

/// A child of a chain as the fold reads it: an operand stands alone, `Nullary`, as a nullary operator does, its group
/// unread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Item {
    node: NodeIndex,
    group: GroupId,
    fixity: Fixity,
}
const _: () = assert!(size_of::<Item>() == 12);

/// An operator whose right operand is still open, and its left one, absent for a prefix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Pending {
    operator: NodeIndex,
    group: GroupId,
    left: FoldRef,
}
const _: () = assert!(size_of::<Pending>() == 12);

/// Why a chain does not fold.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stop {
    /// Another diagnostic says why: the parser's, a failed import's or a group literal's.
    Reported,
    Undeclared(NodeIndex),
    /// A second operator of a group that does not chain.
    NoChain(NodeIndex),
    /// Two operators whose groups no path joins, and the operand between them as far as it folded, absent before a
    /// prefix.
    Unrelated {
        open: Beside,
        next: Beside,
        folded: FoldRef,
    },
    /// A grouped prefix right of a tighter operator, or a grouped postfix left of one, with the postfix's tree.
    Exposed {
        unary: Beside,
        tighter: Beside,
        folded: FoldRef,
    },
}

/// An operator an error names, with its group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Beside {
    operator: NodeIndex,
    group: GroupId,
}

thread_local! {
    /// The folder's stack between two declarations, so that a fold allocates for its result alone.
    static PENDING: Cell<Vec<Pending>> = const { Cell::new(Vec::new()) };
}

struct Folder<'fold> {
    view: View<'fold>,
    table: &'fold PrecedenceTable,
    /// The open operators, each looser than the one above it, or of its group where that folds from the right.
    pending: Vec<Pending>,
    folded: FoldedChains,
}

/// `expression_fold`'s body: every chain of the copy folded by the table, nested chains each on its own.
pub fn chains_fold(syntax: &DeclarationSyntax, table: &PrecedenceTable) -> FoldedChains {
    let kinds = syntax.tree.kinds.as_slice();
    let (chains, operators) = kinds.iter().fold((0, 0), |(chains, operators), &kind| {
        (chains + usize::from(kind == NodeKind::Chain), operators + usize::from(kind == NodeKind::Operator))
    });
    if chains == 0 {
        return FoldedChains::default();
    }
    let view = View::new(syntax);
    let mut folder = Folder {
        view,
        table,
        pending: PENDING.take(),
        folded: FoldedChains {
            chains: Vec::with_capacity(chains),
            nodes: Vec::with_capacity(operators),
            diagnostics: Vec::new(),
        },
    };
    for (index, _) in kinds.iter().enumerate().filter(|&(_, &kind)| kind == NodeKind::Chain) {
        let chain = NodeIndex(index as u32);
        let start = folder.folded.nodes.len();
        let root = match folder.items_fold(chain_items(view, table, chain)) {
            Ok(root) => Some(root),
            Err(stop) => {
                folder.stop_report(chain, stop);
                folder.folded.nodes.truncate(start);
                None
            }
        };
        folder.folded.chains.push(FoldedChain { chain, root });
    }
    harness::counter!("fold.chains", folder.folded.chains.len() as u64);
    harness::counter!("fold.nodes", folder.folded.nodes.len() as u64);
    PENDING.set(folder.pending);
    folder.folded
}

/// A chain's children as the fold reads them.
fn chain_items<'syntax>(
    view: View<'syntax>,
    table: &'syntax PrecedenceTable,
    chain: NodeIndex,
) -> impl Iterator<Item = Item> + 'syntax {
    let [start, end] = view.tree.data(chain);
    let children = view.tree.extra.get(start as usize..end as usize).unwrap_or_default();
    children.iter().map(move |&child| item_read(view, table, NodeIndex(child)))
}

fn item_read(view: View<'_>, table: &PrecedenceTable, node: NodeIndex) -> Item {
    let tree = view.tree;
    let operand = Item { node, group: GroupId::TIGHTEST, fixity: Fixity::Nullary };
    if tree.kind(node) != NodeKind::Operator {
        return operand;
    }
    let fixity = Fixity::from_word(tree.data(node)[0]);
    let token = tree.main_token(node).0 as usize;
    // `Eof` ends the tokens, so an operator's token has one after it.
    let Some(&[start, end]) = tree.tokens.starts.get(token..).and_then(|starts| starts.first_chunk::<2>()) else {
        return operand;
    };
    match fixity {
        Fixity::Nullary => operand,
        _ => Item { node, group: table.symbol_group(view.source, start as usize..end as usize, fixity), fixity },
    }
}

impl Folder<'_> {
    /// Folds a chain's items, appending its operators in post-order.
    fn items_fold(&mut self, items: impl Iterator<Item = Item>) -> Result<FoldRef, Stop> {
        self.pending.clear();
        // The operand just read or folded, absent where one is to come.
        let mut operand = FoldRef::ABSENT;
        // The postfix the operand ends in, exposed to the infix after it.
        let mut postfix: Option<Beside> = None;
        for Item { node, group, fixity } in items {
            if (operand == FoldRef::ABSENT) != matches!(fixity, Fixity::Nullary | Fixity::Prefix) {
                return Err(Stop::Reported);
            }
            let next = Beside { operator: node, group };
            match fixity {
                Fixity::Nullary => operand = FoldRef(node.0),
                Fixity::Prefix => {
                    self.prefix_stands(next)?;
                    self.pending.push(Pending { operator: node, group, left: FoldRef::ABSENT });
                }
                Fixity::Postfix => {
                    let left = self.settle(next, operand)?;
                    operand = self.node_push(FoldNode { operator: node, left, right: FoldRef::ABSENT });
                    postfix = Some(next);
                }
                Fixity::Infix => {
                    if group == GroupId::UNDECLARED {
                        return Err(Stop::Undeclared(node));
                    }
                    if let Some(postfix) = postfix.take() {
                        self.postfix_stands(postfix, next, operand)?;
                    }
                    let left = self.settle(next, operand)?;
                    self.pending.push(Pending { operator: node, group, left });
                    operand = FoldRef::ABSENT;
                }
            }
        }
        if operand == FoldRef::ABSENT {
            return Err(Stop::Reported);
        }
        while let Some(open) = self.pending.pop() {
            operand = self.node_push(FoldNode { operator: open.operator, left: open.left, right: operand });
        }
        Ok(operand)
    }

    fn node_push(&mut self, node: FoldNode) -> FoldRef {
        self.folded.nodes.push(node);
        FoldRef::operator(self.folded.nodes.len() - 1)
    }

    /// A prefix stands right of the last open operator unless that one is tighter or unrelated.
    fn prefix_stands(&self, next: Beside) -> Result<(), Stop> {
        let Some(open) = self.pending.last() else { return Ok(()) };
        let beside = Beside { operator: open.operator, group: open.group };
        let folded = FoldRef::ABSENT;
        match self.table.order(open.group, next.group) {
            Order::Looser | Order::SameLeft | Order::SameRight => Ok(()),
            Order::SameNone => Err(Stop::NoChain(next.operator)),
            Order::Tighter => Err(Stop::Exposed { unary: next, tighter: beside, folded }),
            Order::Unrelated => Err(Stop::Unrelated { open: beside, next, folded }),
            Order::Unknown => Err(Stop::Reported),
        }
    }

    /// A postfix stands left of an infix unless that one is tighter or unrelated; `folded` is the postfix's tree.
    fn postfix_stands(&self, postfix: Beside, next: Beside, folded: FoldRef) -> Result<(), Stop> {
        match self.table.order(postfix.group, next.group) {
            Order::Tighter | Order::SameLeft | Order::SameRight => Ok(()),
            Order::SameNone => Err(Stop::NoChain(next.operator)),
            Order::Looser => Err(Stop::Exposed { unary: postfix, tighter: next, folded }),
            Order::Unrelated => Err(Stop::Unrelated { open: postfix, next, folded }),
            Order::Unknown => Err(Stop::Reported),
        }
    }

    /// Closes every open operator that takes `operand` before `next` does, and returns what `next` takes.
    fn settle(&mut self, next: Beside, mut operand: FoldRef) -> Result<FoldRef, Stop> {
        while let Some(&open) = self.pending.last() {
            let order = self.table.order(open.group, next.group);
            match order {
                Order::Tighter | Order::SameLeft | Order::Unrelated => {}
                Order::Looser | Order::SameRight => break,
                Order::SameNone => return Err(Stop::NoChain(next.operator)),
                Order::Unknown => return Err(Stop::Reported),
            }
            self.pending.pop();
            operand = self.node_push(FoldNode { operator: open.operator, left: open.left, right: operand });
            if order == Order::Unrelated {
                let open = Beside { operator: open.operator, group: open.group };
                return Err(Stop::Unrelated { open, next, folded: operand });
            }
        }
        Ok(operand)
    }

    /// Whether the items fold without an error.
    fn folds(&mut self, items: impl Iterator<Item = Item>) -> bool {
        self.items_fold(items).is_ok()
    }

    /// The end of what the prefix at `start` takes in parentheses of its own: the first operator after its operand
    /// that does not bind tighter.
    fn prefix_end(&self, items: &[Item], start: usize) -> usize {
        let group = items[start].group;
        let ends = |item: &Item| {
            matches!(item.fixity, Fixity::Infix | Fixity::Postfix)
                && self.table.order(item.group, group) != Order::Tighter
        };
        items[start..].iter().position(ends).map_or(items.len(), |length| start + length)
    }

    /// Gives a chain that did not fold its one diagnostic, or none where another says why.
    fn stop_report(&mut self, chain: NodeIndex, stop: Stop) {
        let tree = self.view.tree;
        let items: Vec<Item> = chain_items(self.view, self.table, chain).collect();
        let position = |node: NodeIndex| items.iter().position(|item| item.node == node).unwrap_or(0);
        let extent = |folder: &Self, unary: Beside, folded: FoldRef| -> TextRange {
            if folded != FoldRef::ABSENT {
                return folder.folded.span(tree, folded);
            }
            let start = position(unary.operator);
            let end = folder.prefix_end(&items, start);
            [folder.view.span(items[start].node)[0], folder.view.span(items[end - 1].node)[1]]
        };
        let diagnostic = match stop {
            Stop::Reported => return,
            Stop::Undeclared(operator) => self.error_undeclared(chain, &items, position(operator)),
            Stop::NoChain(operator) => self.error_no_chain(operator),
            Stop::Unrelated { open, next, folded } => self.error_unrelated(open, next, extent(self, next, folded)),
            Stop::Exposed { unary, tighter, folded } => {
                let certain = self.extent_certain(&items, position(unary.operator));
                self.error_exposed(unary, tighter, certain, extent(self, unary, folded))
            }
        };
        self.folded.diagnostics.push(diagnostic);
    }

    /// Whether the exposed prefix or postfix at `position` has one operand its parentheses can hold, and the chain
    /// folds once they stand. After a prefix nothing but prefixes and the last operand may follow, `a == not not b`:
    /// any operator after the operand could stand inside or outside. A postfix takes the chain's first operand alone,
    /// `n.. * x`.
    fn extent_certain(&mut self, items: &[Item], position: usize) -> bool {
        let (start, end) = match items[position].fixity {
            Fixity::Prefix => (position, items.len()),
            _ => (0, position + 1),
        };
        let grouped = &items[start..end];
        let single = match items[position].fixity {
            Fixity::Prefix => grouped[..grouped.len() - 1].iter().all(|item| item.fixity == Fixity::Prefix),
            _ => position == 1,
        };
        let whole = Item { fixity: Fixity::Nullary, ..items[position] };
        let around = items[..start].iter().copied().chain([whole]).chain(items[end..].iter().copied());
        single && self.folds(grouped.iter().copied()) && self.folds(around)
    }

    fn operator_span(&self, operator: NodeIndex) -> Span {
        let [start, end] = self.view.span(operator);
        Span::new(FileId(0), start, end)
    }

    fn group_label(&self, beside: Beside) -> String {
        format!("joins {}", self.table.group_name(beside.group))
    }

    /// Two operators whose groups no path joins; `grouped` is the tree the fix parenthesizes, one of the two readings.
    fn error_unrelated(&self, open: Beside, next: Beside, grouped: TextRange) -> Diagnostic {
        let (left, right) = (self.view.first(open.operator), self.view.first(next.operator));
        let message = format!("`{left}` and `{right}` have no order between them; one needs parentheses");
        let diagnostic = Diagnostic::error(Code::ParenthesesNeeded, message)
            .with_primary(self.operator_span(next.operator), self.group_label(next))
            .with_secondary(self.operator_span(open.operator), self.group_label(open))
            .with_help(format!("group `{}` first, or parenthesize the other", self.view.text(grouped[0]..grouped[1])));
        parenthesized(diagnostic, Applicability::Suggested, grouped)
    }

    /// A grouped prefix right of a tighter operator, or a grouped postfix left of one: `a == not b`, `n.. * x`.
    fn error_exposed(&self, unary: Beside, tighter: Beside, certain: bool, grouped: TextRange) -> Diagnostic {
        let (symbol, beside) = (self.view.first(unary.operator), self.view.first(tighter.operator));
        let side = if unary.operator.0 > tighter.operator.0 { "right" } else { "left" };
        let message = format!("`{symbol}` binds looser than `{beside}` and stands {side} of it; it needs parentheses");
        let diagnostic = Diagnostic::error(Code::ParenthesesNeeded, message)
            .with_primary(self.operator_span(unary.operator), self.group_label(unary))
            .with_secondary(self.operator_span(tighter.operator), self.group_label(tighter))
            .with_help(format!("group `{}`", self.view.text(grouped[0]..grouped[1])));
        let applicability = if certain { Applicability::Certain } else { Applicability::Suggested };
        parenthesized(diagnostic, applicability, grouped)
    }

    /// A second operator of a group whose `associativity` is `.none`.
    fn error_no_chain(&self, operator: NodeIndex) -> Diagnostic {
        let symbol = self.view.first(operator);
        let message = format!("`{symbol}` does not chain: its group is `associativity = .none`; parenthesize one pair");
        Diagnostic::error(Code::ChainInvalid, message).with_primary(self.operator_span(operator), "a second operator")
    }

    /// Whether `infix` in place of the operator at `position` is what the writer meant, by where the chain stands: an
    /// assignment where one does, a statement, a literal's field or `with`'s operand, R-269, and another operator
    /// anywhere but as a whole statement, which would drop its value.
    fn infix_meant(&self, chain: NodeIndex, items: &[Item], position: usize, infix: &str) -> bool {
        let tree = self.view.tree;
        let parent = (0..tree.count()).map(NodeIndex).find(|&node| tree.children(node).any(|child| child == chain));
        let statement = |node: NodeIndex| {
            tree.kind(node) == NodeKind::ExpressionStatement && tree.last_token(node) != tree.last_token(chain)
        };
        if !ASSIGNMENTS.contains(&infix) {
            return !parent.is_some_and(statement);
        }
        parent.is_some_and(|node| match tree.kind(node) {
            NodeKind::ItemList => {
                let named = matches!(tree.kind(items[0].node), NodeKind::Identifier | NodeKind::EnumLiteral);
                infix == "=" && position == 1 && named
            }
            NodeKind::Form => infix == "=" && self.view.first(node) == "with",
            _ => statement(node),
        })
    }

    /// An infix run no scope declares, R-257. One written unspaced that is an infix and a prefix, `x=-1`, gets the
    /// spaces that make it both, a certain edit when nothing else is as likely meant and the chain then folds.
    fn error_undeclared(&mut self, chain: NodeIndex, items: &[Item], position: usize) -> Diagnostic {
        let operator = items[position].node;
        let symbol = self.view.first(operator);
        let tokens = &self.view.tree.tokens;
        let token = self.view.tree.main_token(operator);
        let message = format!("no scope declares an infix operator `{symbol}`");
        let span = self.operator_span(operator);
        let diagnostic = Diagnostic::error(Code::OperatorUnknown, message).with_primary(span, "this operator");
        let unspaced = token.0 > 0 && !tokens.kind(TokenIndex(token.0 - 1)).is_trivia();
        let number_next = tokens.kind(TokenIndex(token.0 + 1)) == TokenKind::Number;
        let group = |part: &str, fixity: Fixity| self.table.symbol_group(part.as_bytes(), 0..part.len(), fixity);
        let split = (1..symbol.len()).rev().filter_map(|at| symbol.split_at_checked(at)).find(|&(infix, prefix)| {
            group(infix, Fixity::Infix) != GroupId::UNDECLARED
                && (self.table.declares(prefix, Fixity::Prefix) || (prefix == "-" && number_next))
        });
        let Some((infix, prefix)) = split.filter(|_| unspaced) else { return diagnostic };
        let parts = [
            Item { node: operator, group: group(infix, Fixity::Infix), fixity: Fixity::Infix },
            Item { node: operator, group: group(prefix, Fixity::Prefix), fixity: Fixity::Prefix },
        ];
        let spaced = items[..position].iter().copied().chain(parts).chain(items[position + 1..].iter().copied());
        // `a&&b` and `a**b` are rather another language's operators.
        let foreign = matches!(prefix, "&" | "*") && !ASSIGNMENTS.contains(&infix);
        let certain = !foreign && self.folds(spaced) && self.infix_meant(chain, items, position, infix);
        let applicability = if certain { Applicability::Certain } else { Applicability::Suggested };
        diagnostic
            .with_help(format!("a run of symbols is one operator; `{infix}` and a prefix `{prefix}` take a space"))
            .with_edit(applicability, span, format!(" {infix} {prefix}"))
    }
}

/// The diagnostic with the edits that put `grouped` in parentheses.
fn parenthesized(diagnostic: Diagnostic, applicability: Applicability, grouped: TextRange) -> Diagnostic {
    let at = |byte: u32| Span::new(FileId(0), byte, byte);
    diagnostic.with_edit(applicability, at(grouped[0]), "(").with_edit(applicability, at(grouped[1]), ")")
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::database::{Database, SourceText};
    use crate::loader::Layout;

    const MAIN: &str = "/project/main.nl";
    const CORE: &str = "/toolchain/std/core.nl";

    /// `std/core`'s groups, R-269, and a head for each symbol of its table, prefix `not` and every `..` among them.
    fn core() -> String {
        let mut text = String::from(
            "scope core;\n\nconst meta := scope \"std/meta\";\n\npub const PRECEDENCE := meta.precedence_groups(.{\n",
        );
        for entry in [
            ".multiply = .{ higher_than = .{ .add } }",
            ".add = .{ higher_than = .{ .shift } }",
            ".shift = .{ higher_than = .{ .range } }",
            ".range = .{ higher_than = .{ .annotation }, associativity = .none }",
            ".annotation = .{ higher_than = .{ .pipe } }",
            ".pipe = .{ higher_than = .{ .compare } }",
            ".compare = .{ higher_than = .{ .equal }, associativity = .none }",
            ".equal = .{ higher_than = .{ .test }, associativity = .none }",
            ".test = .{ higher_than = .{ .not } }",
            ".bit_and = .{ higher_than = .{ .bit_xor } }",
            ".bit_xor = .{ higher_than = .{ .bit_or } }",
            ".bit_or = .{ higher_than = .{ .not } }",
            ".not = .{ higher_than = .{ .and, .or } }",
            ".and = .{}",
            ".or = .{}",
        ] {
            text.push_str(&format!("    {entry},\n"));
        }
        text.push_str("});\n\n");
        for (group, names) in [
            ("multiply", &["(_ * _)", "(_ / _)", "(_ % _)"][..]),
            ("add", &["(_ + _)", "(_ - _)"]),
            ("shift", &["(_ << _)", "(_ >> _)"]),
            ("range", &["(_ .. _)", "(_ ..)", "(.. _)", "(_ ..= _)"]),
            ("pipe", &["(_ |> _)"]),
            ("compare", &["(_ < _)", "(_ > _)", "(_ <= _)", "(_ >= _)"]),
            ("equal", &["(_ == _)", "(_ != _)"]),
            ("test", &["(_ in _)", "(_ is _)"]),
            ("bit_and", &["(_ & _)"]),
            ("bit_xor", &["(_ ^ _)"]),
            ("bit_or", &["(_ | _)"]),
            ("not", &["(not _)"]),
            ("and", &["(_ and _)"]),
            ("or", &["(_ or _)"]),
        ] {
            for name in names {
                text.push_str(&format!(
                    "@precedence(.{group}) pub const {name} := fn(left: b8) -> b8 {{ return left; }};\n"
                ));
            }
        }
        text.push_str("pub const s32.(- _) := fn(value: s32) -> s32 { return value; };\n");
        text
    }

    /// A program of `core`, `std/meta` and `files`, each parsed clean.
    fn program(core: &str, files: &[(&str, &str)]) -> Database {
        let layout = Layout { std: PathBuf::from("/toolchain/std"), project: PathBuf::from("/project") };
        let mut database = Database::new(layout, 1);
        let mut paths = vec![PathBuf::from(CORE), PathBuf::from("/toolchain/std/meta.nl")];
        let mut texts = vec![core.to_owned(), "scope meta;\n".to_owned()];
        for (path, text) in files {
            paths.push(PathBuf::from(path));
            texts.push((*text).to_owned());
        }
        database.apply_edit(&paths, texts.into_iter().map(|text| SourceText::read(text.into_bytes())).collect());
        for &file in database.files() {
            let diagnostics = database.file_diagnostics(file);
            assert!(diagnostics.is_empty(), "{} parses: {diagnostics:?}", database.path(file).display());
        }
        database
    }

    fn function(expression: &str) -> String {
        format!("scope main;\n\nconst value := fn() {{\n    let value := {expression};\n}};\n")
    }

    /// The outermost chain of `name`'s body in `main.nl` as text; `None` when it did not fold.
    fn tree(database: &Database, name: &str) -> Option<String> {
        let main = database.file(std::path::Path::new(MAIN))?;
        let summary = database.file_summary(main);
        let at = summary.entries.iter().rposition(|entry| summary.text_of(entry.name) == name)?;
        let declaration = summary.declarations[at];
        let syntax = database.declaration_syntax(declaration)?;
        let folded = database.expression_fold(declaration);
        Some(folded.text(&syntax, folded.chains.last()?.root?))
    }

    fn problems(database: &Database, path: &str) -> Vec<Diagnostic> {
        database.file_fold_diagnostics(database.file(std::path::Path::new(path)).expect("the file is held"))
    }

    fn fixed(source: &str, diagnostic: &Diagnostic) -> String {
        let mut edits = diagnostic.edits.clone();
        edits.sort_by_key(|edit| std::cmp::Reverse(edit.span.start));
        edits.iter().fold(source.to_owned(), |mut text, edit| {
            text.replace_range(edit.span.start as usize..edit.span.end as usize, &edit.text);
            text
        })
    }

    #[test]
    fn chains_fold_by_std_cores_groups() {
        let core = core();
        for (chain, expected) in [
            ("a + b * c", "(a + (b * c))"),
            ("a * b + c - d", "(((a * b) + c) - d)"),
            ("a + b << c", "((a + b) << c)"),
            ("a < b == c", "((a < b) == c)"),
            ("a & b ^ c | d", "(((a & b) ^ c) | d)"),
            ("not a == b", "(not (a == b))"),
            ("not not a and b", "((not (not a)) and b)"),
            ("a and not b and c", "((a and (not b)) and c)"),
            ("length + 2..", "((length + 2)..)"),
            ("..n + 1", "(..(n + 1))"),
            ("a and b..", "(a and (b..))"),
            ("a.. == b", "((a..) == b)"),
            ("-a * b", "((-a) * b)"),
            ("*a + *b", "((*a) + (*b))"),
            ("-a..", "((-a)..)"),
            ("xs |> count() == 0", "((xs |> count()) == 0)"),
            ("(a and b) or c", "((a and b) or c)"),
            ("a", "a"),
        ] {
            let source = function(chain);
            let database = program(&core, &[(MAIN, &source)]);
            assert_eq!(problems(&database, MAIN), [], "`{chain}` folds clean");
            assert_eq!(problems(&database, CORE), [], "the groups are clean");
            let found = if chain == "a" { Some("a".to_owned()) } else { tree(&database, "value") };
            assert_eq!(found.as_deref(), Some(expected), "`{chain}`");
        }
    }

    #[test]
    fn assignments_fold_loosest() {
        let core = core();
        let source = "scope main;\n\nconst value := fn() {\n    total += a or b;\n};\n";
        assert_eq!(tree(&program(&core, &[(MAIN, source)]), "value").as_deref(), Some("(total += (a or b))"));
    }

    #[test]
    fn chains_that_do_not_fold_give_one_error_and_its_fix() {
        let core = core();
        for (chain, code, at, repaired) in [
            ("a & m == 0", Code::ParenthesesNeeded, "==", "(a & m) == 0"),
            ("a and b or c", Code::ParenthesesNeeded, "or", "(a and b) or c"),
            // `and` and `or` meet only once the comparison between them has closed.
            ("a and b == c or d", Code::ParenthesesNeeded, "or", "(a and b == c) or d"),
            ("a == not b", Code::ParenthesesNeeded, "not", "a == (not b)"),
            ("a == not b < c and d", Code::ParenthesesNeeded, "not", "a == (not b < c) and d"),
            ("x * ..n", Code::ParenthesesNeeded, "..", "x * (..n)"),
            ("n.. * x", Code::ParenthesesNeeded, "..", "(n..) * x"),
            ("x==-1", Code::OperatorUnknown, "==-", "x == -1"),
        ] {
            let source = function(chain);
            let database = program(&core, &[(MAIN, &source)]);
            let found = problems(&database, MAIN);
            assert_eq!((found.len(), found[0].code), (1, code), "`{chain}`: {found:?}");
            let span = found[0].primary().expect("a primary label").span;
            assert_eq!(&source[span.start as usize..span.end as usize], at, "`{chain}`");
            assert_eq!(tree(&database, "value"), None, "`{chain}` has no tree");
            let repaired = function(repaired);
            assert_eq!(fixed(&source, &found[0]), repaired);
            assert_eq!(problems(&program(&core, &[(MAIN, &repaired)]), MAIN), [], "`{repaired}` folds");
        }
        for (chain, second) in [("a < b < c", 6), ("a == b != c", 7), ("a .. b..", 6)] {
            let source = function(chain);
            let found = problems(&program(&core, &[(MAIN, &source)]), MAIN);
            assert_eq!((found.len(), found[0].code), (1, Code::ChainInvalid), "`{chain}`: {found:?}");
            let start = source.find(chain).expect("the chain") as u32;
            assert_eq!(found[0].primary().map(|label| label.span.start), Some(start + second), "`{chain}`");
        }
    }

    /// `main.nl` over a group literal of its own, `entries`, and operators in its groups.
    fn grouped(entries: &str, rest: &str) -> String {
        format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\n\n\
             const GROUPS := meta.precedence_groups(.{{ {entries} }});\n{rest}"
        )
    }

    #[test]
    fn a_files_groups_join_the_prelude_graph() {
        let core = core();
        let operators = "@precedence(.power)\nconst (_ ^^ _) := fn(left: u32, right: u32) -> u32 { return left; };\n\
             @precedence(.merge)\nconst (_ <|> _) := fn(left: u32, right: u32) -> u32 { return left; };\n\
             const Score.(_ <|> _) := fn(left: Score, right: Score) -> Score { return left; };\n\
             const value := fn() {\n    let value := 2 * a ^^ b ^^ c <|> d + e < f;\n};\n";
        let entries = ".power = .{ higher_than = .{ .multiply }, associativity = .right }, \
             .merge = .{ lower_than = .{ .add }, higher_than = .{ .compare } }";
        let source = grouped(entries, operators);
        let database = program(&core, &[(MAIN, &source)]);
        assert_eq!(problems(&database, MAIN), []);
        assert_eq!(tree(&database, "value").as_deref(), Some("(((2 * (a ^^ (b ^^ c))) <|> (d + e)) < f)"));
    }

    #[test]
    fn a_group_graph_refuses_cycles_unknown_names_and_second_groups() {
        let core = core();
        let head = "const (_ <+> _) := fn(left: u32, right: u32) -> u32 { return left; };\n";
        let marked = |group: &str| format!("@precedence({group})\n{head}");
        for (entries, rest, at) in [
            (".tangle = .{ higher_than = .{ .multiply }, lower_than = .{ .add } }", String::new(), ".tangle ="),
            (".loop = .{ higher_than = .{ .loop } }", String::new(), ".loop ="),
            (".merge = .{ lower_than = .{ .sum } }", String::new(), ".sum"),
            (".merge = .{ higher = .{ .add } }", String::new(), "higher ="),
            (".merge = .{ associativity = .both }", String::new(), ".both"),
            (".merge = .{}, .merge = .{}", String::new(), ".merge = .{} }"),
            ("", head.to_owned(), "const (_ <+> _)"),
            ("", marked(".sum"), ".sum"),
            ("", marked("ops.sum"), "ops.sum"),
            ("", marked(".add") + &marked(".multiply").replace("const ", "pub const "), "pub const (_ <+> _)"),
        ] {
            let source = grouped(entries, &rest);
            let found = problems(&program(&core, &[(MAIN, &source)]), MAIN);
            assert_eq!((found.len(), found[0].code), (1, Code::PrecedenceInvalid), "{source}: {found:?}");
            let start = found[0].primary().expect("a primary label").span.start as usize;
            assert_eq!(start, source.rfind(at).expect("the place"), "{source}: {found:?}");
        }
    }

    #[test]
    fn imported_groups_are_qualified_and_a_missing_import_stays_silent() {
        let core = core();
        let library = grouped(".merge = .{ lower_than = .{ .add }, higher_than = .{ .compare } }", "")
            .replace("const GROUPS", "pub const GROUPS");
        let main = "scope main;\n\nconst ops := scope \"ops\";\n\n@precedence(ops.merge)\n\
             const (_ <|> _) := fn(left: b8, right: u32) -> b8 { return left; };\n\n\
             const value := fn() {\n    let value := flag <|> 1 + 2;\n};\n";
        let library_path = "/project/ops.nl";
        let database = program(&core, &[(MAIN, main), (library_path, &library.replace("scope main", "scope ops"))]);
        assert_eq!(problems(&database, MAIN), []);
        assert_eq!(tree(&database, "value").as_deref(), Some("(flag <|> (1 + 2))"));
        let missing = program(&core, &[(MAIN, main)]);
        assert_eq!(problems(&missing, MAIN), [], "the loader reports the import");
        assert_eq!(tree(&missing, "value"), None);
    }

    const PREFIX: &str = "const (+++ _) := fn(value: b8) -> b8 { return value; };\n";
    const INFIX: &str = "const (_ <+> _) := fn(left: u32, right: u32) -> u32 { return left; };\n";

    #[test]
    fn a_group_related_to_an_imported_one_bridges_nothing() {
        let core = core();
        let library = grouped(".merge = .{ lower_than = .{ .add }, higher_than = .{ .compare } }", "")
            .replace("scope main", "scope ops")
            .replace("const GROUPS", "pub const GROUPS");
        let rest = format!(
            "const ops := scope \"ops\";\n@precedence(.tight) {INFIX}\
             const value := fn() {{\n    let value := a <+> b < c;\n}};\n"
        );
        let main = grouped(".tight = .{ higher_than = .{ ops.merge } }", &rest);
        let database = program(&core, &[(MAIN, &main), ("/project/ops.nl", &library)]);
        assert_eq!(problems(&database, MAIN), []);
        assert_eq!(tree(&database, "value").as_deref(), Some("((a <+> b) < c)"));
    }

    /// An open question in `TODO.md`, so not decided by either answer.
    #[test]
    fn a_group_relating_two_imported_ones_is_not_supported_yet() {
        let source = grouped(".bridge = .{ lower_than = .{ .bit_and }, higher_than = .{ .add } }", "");
        let second = source.replace("scope main", "scope ops");
        assert_eq!(not_supported(&[(MAIN, &source)]), Some("P2"));
        // The one library's bridge is no path that allows the other's.
        assert_eq!(not_supported(&[(MAIN, &source), ("/project/ops.nl", &second)]), Some("P2"));
    }

    /// The phase that brings what building the table of `files` reaches; `None` where it is built.
    fn not_supported(files: &[(&str, &str)]) -> Option<&'static str> {
        let database = program(&core(), files);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| database.precedence_table()));
        ran.err().map(|payload| payload.downcast_ref::<harness::crash::NotSupported>().expect("not supported yet").0)
    }

    #[test]
    fn a_name_only_a_pattern_may_bind_is_not_supported_yet() {
        let marked = format!("@precedence(.merge) {INFIX}");
        let source = grouped(".merge = .{ higher_than = .{ .add } }", &marked)
            .replace("const meta := scope \"std/meta\"", "const .{ meta } := scope \"std/meta\"");
        assert_eq!(not_supported(&[(MAIN, &source)]), Some("P6"));
        let source = format!("scope main;\n\nconst .{{ ops }} := scope \"std/meta\";\n@precedence(ops.merge) {INFIX}");
        assert_eq!(not_supported(&[(MAIN, &source)]), Some("P6"));
    }

    #[test]
    fn a_bad_entry_hides_no_pair_of_other_files() {
        let library = grouped(".z = .{}", &format!("@precedence(.z) pub {INFIX}")).replace("scope main", "scope ops");
        let value = "const value := fn() {\n    let value := a <+> b + c;\n};\n";
        for entries in [".mid = .{ higher = .{ .add } }", ".mid = .{ higher_than = .{ .ad } }", "mid = .{}"] {
            let source = grouped(entries, value);
            let found = problems(&program(&core(), &[(MAIN, &source), ("/project/ops.nl", &library)]), MAIN);
            let codes: Vec<Code> = found.iter().map(|found| found.code).collect();
            assert_eq!(codes, [Code::PrecedenceInvalid, Code::ParenthesesNeeded], "`{entries}`: {found:?}");
        }
    }

    #[test]
    fn a_group_declared_twice_has_no_known_associativity() {
        let rest = format!("@precedence(.merge) {INFIX}const value := fn() {{\n    let value := a <+> b <+> c;\n}};\n");
        for entries in [".merge = .{ associativity = .none }, .merge = .{}", ".merge = .{}, .merge = .{}"] {
            let database = program(&core(), &[(MAIN, &grouped(entries, &rest))]);
            let found = problems(&database, MAIN);
            assert_eq!(found.len(), 1, "`{entries}`: {found:?}");
            assert_eq!(tree(&database, "value"), None);
        }
    }

    #[test]
    fn a_failed_import_silences_what_it_may_have_declared() {
        let core = core();
        for expression in ["+++a == b", "a+++ == b", "+++a!!", "a <+> b + c"] {
            let source = format!("{}const gone := scope \"gone\";\n{INFIX}", function(expression));
            let database = program(&core, &[(MAIN, &source)]);
            assert_eq!(problems(&database, MAIN), [], "the loader reports the import, `{expression}`");
            assert_eq!(tree(&database, "value"), None, "`{expression}` may group either way");
        }
    }

    #[test]
    fn a_bad_literal_entry_is_one_error_and_the_rest_is_read() {
        let core = core();
        let marks = |group: &str| {
            format!(
                "@precedence(.{group}) {INFIX}const value := fn() {{\n    let one := a <+> b < c;\n    \
                 let two := a <+> b <+> c;\n}};\n"
            )
        };
        let after = ".after = .{ higher_than = .{ .compare } }";
        for (entry, group, folds) in [
            (".bad = .{ higher = .{ .add } }", "after", true),
            (".bad = .{ higher = .{ .add } }", "bad", false),
            (".bad = .{ associativity = .both }", "bad", false),
            (".bad = .{ higher_than = .{ .sum } }", "after", true),
            (".bad = 7", "bad", false),
            ("7", "after", true),
            // The entry's name does not read, so any name may be the one it hides.
            ("bad = .{}", "bad", false),
            // A group placed by the unread one is placed as little as it.
            (".bad = .{ higher = .{ .compare } }, .near = .{ higher_than = .{ .bad } }", "near", false),
        ] {
            let database = program(&core, &[(MAIN, &grouped(&format!("{entry}, {after}"), &marks(group)))]);
            let found = problems(&database, MAIN);
            assert_eq!((found.len(), found[0].code), (1, Code::PrecedenceInvalid), "`{entry}`, {group}: {found:?}");
            let main = database.file(std::path::Path::new(MAIN)).expect("main.nl is held");
            let declaration = *database.file_summary(main).declarations.last().expect("a declaration");
            let chains = database.expression_fold(declaration).chains.clone();
            assert_eq!(chains[0].root.is_some(), folds, "`{entry}`, {group}");
        }
    }

    #[test]
    fn a_symbol_has_one_group_in_every_fixity() {
        let core = core();
        let infix = INFIX.replace("<+>", "+++");
        let marked = format!("scope main;\n@precedence(.not) {PREFIX}@precedence(.add) {infix}");
        let found = problems(&program(&core, &[(MAIN, &marked)]), MAIN);
        assert_eq!((found.len(), found[0].code), (1, Code::PrecedenceInvalid), "{found:?}");
        assert!(found[0].message.contains("core.not") && found[0].message.contains("core.add"), "{found:?}");
        let ungrouped = format!("scope main;\n{PREFIX}@precedence(.add) {infix}");
        assert_eq!(problems(&program(&core, &[(MAIN, &ungrouped)]), MAIN), [], "a prefix may join no group");
    }

    #[test]
    fn a_fix_is_certain_only_when_one_extent_parses() {
        let core = core();
        for (chain, certain) in [
            ("a == not b", true),
            ("a == not not b", true),
            ("a + c == not -b", true),
            ("n.. * x", true),
            ("n.. * x + y", true),
            ("a == not b and c", false),
            ("a == not b < c", false),
            ("a * ..not b", false),
            ("a * ..not b and c", false),
            ("a + n.. * x", false),
            ("-n.. * x", false),
            ("n.. * x < y < z", false),
            ("a & m == 0", false),
            ("a==-1", true),
            ("a==-1 == b", false),
            ("a&&b", false),
            ("a**b", false),
            ("x=-1", false),
            ("x=-1;", true),
            ("x=&y;", true),
            ("x=-1 < 2 < 3;", false),
            // A whole statement that compares says nothing, and `<-` sends elsewhere.
            ("x<-1", true),
            ("x<-1;", false),
            ("Point.{ x=-1 }", true),
            ("Point.{ .y = 1, .x=-1 }", true),
            ("f(x=-1)", false),
            ("with clock=&other { }", true),
            ("if x=-1 { }", false),
        ] {
            let source = match chain.ends_with(';') {
                true => format!("scope main;\n\nconst value := fn() {{\n    {chain}\n}};\n"),
                false => function(chain),
            };
            let found = problems(&program(&core, &[(MAIN, &source)]), MAIN);
            assert_eq!(found.len(), 1, "`{chain}`: {found:?}");
            let every = found[0].edits.iter().all(|edit| edit.applicability == Applicability::Certain);
            assert_eq!((every, found[0].edits.is_empty()), (certain, false), "`{chain}`: {found:?}");
            if certain {
                let repaired = fixed(&source, &found[0]);
                assert_eq!(problems(&program(&core, &[(MAIN, &repaired)]), MAIN), [], "`{repaired}` folds");
            }
        }
    }

    #[test]
    fn a_mark_leaves_a_symbol_the_prelude_declares_without_a_group() {
        let library = "scope ops;\n\n@precedence(.add) pub const Vector.(- _) := fn(value: Vector) -> Vector { \
                       return value; };\n";
        let database = program(&core(), &[(MAIN, &function("-a * b")), ("/project/ops.nl", library)]);
        let found = problems(&database, "/project/ops.nl");
        assert_eq!(found.iter().map(|found| found.code).collect::<Vec<_>>(), [Code::PrecedenceInvalid], "{found:?}");
        let start = found[0].primary().expect("a primary label").span.start as usize;
        assert!(library[start..].starts_with(".add"), "at the mark: {found:?}");
        let other = &found[0].labels[1];
        let core_file =
            database.diagnostic_file(database.file(Path::new("/project/ops.nl")).expect("loaded"), other.span.file);
        assert_eq!(database.path(core_file), Path::new(CORE), "the prelude's declaration is labelled in its own file");
        let declared = &core()[other.span.start as usize..];
        assert!(declared.lines().next().is_some_and(|line| line.contains("(- _)")), "at the declaration: {found:?}");
        assert_eq!(problems(&database, MAIN), []);
        assert_eq!(tree(&database, "value").as_deref(), Some("((-a) * b)"));
    }

    #[test]
    fn a_failed_meta_import_hides_the_groups_of_its_file() {
        let library = grouped(".merge = .{ higher_than = .{ .add } }", &format!("@precedence(.merge) {INFIX}"))
            .replace("scope main", "scope ops")
            .replace("const GROUPS", "pub const GROUPS");
        let main = "const ops := scope \"ops\";\n@precedence(ops.merge) const (_ <-> _) := fn(left: u32, right: u32) \
                    -> u32 { return left; };\nconst value := fn() {\n    let value := a <+> b <-> c + d;\n};\n";
        let source = grouped(".own = .{ higher_than = .{ ops.merge } }", main);
        for (from, to) in
            [("\"std/meta\"", "\"std/metta\""), ("const meta :=", "const mata :="), ("meta.precedence", "precedence")]
        {
            let library = library.replace(from, to);
            let database = program(&core(), &[(MAIN, &source), ("/project/ops.nl", &library)]);
            assert_eq!(problems(&database, "/project/ops.nl"), [], "the failed name is the one error, `{to}`");
            assert_eq!(problems(&database, MAIN), [], "`{to}`");
            assert_eq!(tree(&database, "value"), None);
        }
        // A declared name is no failed one: what the literal seems to declare is missing aloud.
        let library = library.replace("const meta :=", "const meta := 1;\nconst mata :=");
        let found = problems(&program(&core(), &[(MAIN, &source), ("/project/ops.nl", &library)]), "/project/ops.nl");
        assert_eq!(found.len(), 1, "{found:?}");
    }

    #[test]
    fn an_import_cycle_places_groups_on_each_others() {
        let library = grouped(".x = .{ higher_than = .{ main.g } }", "const main := scope \"main\";\n")
            .replace("scope main;", "scope ops;")
            .replace("const GROUPS", "pub const GROUPS");
        let entries = ".g = .{ higher_than = .{ .add } }, .k = .{ higher_than = .{ ops.x } }";
        let rest = format!(
            "const ops := scope \"ops\";\n@precedence(.k) {INFIX}const value := fn() {{\n    let value := a + b <+> c;\n\
             }};\n"
        );
        let source = grouped(entries, &rest).replace("const GROUPS", "pub const GROUPS");
        let database = program(&core(), &[(MAIN, &source), ("/project/ops.nl", &library)]);
        assert_eq!(problems(&database, MAIN), []);
        assert_eq!(tree(&database, "value").as_deref(), Some("(a + (b <+> c))"));
    }

    #[test]
    fn a_misspelt_relation_hides_the_pairs_it_may_join() {
        let rest = |chain: &str| {
            let second = INFIX.replace("<+>", "<->");
            format!(
                "@precedence(.w) {INFIX}@precedence(.z) {second}const value := fn() {{\n    let value := {chain};\n}};\n"
            )
        };
        for (relations, chain, errors) in [
            ("higher_than = .{ .z }, lower_than = .{ .ww }", "a <+> b <-> c", 1),
            ("lower_than = .{ .w }, higher_than = .{ .zz }", "a <+> b <-> c", 1),
            ("lower_than = .{ .z }, higher_than = .{ .ww }", "a <+> b <-> c", 1),
            ("higher_than = .{ .z }, lower_than = .{ .w } }, nameless = .{", "a <+> b <-> c", 1),
            // Nothing the missing relation adds is above `.z` and `.w` both, nor joins two of the prelude's.
            ("lower_than = .{ .ww }", "a <+> b <-> c", 2),
            ("higher_than = .{ .z }, lower_than = .{ .ww }", "a & b == c", 2),
        ] {
            let entries = format!(".z = .{{}}, .w = .{{}}, .mid = .{{ {relations} }}");
            let found = problems(&program(&core(), &[(MAIN, &grouped(&entries, &rest(chain)))]), MAIN);
            assert_eq!(found.len(), errors, "`{relations}`, `{chain}`: {found:?}");
        }
    }

    #[test]
    fn an_operator_bound_to_a_named_function_joins_its_group() {
        let rest = "const join := fn(left: u32, right: u32) -> u32 { return left; };\n@precedence(.add) \
                    const (_ <+> _) := join;\nconst value := fn() {\n    let value := a <+> b * c;\n};\n";
        let database = program(&core(), &[(MAIN, &format!("scope main;\n\n{rest}"))]);
        assert_eq!(problems(&database, MAIN), []);
        assert_eq!(tree(&database, "value").as_deref(), Some("(a <+> (b * c))"));
        let unmarked = "scope main;\n\nconst (_ <+> _) := join;\n";
        assert_eq!(problems(&program(&core(), &[(MAIN, unmarked)]), MAIN).len(), 1, "an infix joins a group");
    }

    #[test]
    fn a_body_edit_leaves_the_table() {
        let core = core();
        let mut database = program(&core, &[(MAIN, &function("a + b * c"))]);
        let before = database.precedence_table();
        let hits = |database: &Database| {
            let known = database.cache_hits();
            let table = database.precedence_table();
            (database.cache_hits() - known, table)
        };
        assert_eq!(tree(&database, "value").as_deref(), Some("(a + (b * c))"));
        database.apply_edit(&[PathBuf::from(MAIN)], vec![SourceText::read(function("a * b + c").into_bytes())]);
        assert_eq!(tree(&database, "value").as_deref(), Some("((a * b) + c)"));
        let (hit, after) = hits(&database);
        assert!(hit == 1 && Arc::ptr_eq(&before, &after), "the table is the one built before the edit");
    }

    #[test]
    fn a_long_chain_folds_without_recursion() {
        let core = core();
        let chain = vec!["a"; 20_000].join(" + ");
        let database = program(&core, &[(MAIN, &function(&chain))]);
        let text = tree(&database, "value").expect("the chain folds");
        assert!(text.ends_with(" + a) + a)"));
    }
}
