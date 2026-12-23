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

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use harness::log::Level;

use crate::check::{self, Db};
use crate::database::{self as queries, Declaration, DeclarationKind, DeclarationSyntax, Program, SourceFile};
use crate::diagnostic::{Applicability, Code, Diagnostic, FileId, Span};
use crate::loader;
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
        let texts: Vec<(TokenKind, &str)> = inner
            .map(TokenIndex)
            .filter(|&token| !tokens.kind(token).is_trivia())
            .map(|token| (tokens.kind(token), self.token(token)))
            .collect();
        let symbol = |(kind, text): (TokenKind, &'syntax str)| {
            matches!(
                kind,
                TokenKind::Symbol | TokenKind::And | TokenKind::Or | TokenKind::Not | TokenKind::In | TokenKind::Is
            )
            .then_some(text)
        };
        match texts.as_slice() {
            [(_, "_"), operator, (_, "_")] => Some((symbol(*operator)?, Fixity::Infix)),
            [(_, "_"), operator] => Some((symbol(*operator)?, Fixity::Postfix)),
            [operator, (_, "_")] => Some((symbol(*operator)?, Fixity::Prefix)),
            _ => None,
        }
    }

    /// The `key = value` items of `.{ ... }`; `Err` at the first node that is none.
    fn pairs(&self, literal: NodeIndex) -> Result<Vec<(NodeIndex, NodeIndex)>, NodeIndex> {
        self.items(literal)?
            .into_iter()
            .map(|item| {
                let mut children = self.tree.children(item);
                match (children.next(), children.next(), children.next(), children.next()) {
                    (Some(key), Some(operator), Some(value), None)
                        if self.tree.kind(item) == NodeKind::Chain && self.first(operator) == "=" =>
                    {
                        Ok((key, value))
                    }
                    _ => Err(item),
                }
            })
            .collect()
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

    fn import(&self, name: &str) -> Option<&ImportBinding> {
        self.imports.iter().find(|import| self.text_of(import.name) == name)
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

    fn head_read(&mut self, view: &View<'_>, declaration: Declaration, node: NodeIndex) {
        let name = view.tree.slot(node, 0).and_then(|name| match view.tree.kind(name) {
            NodeKind::MemberOperator => view.tree.slot(name, 1),
            NodeKind::OperatorName => Some(name),
            _ => None,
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

    /// The groups of a constant whose value is `meta.precedence_groups(.{ ... })`, `meta` binding `std/meta`.
    fn groups_read(&mut self, view: &View<'_>, declaration: Declaration, node: NodeIndex, public: bool) {
        let tree = view.tree;
        let Some(call) = tree.slot(node, 2).filter(|&value| tree.kind(value) == NodeKind::Call) else { return };
        let Some(callee) = tree.slot(call, 0).filter(|&callee| tree.kind(callee) == NodeKind::Member) else { return };
        let from_meta = tree
            .slot(callee, 0)
            .filter(|&object| tree.kind(object) == NodeKind::Identifier)
            .and_then(|object| self.import(view.first(object)))
            .is_some_and(|import| self.text_of(import.path) == META_PATH);
        if !from_meta || view.last(callee) != GROUPS_FUNCTION {
            return;
        }
        let arguments: Vec<NodeIndex> = tree.slot(call, 1).into_iter().flat_map(|list| tree.children(list)).collect();
        let read = match arguments.as_slice() {
            [literal] => self.literal_read(view, declaration, *literal, public),
            _ => Err(call),
        };
        if let Err(node) = read {
            let message = "a group literal is read without running code: \
                           `.{ .name = .{ higher_than = .{ .group }, lower_than = .{ .group }, \
                           associativity = .none } }`";
            self.problems.push(Problem {
                place: Place { declaration, span: view.span(node) },
                label: "not read",
                message: message.to_owned(),
                other: None,
            });
        }
    }

    /// Reads the literal's entries; `Err` at the first node that is not of its shape, the entries before it kept.
    fn literal_read(
        &mut self,
        view: &View<'_>,
        declaration: Declaration,
        literal: NodeIndex,
        public: bool,
    ) -> Result<(), NodeIndex> {
        for (key, value) in view.pairs(literal)? {
            if view.tree.kind(key) != NodeKind::EnumLiteral {
                return Err(key);
            }
            let group = self.groups.len() as u32;
            let name = text_push(&mut self.text, view.last(key));
            let place = Place { declaration, span: view.span(key) };
            self.groups.push(GroupEntry { name, place, associativity: Associativity::Left, public });
            for (field, value) in view.pairs(value)? {
                let higher = match view.first(field) {
                    "higher_than" => true,
                    "lower_than" => false,
                    "associativity" if view.tree.kind(value) == NodeKind::EnumLiteral => {
                        self.groups[group as usize].associativity = match view.last(value) {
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
                    self.relations.push(RelationEntry { group, higher, target });
                }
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
    let copies = |kind: DeclarationKind, operators: bool| {
        summary
            .entries
            .iter()
            .zip(&summary.declarations)
            .filter(move |(entry, _)| entry.kind == kind && (entry.name[0] == entry.name[1]) == operators)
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
    for (entry, _, syntax, node) in copies(DeclarationKind::Import, false) {
        let view = View::new(&syntax);
        let path = view.tree.slot(node, 2).and_then(|import| view.tree.slot(import, 0));
        let path = path.map_or("", |path| view.first(path).trim_matches('"'));
        let name = text_push(&mut read.text, summary.text_of(entry.name));
        let path = text_push(&mut read.text, path);
        read.imports.push(ImportBinding { name, path });
    }
    for (entry, declaration, syntax, node) in copies(DeclarationKind::Constant, false) {
        read.groups_read(&View::new(&syntax), declaration, node, entry.public);
    }
    for (_, declaration, syntax, node) in copies(DeclarationKind::Function, true) {
        read.head_read(&View::new(&syntax), declaration, node);
    }
    read
}

// ---------------------------------------------------------------------------------------------------------- the table

/// A group of the program by its index in `PrecedenceTable::groups`, or one of the four below.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct GroupId(u32);

impl GroupId {
    /// The group of an operator that joined none: tighter than every group, R-269.
    const TIGHTEST: Self = Self(u32::MAX);
    /// `=` and the compound assignments: looser than every group.
    const ASSIGNMENT: Self = Self(u32::MAX - 1);
    /// A group a failed file, import or mark hides: no comparison with it says anything.
    const UNKNOWN: Self = Self(u32::MAX - 2);
}
const _: () = assert!(size_of::<GroupId>() == 4);

/// A declared group, its name and its scope's stated name in `PrecedenceTable::text`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Group {
    name: TextRange,
    scope: TextRange,
    associativity: Associativity,
}
const _: () = assert!(size_of::<Group>() == 20);

/// A symbol of one fixity and its group, sorted by both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct SymbolEntry {
    symbol: TextRange,
    fixity: Fixity,
    group: GroupId,
}
const _: () = assert!(size_of::<SymbolEntry>() == 16);

/// How one group stands to another.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Order {
    Tighter,
    Looser,
    Same,
    /// No path between them.
    Unrelated,
    Unknown,
}

/// The groups of the program, tighter than which each is, and every operator symbol's group.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct PrecedenceTable {
    groups: Vec<Group>,
    tighter: Reach,
    symbols: Vec<SymbolEntry>,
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

    /// The group of a declared symbol, `None` when nothing declares it in this fixity.
    fn symbol_group(&self, symbol: &str, fixity: Fixity) -> Option<GroupId> {
        let key = (fixity as u32, symbol);
        let found =
            self.symbols.binary_search_by(|entry| (entry.fixity as u32, self.text_of(entry.symbol)).cmp(&key)).ok()?;
        Some(self.symbols[found].group)
    }

    fn associativity(&self, group: GroupId) -> Associativity {
        match group {
            GroupId::TIGHTEST | GroupId::UNKNOWN => Associativity::Right,
            GroupId::ASSIGNMENT => Associativity::None,
            GroupId(index) => self.groups[index as usize].associativity,
        }
    }

    fn order(&self, left: GroupId, right: GroupId) -> Order {
        match (left, right) {
            (GroupId::UNKNOWN, _) | (_, GroupId::UNKNOWN) => Order::Unknown,
            _ if left == right => Order::Same,
            (GroupId::TIGHTEST, _) | (_, GroupId::ASSIGNMENT) => Order::Tighter,
            (GroupId::ASSIGNMENT, _) | (_, GroupId::TIGHTEST) => Order::Looser,
            (GroupId(left), GroupId(right)) if self.tighter.has(left as usize, right as usize) => Order::Tighter,
            (GroupId(left), GroupId(right)) if self.tighter.has(right as usize, left as usize) => Order::Looser,
            _ => Order::Unrelated,
        }
    }

    /// The group as a message writes it, under its scope's stated name, R-269.
    fn group_name(&self, group: GroupId) -> String {
        match group {
            GroupId::TIGHTEST => "no group, which binds tighter than every group".to_owned(),
            GroupId::ASSIGNMENT => "the assignments".to_owned(),
            GroupId::UNKNOWN => "an unknown group".to_owned(),
            GroupId(index) => {
                let group = self.groups[index as usize];
                format!("`{}.{}`", self.text_of(group.scope), self.text_of(group.name))
            }
        }
    }
}

/// Joins the files' groups and heads into the table.
struct TableBuilder<'files> {
    files: &'files [Arc<FilePrecedence>],
    /// The file each import of each file names: `None` when the program does not hold it.
    imported: Vec<Vec<Option<usize>>>,
    /// The first file is the prelude, whose groups every file sees.
    has_prelude: bool,
    /// Each group's index by its file and name.
    by_name: BTreeMap<(usize, &'files str), usize>,
    /// Each group's file and entry.
    entries: Vec<(usize, GroupEntry)>,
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
            if self.has_prelude && files[0].broken {
                return None;
            }
            format!("no precedence group is named `{written}` here or in `std/core`")
        } else {
            match read.imports.iter().position(|import| read.text_of(import.name) == qualifier) {
                None => format!("no scope named `{qualifier}` is imported here"),
                Some(import) => {
                    let target = self.imported[file][import].filter(|&target| !files[target].broken)?;
                    match self.by_name.get(&(target, written)) {
                        Some(&group) if self.entries[group].1.public => return Some(group),
                        Some(_) => format!("the literal declaring `{qualifier}.{written}` is not `pub`"),
                        None => format!("`{qualifier}` declares no precedence group `{written}`"),
                    }
                }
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
                    let message = format!("this scope declares the precedence group `{name}` twice");
                    self.problem(entry.place, "declared again", message, Some(other));
                    continue;
                }
                self.by_name.insert((file, name), self.entries.len());
                self.entries.push((file, *entry));
                let name = text_push(&mut self.table.text, name);
                self.table.groups.push(Group { name, scope, associativity: entry.associativity });
            }
        }
    }

    /// Adds every relation that closes no cycle, each group's first one that would an error at the group.
    fn relations_join(&mut self) {
        let files = self.files;
        let mut tighter = Reach::new(self.entries.len());
        let mut edges: Vec<[usize; 2]> = Vec::new();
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
                let Some(target) = self.resolve(file, relation.target) else { continue };
                let [from, to] = if relation.higher { [own, target] } else { [target, own] };
                if from == to || tighter.has(to, from) {
                    let message =
                        format!("the precedence group `{name}` closes a cycle: it would bind tighter than itself");
                    self.problem(entry.place, "closes the cycle", message, Some(relation.target.place));
                    refused = Some(own);
                    continue;
                }
                tighter.add(from, to);
                edges.push([from, to]);
            }
        }
        self.imported_pairs_check(&tighter, &edges);
        self.table.tighter = tighter;
    }

    /// A library's group may stand between two imported ones and never relate two that no path joined, R-269. Whether
    /// that is an error or a relation of the declaring file alone is a question in `TODO.md`, and libraries' groups
    /// are P2's, so such a group ends the run there.
    fn imported_pairs_check(&self, tighter: &Reach, edges: &[[usize; 2]]) {
        for file in
            (usize::from(self.has_prelude)..self.files.len()).filter(|&file| !self.files[file].groups.is_empty())
        {
            let mut without = Reach::new(self.entries.len());
            for &[from, to] in edges {
                if self.entries[from].0 != file && self.entries[to].0 != file {
                    without.add(from, to);
                }
            }
            let imported = |group: &usize| self.entries[*group].0 != file;
            let related = (0..self.entries.len()).filter(imported).any(|from| {
                (0..self.entries.len()).filter(imported).any(|to| tighter.has(from, to) && !without.has(from, to))
            });
            if related {
                harness::not_supported("P2");
            }
        }
    }

    /// One group per symbol and fixity, R-269: the first a declaration names, a declaration naming another an error,
    /// and an infix symbol none of whose declarations names one an error at the first.
    fn symbols_join(&mut self) {
        let files = self.files;
        let mut symbols: BTreeMap<(u32, &str), (OperatorHead, Option<GroupId>)> = BTreeMap::new();
        for (file, read) in files.iter().enumerate() {
            for head in &read.heads {
                let symbol = read.text_of(head.symbol);
                let group = match head.group {
                    HeadGroup::Unmarked => None,
                    HeadGroup::Malformed => Some(GroupId::UNKNOWN),
                    HeadGroup::Named(name) => {
                        Some(self.resolve(file, name).map_or(GroupId::UNKNOWN, |group| GroupId(group as u32)))
                    }
                };
                let (first, joined) = symbols.entry((head.fixity as u32, symbol)).or_insert((*head, None));
                match (*joined, group) {
                    (None | Some(GroupId::UNKNOWN), Some(_)) => (*first, *joined) = (*head, group),
                    (Some(known), Some(second)) if second != GroupId::UNKNOWN && known != second => {
                        let other = first.place;
                        let message = format!(
                            "`{symbol}` joins {} here and {} in another declaration; a symbol has one group in the \
                             whole program",
                            self.table.group_name(second),
                            self.table.group_name(known)
                        );
                        self.problem(head.place, "a second group", message, Some(other));
                    }
                    _ => {}
                }
            }
        }
        for ((_, symbol), (head, group)) in symbols {
            if group.is_none() && head.fixity == Fixity::Infix && !ASSIGNMENTS.contains(&symbol) {
                let message = format!("the infix operator `{symbol}` joins no precedence group: `@precedence(.add)`");
                self.problem(head.place, "names no group", message, None);
            }
            let ungrouped = if head.fixity == Fixity::Infix { GroupId::UNKNOWN } else { GroupId::TIGHTEST };
            let symbol = text_push(&mut self.table.text, symbol);
            let group = group.unwrap_or(ungrouped);
            self.table.symbols.push(SymbolEntry { symbol, fixity: head.fixity, group });
        }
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
    let import_find = |path: &str| {
        let path = loader::import_resolve(program.layout(db), path).ok()?;
        positions.get(path.as_path()).copied()
    };
    let imported: Vec<Vec<Option<usize>>> = files
        .iter()
        .map(|read| read.imports.iter().map(|import| import_find(read.text_of(import.path))).collect())
        .collect();
    let mut builder = TableBuilder {
        files: &files,
        has_prelude: prelude.is_some(),
        by_name: BTreeMap::new(),
        entries: Vec::new(),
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
    harness::log!(Level::Debug, "fold.table", table.groups.len() as u64, table.symbols.len() as u64);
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

/// An operator with its group: on the stack, one whose right operand is still open.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Pending {
    operator: NodeIndex,
    group: GroupId,
    prefix: bool,
}
const _: () = assert!(size_of::<Pending>() == 12);

struct Folder<'fold> {
    view: View<'fold>,
    table: &'fold PrecedenceTable,
    /// The open operators, each looser than the one above it, or of its group where that folds from the right.
    pending: Vec<Pending>,
    /// The operands no closed operator took, the last one the operand just read.
    operands: Vec<FoldRef>,
    folded: FoldedChains,
}

/// `expression_fold`'s body: every chain of the copy folded by the table, nested chains each on its own.
pub fn chains_fold(syntax: &DeclarationSyntax, table: &PrecedenceTable) -> FoldedChains {
    let mut folder = Folder {
        view: View::new(syntax),
        table,
        pending: Vec::new(),
        operands: Vec::new(),
        folded: FoldedChains::default(),
    };
    for index in (0..syntax.tree.count()).filter(|&index| syntax.tree.kinds[index as usize] == NodeKind::Chain) {
        let chain = NodeIndex(index);
        let start = folder.folded.nodes.len();
        let root = folder.chain_fold(chain);
        if root.is_none() {
            folder.folded.nodes.truncate(start);
        }
        folder.folded.chains.push(FoldedChain { chain, root });
    }
    harness::counter!("fold.chains", folder.folded.chains.len() as u64);
    harness::counter!("fold.nodes", folder.folded.nodes.len() as u64);
    folder.folded
}

impl Folder<'_> {
    /// Folds one chain; `None` once it is an error, or for a list the parser recovered from, reported by it.
    fn chain_fold(&mut self, chain: NodeIndex) -> Option<FoldRef> {
        self.pending.clear();
        self.operands.clear();
        let tree = self.view.tree;
        let mut operand_next = true;
        // The grouped postfix the last operand ends in, exposed to the infix after it.
        let mut postfix = None;
        for (position, child) in tree.children(chain).enumerate() {
            let fixity = (tree.kind(child) == NodeKind::Operator).then(|| Fixity::from_word(tree.data(child)[0]));
            match (operand_next, fixity) {
                (true, None | Some(Fixity::Nullary)) => {
                    self.operands.push(FoldRef(child.0));
                    operand_next = false;
                }
                (true, Some(Fixity::Prefix)) => self.prefix_open(chain, position, child)?,
                (false, Some(Fixity::Postfix)) => postfix = Some(self.postfix_close(child)?),
                (false, Some(Fixity::Infix)) => {
                    self.infix_open(child, postfix.take())?;
                    operand_next = true;
                }
                _ => return None,
            }
        }
        if operand_next {
            return None;
        }
        while let Some(open) = self.pending.pop() {
            self.close(open)?;
        }
        self.operands.pop()
    }

    /// The group of a prefix or postfix operator, tightest when none is declared, which the checker reports.
    fn unary_group(&self, operator: NodeIndex, fixity: Fixity) -> GroupId {
        let symbol = self.view.first(operator);
        if fixity == Fixity::Prefix && BUILT_IN_PREFIXES.contains(&symbol) {
            return GroupId::TIGHTEST;
        }
        self.table.symbol_group(symbol, fixity).unwrap_or(GroupId::TIGHTEST)
    }

    /// Gives an open operator the last operand as its right one, and an infix the one before as its left.
    fn close(&mut self, open: Pending) -> Option<()> {
        let right = self.operands.pop()?;
        let left = if open.prefix { FoldRef::ABSENT } else { self.operands.pop()? };
        self.node_push(FoldNode { operator: open.operator, left, right });
        Some(())
    }

    fn node_push(&mut self, node: FoldNode) {
        self.operands.push(FoldRef::operator(self.folded.nodes.len()));
        self.folded.nodes.push(node);
    }

    fn prefix_open(&mut self, chain: NodeIndex, position: usize, operator: NodeIndex) -> Option<()> {
        let group = self.unary_group(operator, Fixity::Prefix);
        let next = Pending { operator, group, prefix: true };
        if let Some(&open) = self.pending.last() {
            match self.table.order(open.group, group) {
                Order::Looser => {}
                Order::Same if self.table.associativity(group) != Associativity::None => {}
                Order::Same => return self.error_no_chain(operator),
                Order::Tighter => {
                    let grouped = self.prefix_extent(chain, position, next);
                    return self.error_exposed(next, open, grouped);
                }
                Order::Unrelated => {
                    let grouped = self.prefix_extent(chain, position, next);
                    return self.error_unrelated(open, next, grouped);
                }
                Order::Unknown => return None,
            }
        }
        self.pending.push(next);
        Some(())
    }

    /// Closes every open operator that takes the last operand before `next` does.
    fn settle(&mut self, next: Pending) -> Option<()> {
        while let Some(&open) = self.pending.last() {
            match self.table.order(open.group, next.group) {
                Order::Tighter => {}
                Order::Looser => break,
                Order::Same => match self.table.associativity(next.group) {
                    Associativity::Left => {}
                    Associativity::Right => break,
                    Associativity::None => return self.error_no_chain(next.operator),
                },
                Order::Unrelated => {
                    self.pending.pop();
                    self.close(open)?;
                    let grouped = self.operand_span();
                    return self.error_unrelated(open, next, grouped);
                }
                Order::Unknown => return None,
            }
            self.pending.pop();
            self.close(open)?;
        }
        Some(())
    }

    fn postfix_close(&mut self, operator: NodeIndex) -> Option<Pending> {
        let next = Pending { operator, group: self.unary_group(operator, Fixity::Postfix), prefix: false };
        self.settle(next)?;
        let left = self.operands.pop()?;
        self.node_push(FoldNode { operator, left, right: FoldRef::ABSENT });
        Some(next)
    }

    fn infix_open(&mut self, operator: NodeIndex, postfix: Option<Pending>) -> Option<()> {
        let symbol = self.view.first(operator);
        let group = match self.table.symbol_group(symbol, Fixity::Infix) {
            _ if ASSIGNMENTS.contains(&symbol) => GroupId::ASSIGNMENT,
            Some(group) => group,
            None if self.table.incomplete => GroupId::UNKNOWN,
            None => return self.error_undeclared(operator),
        };
        let next = Pending { operator, group, prefix: false };
        if let Some(postfix) = postfix {
            match self.table.order(postfix.group, group) {
                Order::Tighter => {}
                Order::Same if self.table.associativity(group) != Associativity::None => {}
                Order::Same => return self.error_no_chain(operator),
                Order::Looser => return self.error_exposed(postfix, next, self.operand_span()),
                Order::Unrelated => return self.error_unrelated(postfix, next, self.operand_span()),
                Order::Unknown => return None,
            }
        }
        self.settle(next)?;
        self.pending.push(next);
        Some(())
    }

    fn operand_span(&self) -> TextRange {
        self.operands.last().map_or([0, 0], |&operand| self.folded.span(self.view.tree, operand))
    }

    /// The bytes of the prefix at `position` and what it would take in parentheses of its own: up to the first
    /// operator after it that does not bind tighter.
    fn prefix_extent(&self, chain: NodeIndex, position: usize, prefix: Pending) -> TextRange {
        let tree = self.view.tree;
        let [start, mut end] = self.view.span(prefix.operator);
        for child in tree.children(chain).skip(position + 1) {
            if tree.kind(child) == NodeKind::Operator {
                let fixity = Fixity::from_word(tree.data(child)[0]);
                let group = match fixity {
                    Fixity::Infix => self.table.symbol_group(self.view.first(child), fixity),
                    Fixity::Postfix => Some(self.unary_group(child, fixity)),
                    Fixity::Prefix | Fixity::Nullary => Some(GroupId::TIGHTEST),
                };
                if group.is_none_or(|group| self.table.order(group, prefix.group) != Order::Tighter) {
                    break;
                }
            }
            end = self.view.span(child)[1];
        }
        [start, end]
    }

    // Each of the four gives the chain its one diagnostic and ends its fold.

    fn error<Folded>(&mut self, diagnostic: Diagnostic) -> Option<Folded> {
        self.folded.diagnostics.push(diagnostic);
        None
    }

    fn operator_span(&self, operator: NodeIndex) -> Span {
        let [start, end] = self.view.span(operator);
        Span::new(FileId(0), start, end)
    }

    /// Two operators whose groups no path joins; `grouped` is the tree the fix parenthesizes, one of the two readings.
    fn error_unrelated<Folded>(&mut self, open: Pending, next: Pending, grouped: TextRange) -> Option<Folded> {
        let (left, right) = (self.view.first(open.operator), self.view.first(next.operator));
        let message = format!("`{left}` and `{right}` have no order between them; one needs parentheses");
        let names = [open, next].map(|pending| format!("joins {}", self.table.group_name(pending.group)));
        let [open_name, next_name] = names;
        let diagnostic = Diagnostic::error(Code::ParenthesesNeeded, message)
            .with_primary(self.operator_span(next.operator), next_name)
            .with_secondary(self.operator_span(open.operator), open_name)
            .with_help(format!("group `{}` first, or parenthesize the other", self.view.text(grouped[0]..grouped[1])));
        self.error(parenthesized(diagnostic, Applicability::Suggested, grouped))
    }

    /// A grouped prefix right of a tighter operator, or a grouped postfix left of one: `a == not b`, `n.. * x`.
    fn error_exposed<Folded>(&mut self, unary: Pending, tighter: Pending, grouped: TextRange) -> Option<Folded> {
        let (symbol, beside) = (self.view.first(unary.operator), self.view.first(tighter.operator));
        let side = if unary.prefix { "right" } else { "left" };
        let message = format!("`{symbol}` binds looser than `{beside}` and stands {side} of it; it needs parentheses");
        let diagnostic = Diagnostic::error(Code::ParenthesesNeeded, message)
            .with_primary(self.operator_span(unary.operator), format!("joins {}", self.table.group_name(unary.group)))
            .with_secondary(
                self.operator_span(tighter.operator),
                format!("joins {}", self.table.group_name(tighter.group)),
            )
            .with_help(format!("group `{}`", self.view.text(grouped[0]..grouped[1])));
        self.error(parenthesized(diagnostic, Applicability::Certain, grouped))
    }

    /// A second operator of a group whose `associativity` is `.none`.
    fn error_no_chain<Folded>(&mut self, operator: NodeIndex) -> Option<Folded> {
        let symbol = self.view.first(operator);
        let message = format!("`{symbol}` does not chain: its group is `associativity = .none`; parenthesize one pair");
        let span = self.operator_span(operator);
        self.error(Diagnostic::error(Code::ChainInvalid, message).with_primary(span, "a second operator"))
    }

    /// An infix run no scope declares, R-257. One written unspaced that is an infix and a prefix, `x=-1`, gets the
    /// spaces that make it both.
    fn error_undeclared<Folded>(&mut self, operator: NodeIndex) -> Option<Folded> {
        let symbol = self.view.first(operator);
        let tokens = &self.view.tree.tokens;
        let token = self.view.tree.main_token(operator);
        let message = format!("no scope declares an infix operator `{symbol}`");
        let span = self.operator_span(operator);
        let mut diagnostic = Diagnostic::error(Code::OperatorUnknown, message).with_primary(span, "this operator");
        let unspaced = token.0 > 0 && !tokens.kind(TokenIndex(token.0 - 1)).is_trivia();
        let number_next = tokens.kind(TokenIndex(token.0 + 1)) == TokenKind::Number;
        let split = (1..symbol.len()).rev().filter_map(|at| symbol.split_at_checked(at)).find(|&(infix, prefix)| {
            let infix_known = ASSIGNMENTS.contains(&infix) || self.table.symbol_group(infix, Fixity::Infix).is_some();
            infix_known
                && (BUILT_IN_PREFIXES.contains(&prefix)
                    || (prefix == "-" && number_next)
                    || self.table.symbol_group(prefix, Fixity::Prefix).is_some())
        });
        if let Some((infix, prefix)) = split.filter(|_| unspaced) {
            diagnostic = diagnostic
                .with_help(format!("a run of symbols is one operator; `{infix}` and a prefix `{prefix}` take a space"))
                .with_edit(Applicability::Certain, span, format!(" {infix} {prefix}"));
        }
        self.error(diagnostic)
    }
}

/// The diagnostic with the edits that put `grouped` in parentheses.
fn parenthesized(diagnostic: Diagnostic, applicability: Applicability, grouped: TextRange) -> Diagnostic {
    let at = |byte: u32| Span::new(FileId(0), byte, byte);
    diagnostic.with_edit(applicability, at(grouped[0]), "(").with_edit(applicability, at(grouped[1]), ")")
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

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
            ("x=-1", Code::OperatorUnknown, "=-", "x = -1"),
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
