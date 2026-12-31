//! The precedence stage, R-269: folds the flat operator chains of the syntax tree into trees, by the precedence groups
//! the program declares. It reads syntax alone, before any name resolves, any type is read or any template expands: a
//! missing import or an import cycle leaves the fold whole.
//!
//! 1. `file_precedence_build` reads, once per file, the groups its literals declare, how they relate, and the operators
//!    it declares with their groups.
//! 2. `precedence_table_build` joins every file's into one `PrecedenceTable`, the program's own files last, so that a
//!    mistake between one of them and `std/` stands at the program's declaration:
//!    1. `TableBuilder::groups_join` collects the groups.
//!    2. `TableBuilder::relations_join` orders each group beside each other one.
//!    3. `TableBuilder::symbols_join` gives each operator symbol its one group.
//! 3. `copy_chains_fold` finds the part of the table that a copy folds by: `operators_named` reads the operators its
//!    chains name and `PrecedenceTable::part` takes their groups, so a copy is folded again only where one of them
//!    changed.
//! 4. `chains_fold` folds each chain of the copy by that part: `items_read` reads its operands and operators,
//!    `ChainFolder::items_fold` builds the tree, and `ChainFolder::stop_report` words the one error of a chain that
//!    does not fold.
//! 5. `table_mistakes_note` notes the table's mistakes in files read by their outline as read, once a chain does not
//!    fold because of one, so that it is reported.
//!
//! Every position here is in the declaration's copy, R-381; `Database::file_fold_diagnostics` moves them to the file.

use std::cell::{Cell, LazyCell};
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
use crate::expand::scratch_reserve;
use crate::lang;
use crate::outline::{self, Outline};
use crate::syntax::{Fixity, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind};

/// The import and the name that make a call a group literal, `meta.precedence_groups(.{ ... })`.
const META_PATH: &str = "std/meta";
pub(crate) const GROUPS_FUNCTION: &str = "precedence_groups";
const GROUP_MARK: &str = "precedence";

/// `=` and R-116's compound assignments, which fold in a built-in group looser than every other, R-269.
const ASSIGNMENTS: &[&str] = &["=", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<=", ">>="];
/// The prefixes the language itself reads, never declared, R-192.
const BUILT_IN_PREFIXES: &[&str] = &["&", "*"];
/// The infixes of R-269's table that `language/core` declares only with what they are built of, each with its group
/// there. Until `language/core` declares one, a chain with it folds by this group, and the checker reports the phase.
const LATER_OPERATORS: &[LaterOperator] =
    &[LaterOperator { symbol: "is", group: "test" }, LaterOperator { symbol: "|>", group: "pipe" }];

struct LaterOperator {
    symbol: &'static str,
    group: &'static str,
}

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
enum DeclaredGroup {
    Unmarked,
    /// A `@precedence` naming no group, which the checker reports at the mark.
    Malformed,
    Named(GroupName),
}

/// An operator declaration of one symbol, `(_ + _)`, `(not _)` or `(_ ..)`, at its `const`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct OperatorDeclaration {
    symbol: TextRange,
    fixity: Fixity,
    group: DeclaredGroup,
    place: Place,
}
const _: () = assert!(size_of::<OperatorDeclaration>() == 56);

/// `const name := scope "path";`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ImportBinding {
    name: TextRange,
    path: TextRange,
}
const _: () = assert!(size_of::<ImportBinding>() == 16);

/// An error in a group literal or an operator's head. Only chains with `operator`, a `symbol_key`, wait for it; without
/// one the error may leave any two groups without an order.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Problem {
    pub place: Place,
    pub label: &'static str,
    pub message: String,
    /// The other declaration the error is about.
    pub other: Option<Place>,
    operator: Option<u64>,
}
const _: () = assert!(size_of::<Problem>() == 88);

/// What a file declares of precedence, position-free, so a body edit leaves it equal and the table unread.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FilePrecedence {
    /// The file did not read, a declaration of an outlined file did not parse, or a syntax error in it could have lost
    /// an operator, a group or an import, `NamesLost::precedence`; it declares nothing here and what it would declare
    /// is not missed aloud, R-380. A mistake inside one body leaves the file whole here, whatever the body declares.
    broken: bool,
    /// Whether it is read by its outline, whose imports in error the program may never read.
    outlined: bool,
    /// The keys of an outlined file's declarations that did not parse. Every chain folds by what is declared there, so
    /// the table notes them as read, whether the program uses them or not.
    unparsed: Vec<u64>,
    /// An entry or a whole literal did not read as far as its name, so a group missing here may be the one it declares.
    partial: bool,
    /// A declaration binds the names of a pattern over a value, which P6 reads, so one declared nowhere else may be one
    /// of them.
    patterns: bool,
    /// A group literal is called through a name such a pattern binds or may bind: the table waits for P6. It is held
    /// here and ends the run where the table is built, since an edit reads the file before anything asks for the table.
    literal_awaited: bool,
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
    operators_declared: Vec<OperatorDeclaration>,
    problems: Vec<Problem>,
    text: String,
}

/// A `@precedence` as an operator declaration carries it.
enum GroupMark {
    Absent,
    /// It holds no one argument.
    Malformed,
    Names(NodeIndex),
}

/// The symbol an operator declaration defines and where its operands stand.
struct DeclaredOperator<'syntax> {
    symbol: &'syntax str,
    fixity: Fixity,
}

/// `key = value`.
struct KeyValue {
    key: NodeIndex,
    value: NodeIndex,
}

/// A copy's tree with its source.
#[derive(Clone, Copy)]
struct CopyView<'syntax> {
    tree: &'syntax SyntaxTree,
    source: &'syntax [u8],
}

impl<'syntax> CopyView<'syntax> {
    fn new(syntax: &'syntax DeclarationSyntax) -> Self {
        Self { tree: &syntax.tree, source: &syntax.source }
    }

    fn token(&self, token: TokenIndex) -> &'syntax str {
        std::str::from_utf8(self.tree.tokens.text(token, self.source)).unwrap_or_default()
    }

    /// The node's first token's text.
    fn first_text(&self, node: NodeIndex) -> &'syntax str {
        self.token(self.tree.main_token(node))
    }

    /// The node's last token's text, a member's or an enum literal's name.
    fn last_text(&self, node: NodeIndex) -> &'syntax str {
        self.token(self.tree.last_token(node))
    }

    fn text(&self, range: Range<u32>) -> &'syntax str {
        let bytes = self.tree.tokens.text_between(range, self.source);
        std::str::from_utf8(bytes).unwrap_or_default()
    }

    fn span(&self, node: NodeIndex) -> TextRange {
        let range = self.tree.byte_range(node);
        [range.start, range.end]
    }

    /// What the first `@precedence` before the declaration names.
    fn group_mark(&self) -> GroupMark {
        let Some(operand) = self.precedence_mark_operand() else { return GroupMark::Absent };
        if self.tree.kind(operand) != NodeKind::Call {
            return GroupMark::Malformed;
        }
        let mut arguments = self.tree.slot(operand, 1).into_iter().flat_map(|list| self.tree.children(list));
        match (arguments.next(), arguments.next()) {
            (Some(group), None) => GroupMark::Names(group),
            _ => GroupMark::Malformed,
        }
    }

    fn precedence_mark_operand(&self) -> Option<NodeIndex> {
        let tree = self.tree;
        if tree.kind(SyntaxTree::ROOT) != NodeKind::Annotated {
            return None;
        }
        let annotations = tree.slot(SyntaxTree::ROOT, 0)?;
        tree.children(annotations)
            .filter(|&annotation| tree.kind(annotation) == NodeKind::Mark)
            .filter_map(|mark| tree.slot(mark, 0))
            .find(|&operand| self.first_text(operand) == GROUP_MARK)
    }

    /// The operator an operator's name declares; `None` for a form, an index or a nullary operator, which no chain
    /// holds between or beside operands.
    fn declared_operator(&self, name: NodeIndex) -> Option<DeclaredOperator<'syntax>> {
        let first_inside = self.tree.main_token(name).0 + 1;
        let closer = self.tree.last_token(name).0;
        let mut parts =
            (first_inside..closer).map(TokenIndex).filter(|&token| !self.tree.tokens.kind(token).is_trivia());
        let parts = [parts.next(), parts.next(), parts.next(), parts.next()];
        let is_operand = |token: TokenIndex| self.token(token) == "_";
        let (operator, fixity) = match parts {
            [Some(left), Some(operator), Some(right), None] if is_operand(left) && is_operand(right) => {
                (operator, Fixity::Infix)
            }
            [Some(left), Some(operator), None, _] if is_operand(left) => (operator, Fixity::Postfix),
            [Some(operator), Some(right), None, _] if is_operand(right) => (operator, Fixity::Prefix),
            _ => return None,
        };
        let is_symbol = matches!(
            self.tree.tokens.kind(operator),
            TokenKind::Symbol | TokenKind::And | TokenKind::Or | TokenKind::Not | TokenKind::In | TokenKind::Is
        );
        is_symbol.then(|| DeclaredOperator { symbol: self.token(operator), fixity })
    }

    /// An item of a literal as `key = value`; `Err` at an item of another shape.
    fn key_value(&self, item: NodeIndex) -> Result<KeyValue, NodeIndex> {
        if self.tree.kind(item) != NodeKind::Chain {
            return Err(item);
        }
        let mut children = self.tree.children(item);
        match [children.next(), children.next(), children.next(), children.next()] {
            [Some(key), Some(operator), Some(value), None] if self.first_text(operator) == "=" => {
                Ok(KeyValue { key, value })
            }
            _ => Err(item),
        }
    }

    /// The items of `.{ ... }`; `Err` at a node that is no such literal.
    fn literal_items(&self, literal: NodeIndex) -> Result<Vec<NodeIndex>, NodeIndex> {
        let has_type = self.tree.slot(literal, 0).is_some();
        if self.tree.kind(literal) != NodeKind::Literal || has_type {
            return Err(literal);
        }
        match self.tree.slot(literal, 1) {
            Some(list) => Ok(self.tree.children(list).collect()),
            None => Ok(Vec::new()),
        }
    }
}

impl FilePrecedence {
    fn range_text(&self, range: TextRange) -> &str {
        &self.text[range[0] as usize..range[1] as usize]
    }

    /// `.name` or `scope.name`; `None` for another shape.
    fn group_name_read(&mut self, view: &CopyView<'_>, declaration: Declaration, node: NodeIndex) -> Option<GroupName> {
        let qualifier = match view.tree.kind(node) {
            NodeKind::EnumLiteral => "",
            NodeKind::Member => view.first_text(member_scope(view.tree, node)?),
            _ => return None,
        };
        Some(GroupName {
            qualifier: text_push(&mut self.text, qualifier),
            name: text_push(&mut self.text, view.last_text(node)),
            place: Place { declaration, span: view.span(node) },
        })
    }

    /// Whether a pattern binds the name, or may bind it where nothing else declares it, which P6 decides.
    fn pattern_may_bind(&self, name: &str, is_declared: bool) -> bool {
        let is_bound = self.pattern_names.iter().any(|&bound| self.range_text(bound) == name);
        is_bound || (self.patterns && !is_declared)
    }

    /// Reads the operator a declaration defines, if its name is one's.
    fn operator_declaration_read(&mut self, view: &CopyView<'_>, declaration: Declaration, node: NodeIndex) {
        let Some(pattern) = view.tree.slot(node, 0) else { return };
        let name = match view.tree.kind(pattern) {
            NodeKind::OperatorName => Some(pattern),
            NodeKind::MemberOperator => view.tree.slot(pattern, 1),
            _ => {
                self.patterns = true;
                None
            }
        };
        let Some(operator) = name.and_then(|name| view.declared_operator(name)) else { return };
        let group = match view.group_mark() {
            GroupMark::Absent => DeclaredGroup::Unmarked,
            GroupMark::Malformed => DeclaredGroup::Malformed,
            GroupMark::Names(group) => match self.group_name_read(view, declaration, group) {
                Some(name) => DeclaredGroup::Named(name),
                None => DeclaredGroup::Malformed,
            },
        };
        let first_token = view.tree.tokens.range(view.tree.main_token(node));
        let head = OperatorDeclaration {
            symbol: text_push(&mut self.text, operator.symbol),
            fixity: operator.fixity,
            group,
            place: Place { declaration, span: [first_token.start, first_token.end] },
        };
        self.operators_declared.push(head);
    }

    /// The groups of a constant whose value is `meta.precedence_groups(.{ ... })`, `meta` binding `std/meta`. A name
    /// the file does not declare, `declares`, has its own diagnostic and hides the groups, R-380, unless a pattern may
    /// bind it.
    fn group_constant_read(
        &mut self,
        view: &CopyView<'_>,
        declaration: Declaration,
        node: NodeIndex,
        public: bool,
        declares: impl Fn(&str) -> bool,
    ) {
        let tree = view.tree;
        let Some(call) = tree.slot(node, 2) else { return };
        if tree.kind(call) != NodeKind::Call {
            return;
        }
        let Some(callee) = tree.slot(call, 0) else { return };
        if view.last_text(callee) != GROUPS_FUNCTION {
            return;
        }
        let imported_by = match tree.kind(callee) {
            NodeKind::Identifier => None,
            NodeKind::Member => {
                let Some(scope) = member_scope(tree, callee) else { return };
                let scope_name = view.first_text(scope);
                self.imports.iter().position(|import| self.range_text(import.name) == scope_name)
            }
            _ => return,
        };
        let Some(import) = imported_by else {
            let name = view.first_text(callee);
            let is_declared = declares(name);
            self.literal_awaited |= self.pattern_may_bind(name, is_declared);
            self.partial |= !is_declared;
            return;
        };
        if self.range_text(self.imports[import].path) != META_PATH {
            self.literal_import = Some(import as u32);
            return;
        }
        let arguments: Vec<NodeIndex> = tree.slot(call, 1).into_iter().flat_map(|list| tree.children(list)).collect();
        match arguments.as_slice() {
            [literal] => self.group_literal_read(view, declaration, *literal, public),
            _ => self.misshapen_entry_report(view, declaration, call, true),
        }
    }

    /// Reports a node that is not of a group literal's shape; `nameless` when it may hide a group's name.
    fn misshapen_entry_report(
        &mut self,
        view: &CopyView<'_>,
        declaration: Declaration,
        node: NodeIndex,
        nameless: bool,
    ) {
        let message = "a group literal is read without running code: `.{ .name = .{ higher_than = .{ .group }, \
                       lower_than = .{ .group }, associativity = .none } }`";
        self.problems.push(Problem {
            place: Place { declaration, span: view.span(node) },
            label: "not read",
            message: message.to_owned(),
            other: None,
            operator: None,
        });
        self.partial |= nameless;
    }

    /// Reads the literal's entries, one diagnostic for each that is not of its shape.
    fn group_literal_read(&mut self, view: &CopyView<'_>, declaration: Declaration, literal: NodeIndex, public: bool) {
        let items = match view.literal_items(literal) {
            Ok(items) => items,
            Err(node) => return self.misshapen_entry_report(view, declaration, node, true),
        };
        for item in items {
            let entry = match view.key_value(item) {
                Ok(entry) => entry,
                Err(node) => {
                    self.misshapen_entry_report(view, declaration, node, true);
                    continue;
                }
            };
            if view.tree.kind(entry.key) != NodeKind::EnumLiteral {
                self.misshapen_entry_report(view, declaration, entry.key, true);
                continue;
            }
            let group = self.groups.len();
            let name = text_push(&mut self.text, view.last_text(entry.key));
            let place = Place { declaration, span: view.span(entry.key) };
            self.groups.push(GroupEntry { name, place, associativity: Associativity::Left, public, unread: false });
            if let Err(node) = self.group_entry_read(view, declaration, group, entry.value) {
                self.groups[group].unread = true;
                self.misshapen_entry_report(view, declaration, node, false);
            }
        }
    }

    /// Reads one entry's fields; `Err` at the first node that is not of its shape, the fields before it kept.
    fn group_entry_read(
        &mut self,
        view: &CopyView<'_>,
        declaration: Declaration,
        group: usize,
        entry: NodeIndex,
    ) -> Result<(), NodeIndex> {
        for item in view.literal_items(entry)? {
            let KeyValue { key: field, value } = view.key_value(item)?;
            let higher = match view.first_text(field) {
                "higher_than" => true,
                "lower_than" => false,
                "associativity" => {
                    self.groups[group].associativity = associativity_read(view, value).ok_or(value)?;
                    continue;
                }
                _ => return Err(field),
            };
            for node in view.literal_items(value)? {
                let target = self.group_name_read(view, declaration, node).ok_or(node)?;
                self.relations.push(RelationEntry { group: group as u32, higher, target });
            }
        }
        Ok(())
    }
}

/// `.left`, `.right` or `.none`.
fn associativity_read(view: &CopyView<'_>, value: NodeIndex) -> Option<Associativity> {
    if view.tree.kind(value) != NodeKind::EnumLiteral {
        return None;
    }
    match view.last_text(value) {
        "left" => Some(Associativity::Left),
        "right" => Some(Associativity::Right),
        "none" => Some(Associativity::None),
        _ => None,
    }
}

/// The `scope` of `scope.name`; `None` where another expression stands before the `.`.
fn member_scope(tree: &SyntaxTree, member: NodeIndex) -> Option<NodeIndex> {
    tree.slot(member, 0).filter(|&object| tree.kind(object) == NodeKind::Identifier)
}

fn text_push(text: &mut String, pushed: &str) -> TextRange {
    let start = text.len() as u32;
    text.push_str(pushed);
    [start, text.len() as u32]
}

/// The declaration under a copy's root, its marks passed over.
fn declaration_in(syntax: &DeclarationSyntax) -> Option<NodeIndex> {
    let root = SyntaxTree::ROOT;
    if syntax.tree.kind(root) == NodeKind::Annotated { syntax.tree.slot(root, 1) } else { Some(root) }
}

/// `file_precedence`'s body.
pub(crate) fn file_precedence_build(db: Db<'_>, file: SourceFile) -> FilePrecedence {
    let lost = queries::names_lost(db, file);
    let broken = lost.every || lost.precedence;
    let mut read = FilePrecedence { broken, ..FilePrecedence::default() };
    read.scope = text_push(&mut read.text, &queries::file_head(db, file).scope_name);
    if read.broken {
        return read;
    }
    if let Some(outline) = queries::file_outline(db, file) {
        read.outlined = true;
        read.outline_read(db, file, &outline);
        return read;
    }
    let summary = queries::file_summary(db, file);
    // A declaration names what it binds, or an operator or a pattern, whose entry has no name.
    let is_nameless = |entry: &DeclarationEntry| entry.name[0] == entry.name[1];
    let copies = |selected: &dyn Fn(&DeclarationEntry) -> bool| -> Vec<DeclarationCopy<'_>> {
        let declarations = summary.entries.iter().zip(&summary.declarations);
        declarations
            .filter(|(entry, _)| selected(entry))
            .filter_map(|(entry, &declaration)| DeclarationCopy::read(db, entry, declaration))
            .collect()
    };
    for copy in copies(&|entry| entry.kind == DeclarationKind::Import && !is_nameless(entry)) {
        let view = CopyView::new(&copy.syntax);
        let path_literal = view.tree.slot(copy.node, 2).and_then(|import| view.tree.slot(import, 0));
        let path = path_literal.map(|path| lang::string_text(view.first_text(path).as_bytes()).unwrap_or_default());
        let binding = ImportBinding {
            name: text_push(&mut read.text, summary.text_of(copy.entry.name)),
            path: text_push(&mut read.text, &path.unwrap_or_default()),
        };
        read.imports.push(binding);
    }
    for copy in copies(&|entry| entry.kind == DeclarationKind::Alias && !is_nameless(entry)) {
        let tree = &copy.syntax.tree;
        if tree.slot(copy.node, 0).is_some_and(|name| tree.kind(name) != NodeKind::Identifier) {
            let name = text_push(&mut read.text, summary.text_of(copy.entry.name));
            read.pattern_names.push(name);
        }
    }
    // An operator's name and mark say how it folds; whether its value is a function, `(_ <+> _) := join`, is typed.
    let may_be_operator = |entry: &DeclarationEntry| {
        matches!(entry.kind, DeclarationKind::Function | DeclarationKind::Constant) && is_nameless(entry)
    };
    for copy in copies(&may_be_operator) {
        read.operator_declaration_read(&CopyView::new(&copy.syntax), copy.declaration, copy.node);
    }
    read.patterns |= summary.entries.iter().any(|entry| entry.kind == DeclarationKind::Import && is_nameless(entry));
    let declares = |name: &str| summary.entries.iter().any(|entry| summary.text_of(entry.name) == name);
    for copy in copies(&|entry| entry.kind == DeclarationKind::Constant && !is_nameless(entry)) {
        read.group_constant_read(
            &CopyView::new(&copy.syntax),
            copy.declaration,
            copy.node,
            copy.entry.public,
            declares,
        );
    }
    read
}

/// A declaration of the file with the copy of its signature.
struct DeclarationCopy<'summary> {
    entry: &'summary DeclarationEntry,
    declaration: Declaration,
    syntax: Arc<DeclarationSyntax>,
    /// The declaration's own node, under its annotations.
    node: NodeIndex,
}

impl<'summary> DeclarationCopy<'summary> {
    fn read(db: Db<'_>, entry: &'summary DeclarationEntry, declaration: Declaration) -> Option<Self> {
        let syntax = queries::signature_syntax(db, declaration)?;
        let node = declaration_in(&syntax)?;
        Some(Self { entry, declaration, syntax, node })
    }
}

impl FilePrecedence {
    /// Runs `read` over the declaration's copy, its body included, since a copy without it would be made for every
    /// operator of `std/`, most of which no program uses. An edit of a body ends here, where the answer stays equal.
    fn declaration_read(
        &mut self,
        db: Db<'_>,
        declaration: Declaration,
        read: impl FnOnce(&mut Self, &CopyView<'_>, NodeIndex),
    ) {
        let Some(syntax) = queries::declaration_syntax(db, declaration) else {
            self.unparsed.push(declaration.signature(db) as u64);
            self.broken = true;
            return;
        };
        if let Some(node) = declaration_in(&syntax) {
            read(self, &CopyView::new(&syntax), node);
        }
    }

    fn import_read(&mut self, db: Db<'_>, declaration: Declaration, name: &str) {
        self.declaration_read(db, declaration, |read, view, node| {
            let path = view.tree.slot(node, 2).and_then(|import| view.tree.slot(import, 0));
            let path = path.map(|path| lang::string_text(view.first_text(path).as_bytes()).unwrap_or_default());
            let name = text_push(&mut read.text, name);
            let path = text_push(&mut read.text, &path.unwrap_or_default());
            read.imports.push(ImportBinding { name, path });
        });
    }

    /// What an outlined file declares: its imports, one head for each symbol under one mark, since a head says nothing
    /// of its owner, and its groups.
    fn outline_read(&mut self, db: Db<'_>, file: SourceFile, outline: &Outline) {
        for entry in &outline.entries {
            let declaration = || queries::outline_declaration(db, file, entry);
            if entry.in_pattern {
                let name = text_push(&mut self.text, queries::outline_text(db, file, entry.name));
                self.pattern_names.push(name);
            } else if entry.kind == DeclarationKind::Import {
                self.import_read(db, declaration(), queries::declaration_name(db, declaration()));
            }
        }
        let entry = |&index: &u32| &outline.entries[index as usize];
        for head in outline.heads.iter().map(entry) {
            let declaration = queries::outline_declaration(db, file, head);
            self.declaration_read(db, declaration, |read, view, node| {
                read.operator_declaration_read(view, declaration, node)
            });
        }
        for groups in outline.groups.iter().map(entry) {
            let declaration = queries::outline_declaration(db, file, groups);
            let declares = |name: &str| outline.named(outline::name_key([name.as_bytes()])).next().is_some();
            self.declaration_read(db, declaration, |read, view, node| {
                read.group_constant_read(view, declaration, node, groups.public, declares);
            });
        }
    }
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

/// An operator symbol in one fixity and the group it joins, before it is a slot.
struct SymbolEntry<'text> {
    symbol: &'text str,
    fixity: Fixity,
    group: GroupId,
}

/// The groups of the program, how each stands to each, and every operator symbol's group. `outlined_mistakes` are the
/// declarations of files read by their outline that one of `problems` stands in, or whose failed import a group was
/// looked for behind: reported where the program reads them, or where a chain waits for them.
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
    outlined_mistakes: Vec<OutlinedMistake>,
}

/// A declaration of a file read by its outline that holds a mistake, by its key. `operator` is that of `Problem`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct OutlinedMistake {
    file: SourceFile,
    key: u64,
    operator: Option<u64>,
}
const _: () = assert!(size_of::<OutlinedMistake>() == 32);

/// The transitive closure of a relation over `count` groups, one bit per pair, a row per group.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
struct GroupReach {
    count: usize,
    rows: Vec<u64>,
}

impl GroupReach {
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

    fn range_text(&self, range: TextRange) -> &str {
        &self.text[range[0] as usize..range[1] as usize]
    }

    /// The group of the operator symbol at `range` of `source`. One nothing declares is unknown while a file is
    /// missing; else a prefix or a postfix is tightest, which the checker reports, and an infix undeclared.
    fn symbol_group(&self, source: &[u8], range: Range<usize>, fixity: Fixity) -> GroupId {
        if let Some(group) = self.symbol_find(source, range, fixity) {
            return group;
        }
        match fixity {
            _ if self.incomplete => GroupId::UNKNOWN,
            Fixity::Infix => GroupId::UNDECLARED,
            Fixity::Prefix | Fixity::Postfix | Fixity::Nullary => GroupId::TIGHTEST,
        }
    }

    /// The table with these operators alone, each as `symbol_key` writes it, their groups in the table's order. `None`
    /// where nothing declares one: what its error says is read from the whole table. The part of one set of operators
    /// is the same whatever else a program declares.
    pub(crate) fn part(&self, operators: &[u64]) -> Option<Self> {
        let groups: Vec<GroupId> =
            operators.iter().map(|&operator| self.symbol_slot_find(operator)).collect::<Option<_>>()?;
        let mut declared: Vec<usize> = groups.iter().filter_map(|group| group.index()).collect();
        declared.sort_unstable();
        declared.dedup();

        let mut part = Self::default();
        for &index in &declared {
            let scope = text_push(&mut part.text, self.range_text(self.groups[index].scope));
            let name = text_push(&mut part.text, self.range_text(self.groups[index].name));
            part.groups.push(Group { name, scope });
        }

        let built_in = (0..GroupId::DECLARED_START as u32).map(GroupId);
        let kept: Vec<GroupId> = built_in.chain(declared.iter().map(|&index| GroupId::declared(index))).collect();
        part.order_width = kept.len();
        part.orders = kept.iter().flat_map(|&left| kept.iter().map(move |&right| self.order(left, right))).collect();

        part.symbols = symbols_empty(operators.len());
        for (&operator, &group) in operators.iter().zip(&groups) {
            let place = kept.iter().position(|&kept| kept == group).expect("the group of each operator is kept");
            part.symbol_add(operator, GroupId(place as u32));
        }
        Some(part)
    }

    /// Whether the language or a scope declares the symbol in this fixity.
    fn declares(&self, symbol: &str, fixity: Fixity) -> bool {
        self.symbol_find(symbol.as_bytes(), 0..symbol.len(), fixity).is_some()
    }

    #[inline]
    fn symbol_find(&self, source: &[u8], range: Range<usize>, fixity: Fixity) -> Option<GroupId> {
        if let Some(key) = symbol_key(source, range.clone(), fixity) {
            return self.symbol_slot_find(key);
        }
        self.long_symbol_find(source.get(range).unwrap_or_default(), fixity)
    }

    /// The group of a symbol too long for a slot's key.
    #[cold]
    fn long_symbol_find(&self, symbol: &[u8], fixity: Fixity) -> Option<GroupId> {
        self.symbols_long
            .iter()
            .find(|entry| entry.fixity == fixity && self.range_text(entry.symbol).as_bytes() == symbol)
            .map(|entry| entry.group)
    }

    fn symbol_slot_find(&self, key: u64) -> Option<GroupId> {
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
    fn symbols_fill(&mut self, entries: &[SymbolEntry<'_>]) {
        self.symbols = symbols_empty(entries.len());
        for entry in entries {
            let Some(key) = symbol_key(entry.symbol.as_bytes(), 0..entry.symbol.len(), entry.fixity) else {
                let symbol = text_push(&mut self.text, entry.symbol);
                self.symbols_long.push(LongSymbol { symbol, fixity: entry.fixity, group: entry.group });
                continue;
            };
            self.symbol_add(key, entry.group);
        }
    }

    /// Fills the first free slot for a key that no slot holds yet.
    fn symbol_add(&mut self, key: u64, group: GroupId) {
        let slot_count = self.symbols.len();
        let mut index = symbol_slot(key, slot_count);
        while self.symbols[index].key != 0 && self.symbols[index].key != key {
            index = (index + 1) & (slot_count - 1);
        }
        if self.symbols[index].key == 0 {
            self.symbols[index] = SymbolSlot { key, group };
        }
    }

    fn order(&self, left: GroupId, right: GroupId) -> Order {
        self.orders[left.0 as usize * self.order_width + right.0 as usize]
    }

    /// The group as a message writes it, under its scope's stated name, R-269.
    fn group_name(&self, group: GroupId) -> String {
        if let Some(index) = group.index() {
            let group = self.groups[index];
            return format!("`{}.{}`", self.range_text(group.scope), self.range_text(group.name));
        }
        match group {
            GroupId::TIGHTEST => "no group, which binds tighter than every group".to_owned(),
            GroupId::ASSIGNMENT => "the assignments".to_owned(),
            _ => "an unknown group".to_owned(),
        }
    }
}

/// The empty slots of a table of `count` symbols.
fn symbols_empty(count: usize) -> Vec<SymbolSlot> {
    vec![SymbolSlot { key: 0, group: GroupId::UNKNOWN }; (4 * count).next_power_of_two()]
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

/// A declared group as the builder joins it.
struct ProgramGroup {
    /// The index of its file.
    file: usize,
    entry: GroupEntry,
    /// What its entry left unsaid after a diagnostic.
    missing: Missing,
}
const _: () = assert!(size_of::<ProgramGroup>() == 40);

/// What an import names, R-021.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Imported {
    /// A file, by its position in the table's order.
    File(usize),
    /// A directory's scope, which holds scopes and declares no group.
    Directory,
}

/// An operator symbol in one fixity: its first declaration, and the group its declarations give it so far. The error of
/// a symbol without a group stands at `blamed`, its first declaration in a file read whole, else its first.
struct JoinedSymbol {
    first: OperatorDeclaration,
    blamed: Place,
    is_blamed_outlined: bool,
    group: Option<GroupId>,
}

/// The declared group a symbol has in every fixity, and the declaration that first named it.
struct NamedGroup {
    place: Place,
    group: GroupId,
}

/// Joins the files' groups and operators into the table.
struct TableBuilder<'files> {
    files: &'files [Arc<FilePrecedence>],
    /// What each import of each file names: `None` when the program does not hold it.
    imported: Vec<Vec<Option<Imported>>>,
    /// The first file is the prelude, whose groups every file sees.
    has_prelude: bool,
    /// Each group's index by its file and name.
    by_name: BTreeMap<(usize, &'files str), usize>,
    groups: Vec<ProgramGroup>,
    /// Per file, whether groups it may declare are missing after a diagnostic.
    partial: Vec<bool>,
    /// The relations that close no cycle, and their transitive closure from the tighter group to the looser.
    edges: Vec<Edge>,
    tighter: GroupReach,
    /// Each symbol's group whatever its fixity, and each symbol by its fixity's word.
    symbol_groups: BTreeMap<&'files str, NamedGroup>,
    symbols: BTreeMap<(u32, &'files str), JoinedSymbol>,
    table: PrecedenceTable,
}

impl<'files> TableBuilder<'files> {
    fn problem(&mut self, place: Place, label: &'static str, message: String, other: Option<Place>) {
        self.table.problems.push(Problem { place, label, message, other, operator: None });
    }

    /// The group a name means in `file`; `None` after the diagnostic, or without one where a failed file or import has
    /// its own.
    fn group_resolve(&mut self, file: usize, name: GroupName) -> Option<usize> {
        let read = &self.files[file];
        let qualifier = read.range_text(name.qualifier);
        let group_name = read.range_text(name.name);
        let found = if qualifier.is_empty() {
            self.visible_group(file, group_name)
        } else {
            self.imported_group(file, qualifier, group_name)
        };
        match found {
            Ok(group) => Some(group),
            Err(Unresolved::Reported) => None,
            Err(Unresolved::Error(message)) => {
                self.problem(name.place, "names no group", message, None);
                None
            }
        }
    }

    /// `.name`: the file's own group, then the prelude's, as every name resolves, R-258.
    fn visible_group(&self, file: usize, name: &str) -> Result<usize, Unresolved> {
        if let Some(&own) = self.by_name.get(&(file, name)) {
            return Ok(own);
        }
        if self.has_prelude
            && let Some(&prelude) = self.by_name.get(&(0, name))
        {
            return Ok(prelude);
        }
        let prelude_hides = self.has_prelude && (self.files[0].broken || self.partial[0]);
        if self.partial[file] || prelude_hides {
            return Err(Unresolved::Reported);
        }
        Err(Unresolved::Error(format!("no precedence group is named `{name}` here or in `language/core`")))
    }

    /// `scope.name`: a `pub` group of the scope the file imports by that name.
    fn imported_group(&self, file: usize, qualifier: &str, name: &str) -> Result<usize, Unresolved> {
        let read = &self.files[file];
        let Some(import) = read.imports.iter().position(|import| read.range_text(import.name) == qualifier) else {
            if read.pattern_may_bind(qualifier, false) {
                harness::not_supported("P6");
            }
            return Err(Unresolved::Error(format!("no scope named `{qualifier}` is imported here")));
        };
        let undeclared = || Unresolved::Error(format!("`{qualifier}` declares no precedence group `{name}`"));
        let target = match self.imported[file][import] {
            None => return Err(Unresolved::Reported),
            Some(Imported::Directory) => return Err(undeclared()),
            Some(Imported::File(target)) => target,
        };
        if self.files[target].broken {
            return Err(Unresolved::Reported);
        }
        match self.by_name.get(&(target, name)) {
            Some(&group) if self.groups[group].entry.public => Ok(group),
            Some(_) => Err(Unresolved::Error(format!("the literal declaring `{qualifier}.{name}` is not `pub`"))),
            None if self.partial[target] => Err(Unresolved::Reported),
            None => Err(undeclared()),
        }
    }

    /// Collects every file's groups; a second one of a name in its file is an error.
    fn groups_join(&mut self) {
        let files = self.files;
        for (file, read) in files.iter().enumerate() {
            // Every body reads the table, so a file that declares no group adds no text to it.
            if read.groups.is_empty() {
                continue;
            }
            let scope = text_push(&mut self.table.text, read.range_text(read.scope));
            for entry in &read.groups {
                let name = read.range_text(entry.name);
                if let Some(&first) = self.by_name.get(&(file, name)) {
                    let first = &mut self.groups[first];
                    first.missing = Missing { below: true, above: true, associativity: true };
                    let first_place = first.entry.place;
                    let message = format!("this scope declares the precedence group `{name}` twice");
                    self.problem(entry.place, "declared again", message, Some(first_place));
                    continue;
                }
                self.by_name.insert((file, name), self.groups.len());
                // Beside a nameless entry each group of the literal may be one it was placed by.
                let unsaid = entry.unread || self.partial[file];
                let missing = Missing { below: unsaid, above: unsaid, associativity: entry.unread };
                self.groups.push(ProgramGroup { file, entry: *entry, missing });
                let name = text_push(&mut self.table.text, name);
                self.table.groups.push(Group { name, scope });
            }
        }
    }

    /// Adds every relation that closes no cycle, then fills the table's orders from them.
    fn relations_join(&mut self) {
        let files = self.files;
        self.tighter = GroupReach::new(self.groups.len());
        for (file, read) in files.iter().enumerate() {
            // A group's first cycle is its one error, and its later relations are not read.
            let mut cyclic_group = None;
            for relation in &read.relations {
                let entry = read.groups[relation.group as usize];
                let Some(&own) = self.by_name.get(&(file, read.range_text(entry.name))) else { continue };
                // A second entry of one name is reported and relates nothing.
                let is_second = self.groups[own].entry != entry;
                if is_second || cyclic_group == Some(own) {
                    continue;
                }
                if let Err(Cycle) = self.relation_add(file, own, relation) {
                    cyclic_group = Some(own);
                }
            }
        }
        // Where a relation is missing, so may be a path that joined two groups.
        let edges_lost = self.edges_lost();
        if !edges_lost.is_empty() {
            self.edges.extend(edges_lost);
            let below = self.edges_below();
            let unbridged: Vec<Vec<bool>> =
                (0..self.groups.len()).map(|from| self.groups_below_unbridged(&below, from)).collect();
            self.orders_fill(&unbridged);
            return;
        }
        if !self.partial.contains(&true) && !self.table.incomplete {
            self.imported_pairs_check();
        }
        self.orders_fill(&[]);
    }

    /// Adds a relation of the group `own`, or reports the cycle it would close, at the group.
    fn relation_add(&mut self, file: usize, own: usize, relation: &RelationEntry) -> Result<(), Cycle> {
        let Some(target) = self.group_resolve(file, relation.target) else {
            let missing = &mut self.groups[own].missing;
            if relation.higher {
                missing.below = true;
            } else {
                missing.above = true;
            }
            return Ok(());
        };
        let edge = Edge { file, own, target, higher: relation.higher };
        let (tighter, looser) = (edge.tighter(), edge.looser());
        if tighter == looser || self.tighter.has(looser, tighter) {
            let group = &mut self.groups[own];
            group.missing.below = true;
            group.missing.above = true;
            let entry = group.entry;
            let name = self.files[file].range_text(entry.name);
            let message = format!("the precedence group `{name}` closes a cycle: it would bind tighter than itself");
            self.problem(entry.place, "closes the cycle", message, Some(relation.target.place));
            return Err(Cycle);
        }
        self.tighter.add(tighter, looser);
        self.edges.push(edge);
        Ok(())
    }

    /// A library's group may stand between two imported ones and never relate two that no path joined, R-269. Whether
    /// that is an error or a relation of the declaring file alone is a question in `TODO.md`, and libraries' groups
    /// are P2's, so such a group ends the run there. Only the groups a file's own relations name can be the two it
    /// relates: a path it opens enters and leaves its groups at them.
    fn imported_pairs_check(&self) {
        let below = LazyCell::new(|| self.edges_below());
        for file in usize::from(self.has_prelude)..self.files.len() {
            let mut named: Vec<usize> = self
                .edges
                .iter()
                .filter(|edge| edge.file == file && self.groups[edge.target].file != file)
                .map(|edge| edge.target)
                .collect();
            named.sort_unstable();
            named.dedup();
            for &from in &named {
                let mut looser = named.iter().copied().filter(|&to| self.tighter.has(from, to)).peekable();
                if looser.peek().is_none() {
                    continue;
                }
                let unbridged = self.groups_below_unbridged(&below, from);
                if looser.any(|to| !unbridged[to]) {
                    harness::not_supported("P2");
                }
            }
        }
    }

    /// Per group, whether a path leads down to it from `from` that no file bridges: one that nowhere both enters and
    /// leaves a file's groups by that file's own relations. An import cycle lets an imported group place itself on the
    /// importing file's, and what lies beyond is then its own placement.
    fn groups_below_unbridged(&self, edges_below: &[Vec<Edge>], from: usize) -> Vec<bool> {
        // A group is reached in two ways: into its file's groups by a relation of that file, `entered`, or otherwise.
        let mut reached_entered = vec![false; self.groups.len()];
        let mut reached_otherwise = vec![false; self.groups.len()];
        reached_otherwise[from] = true;
        let mut open = vec![(from, false)];
        while let Some((group, entered)) = open.pop() {
            let group_file = self.groups[group].file;
            for edge in &edges_below[group] {
                let next = edge.looser();
                let next_file = self.groups[next].file;
                let stays_in_file = group_file == next_file;
                let is_bridge = !stays_in_file && entered && edge.file == group_file;
                if is_bridge {
                    continue;
                }
                let next_entered = if stays_in_file { entered } else { edge.file == next_file };
                let reached = if next_entered { &mut reached_entered } else { &mut reached_otherwise };
                if !reached[next] {
                    reached[next] = true;
                    open.push((next, next_entered));
                }
            }
        }
        reached_entered.iter().zip(&reached_otherwise).map(|(entered, otherwise)| *entered || *otherwise).collect()
    }

    /// Per group, the relations whose tighter side it is.
    fn edges_below(&self) -> Vec<Vec<Edge>> {
        let mut below = vec![Vec::new(); self.groups.len()];
        for &edge in &self.edges {
            below[edge.tighter()].push(edge);
        }
        below
    }

    /// Every relation an entry may have lost: to any group its file may name, the prelude's only to the prelude's.
    fn edges_lost(&self) -> Vec<Edge> {
        let mut lost = Vec::new();
        for (own, group) in self.groups.iter().enumerate() {
            let file = group.file;
            let sees_every_file = !self.has_prelude || file > 0;
            let may_name = |target: usize| target != own && (sees_every_file || self.groups[target].file == file);
            let mut lost_add = |higher: bool| {
                let targets = (0..self.groups.len()).filter(|&target| may_name(target));
                lost.extend(targets.map(|target| Edge { file, own, target, higher }));
            };
            if group.missing.below {
                lost_add(true);
            }
            if group.missing.above {
                lost_add(false);
            }
        }
        lost
    }

    /// Fills the table's order of each group beside each. `unbridged` holds per group what a legal program's relations
    /// may put below it beside the lost ones; it is empty when none is lost.
    fn orders_fill(&mut self, unbridged: &[Vec<bool>]) {
        let width = self.groups.len() + GroupId::DECLARED_START;
        let mut orders = Vec::with_capacity(width * width);
        for left in 0..width as u32 {
            for right in 0..width as u32 {
                orders.push(self.groups_order(GroupId(left), GroupId(right), unbridged));
            }
        }
        self.table.orders = orders;
        self.table.order_width = width;
    }

    fn groups_order(&self, left: GroupId, right: GroupId, unbridged: &[Vec<bool>]) -> Order {
        let says_nothing = |group: GroupId| group == GroupId::UNKNOWN || group == GroupId::UNDECLARED;
        if says_nothing(left) || says_nothing(right) {
            return Order::Unknown;
        }
        if let (Some(left), Some(right)) = (left.index(), right.index()) {
            return self.declared_order(left, right, unbridged);
        }
        if left == right {
            // Two unary operators around an operand: the postfix binds first.
            return if left == GroupId::TIGHTEST { Order::SameRight } else { Order::SameNone };
        }
        let is_tighter = left == GroupId::TIGHTEST || right == GroupId::ASSIGNMENT;
        if is_tighter { Order::Tighter } else { Order::Looser }
    }

    /// The order of two declared groups. One between two that a lost relation may join is unknown.
    fn declared_order(&self, left: usize, right: usize, unbridged: &[Vec<bool>]) -> Order {
        if left == right {
            let group = &self.groups[left];
            return match group.entry.associativity {
                _ if group.missing.associativity => Order::Unknown,
                Associativity::Left => Order::SameLeft,
                Associativity::Right => Order::SameRight,
                Associativity::None => Order::SameNone,
            };
        }
        if self.tighter.has(left, right) {
            return Order::Tighter;
        }
        if self.tighter.has(right, left) {
            return Order::Looser;
        }
        let may_reach = |from: usize, to: usize| unbridged.get(from).is_some_and(|below| below[to]);
        if may_reach(left, right) || may_reach(right, left) {
            return Order::Unknown;
        }
        Order::Unrelated
    }

    /// One group per symbol, whatever its fixity, R-269: the first a declaration names, a declaration naming another an
    /// error. A prefix or a postfix may join none.
    fn symbols_join(&mut self) {
        let files = self.files;
        for (file, read) in files.iter().enumerate() {
            for head in &read.operators_declared {
                self.operator_join(file, read.range_text(head.symbol), head);
            }
        }
        self.symbols_write();
    }

    /// Joins one operator declaration's group to its symbol's. One naming any for a prefix or a postfix that the
    /// prelude leaves without is an error.
    fn operator_join(&mut self, file: usize, symbol: &'files str, head: &OperatorDeclaration) {
        let key = (head.fixity as u32, symbol);
        if let DeclaredGroup::Named(name) = head.group
            && file > 0
            && let Some(joined) = self.symbols.get(&key)
            && joined.group == Some(GroupId::TIGHTEST)
        {
            let first_place = joined.first.place;
            let message = format!("`{symbol}` joins no precedence group in `language/core`, so none may join it here");
            self.problem(name.place, "a group for it", message, Some(first_place));
            return;
        }
        let problems_before = self.table.problems.len();
        let group = self.operator_group(file, head);
        let operator = symbol_key(symbol.as_bytes(), 0..symbol.len(), head.fixity);
        self.table.problems[problems_before..].iter_mut().for_each(|problem| problem.operator = operator);
        let is_outlined = self.files[file].outlined;
        let joined = self.symbols.entry(key).or_insert(JoinedSymbol {
            first: *head,
            blamed: head.place,
            is_blamed_outlined: is_outlined,
            group: None,
        });
        if joined.is_blamed_outlined && !is_outlined {
            joined.blamed = head.place;
            joined.is_blamed_outlined = false;
        }
        let Some(declared) = group.filter(|group| group.index().is_some()) else {
            joined.group = joined.group.or(group);
            return;
        };
        let named = self.symbol_groups.entry(symbol).or_insert(NamedGroup { place: head.place, group: declared });
        if named.group == declared {
            joined.group = group;
            return;
        }
        joined.group = joined.group.or(Some(GroupId::UNKNOWN));
        let first_place = named.place;
        let message = format!(
            "`{symbol}` joins {} here and {} in another declaration; a symbol has one group in the \
             whole program",
            self.table.group_name(declared),
            self.table.group_name(named.group)
        );
        let (place, label) = (head.place, "a second group");
        self.table.problems.push(Problem { place, label, message, other: Some(first_place), operator });
    }

    /// The group a declaration gives its operator, `None` where it gives none.
    fn operator_group(&mut self, file: usize, head: &OperatorDeclaration) -> Option<GroupId> {
        match head.group {
            DeclaredGroup::Unmarked => {
                // What the prelude leaves without a group no library it cannot see gives one.
                let is_settled = self.has_prelude && file == 0 && head.fixity != Fixity::Infix;
                is_settled.then_some(GroupId::TIGHTEST)
            }
            DeclaredGroup::Malformed => Some(GroupId::UNKNOWN),
            DeclaredGroup::Named(name) => match self.group_resolve(file, name) {
                Some(group) => Some(GroupId::declared(group)),
                None => Some(GroupId::UNKNOWN),
            },
        }
    }

    /// Fills the table's symbols, the language's own first, which no declaration changes. An infix symbol none of
    /// whose declarations names a group is an error at one of them, unless a failed file may hold the one that does.
    fn symbols_write(&mut self) {
        let mut entries: Vec<SymbolEntry<'_>> = Vec::new();
        for &symbol in ASSIGNMENTS {
            entries.push(SymbolEntry { symbol, fixity: Fixity::Infix, group: GroupId::ASSIGNMENT });
        }
        for &symbol in BUILT_IN_PREFIXES {
            entries.push(SymbolEntry { symbol, fixity: Fixity::Prefix, group: GroupId::TIGHTEST });
        }
        for later in LATER_OPERATORS {
            if self.has_prelude
                && !self.symbols.contains_key(&(Fixity::Infix as u32, later.symbol))
                && let Some(&group) = self.by_name.get(&(0, later.group))
            {
                let group = GroupId::declared(group);
                entries.push(SymbolEntry { symbol: later.symbol, fixity: Fixity::Infix, group });
            }
        }
        for ((_, symbol), joined) in std::mem::take(&mut self.symbols) {
            let fixity = joined.first.fixity;
            let is_infix = fixity == Fixity::Infix;
            if joined.group.is_none() && is_infix && !self.table.incomplete && !ASSIGNMENTS.contains(&symbol) {
                let message = format!("the infix operator `{symbol}` joins no precedence group: `@precedence(.add)`");
                let operator = symbol_key(symbol.as_bytes(), 0..symbol.len(), fixity);
                let (place, label) = (joined.blamed, "names no group");
                self.table.problems.push(Problem { place, label, message, other: None, operator });
            }
            let ungrouped = if is_infix || self.table.incomplete { GroupId::UNKNOWN } else { GroupId::TIGHTEST };
            entries.push(SymbolEntry { symbol, fixity, group: joined.group.unwrap_or(ungrouped) });
        }
        self.table.symbols_fill(&entries);
        harness::log!(Level::Debug, "fold.table", self.groups.len() as u64, entries.len() as u64);
    }
}

/// Why a group's name resolves to none.
enum Unresolved {
    /// A failed file or import has the diagnostic, R-380.
    Reported,
    Error(String),
}

/// The relation would let a group bind tighter than itself.
struct Cycle;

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
    fn tighter(&self) -> usize {
        if self.higher { self.own } else { self.target }
    }

    fn looser(&self) -> usize {
        if self.higher { self.target } else { self.own }
    }
}

/// The imports of a file that name nothing and that one of its groups or operators is looked up behind.
fn imports_missed<'read>(
    read: &'read FilePrecedence,
    targets: &'read [Option<Imported>],
) -> impl Iterator<Item = &'read ImportBinding> {
    let failed = read.imports.iter().zip(targets).enumerate().filter(|(_, (_, target))| target.is_none());
    let is_named = |import: &ImportBinding| {
        let of_operators = read.operators_declared.iter().filter_map(|head| match head.group {
            DeclaredGroup::Named(group) => Some(group),
            DeclaredGroup::Unmarked | DeclaredGroup::Malformed => None,
        });
        let mut groups = read.relations.iter().map(|relation| relation.target).chain(of_operators);
        groups.any(|group| read.range_text(group.qualifier) == read.range_text(import.name))
    };
    let missed = failed.filter(move |(index, (import, _))| {
        read.literal_import.is_some_and(|import| import as usize == *index) || is_named(import)
    });
    missed.map(|(_, (import, _))| import)
}

/// The rank of a file in the table: the prelude, whose groups every file sees, the other files read by their outline,
/// then the files read whole, in path order each. Of two declarations that do not agree the later is in error, which so
/// is one of the program's own where one of them is.
fn file_rank(is_prelude: bool, read: &FilePrecedence) -> u8 {
    if is_prelude {
        return 0;
    }
    if read.outlined { 1 } else { 2 }
}

/// `precedence_table`'s body: every file's groups and operators, joined in the order of `file_rank`.
pub(crate) fn precedence_table_build(db: Db<'_>) -> PrecedenceTable {
    let program = Program::get(db);
    let prelude = check::prelude(db);
    let reads = queries::program_precedence(db);
    let mut ranked: Vec<(SourceFile, Arc<FilePrecedence>)> = program.files(db).iter().copied().zip(reads).collect();
    ranked.sort_by_key(|(file, read)| file_rank(Some(*file) == prelude, read));
    let (order, files): (Vec<SourceFile>, Vec<Arc<FilePrecedence>>) = ranked.into_iter().unzip();
    for (&file, read) in order.iter().zip(&files) {
        for &key in &read.unparsed {
            queries::name_note(db, file, key);
        }
    }
    if files.iter().any(|read| read.literal_awaited) {
        harness::not_supported("P6");
    }
    let positions: BTreeMap<_, usize> =
        order.iter().enumerate().map(|(position, &file)| (file.path(db).as_path(), position)).collect();
    let import_find = |path: &str| match check::import_scope(db, path)? {
        ScopeTarget::File(file) => positions.get(file.path(db).as_path()).copied().map(Imported::File),
        ScopeTarget::Directory(_) => Some(Imported::Directory),
    };
    let mut imported: Vec<Vec<Option<Imported>>> = Vec::with_capacity(files.len());
    let mut partial: Vec<bool> = Vec::with_capacity(files.len());
    let mut outlined_mistakes: Vec<OutlinedMistake> = Vec::new();
    for (&file, read) in order.iter().zip(&files) {
        let targets: Vec<Option<Imported>> =
            read.imports.iter().map(|import| import_find(read.range_text(import.path))).collect();
        let literal_import_fails = read.literal_import.is_some_and(|import| targets[import as usize].is_none());
        partial.push(read.partial || literal_import_fails);
        if read.outlined {
            let missed = imports_missed(read, &targets);
            let keys = missed.map(|import| outline::name_key([read.range_text(import.name).as_bytes()]));
            outlined_mistakes.extend(keys.map(|key| OutlinedMistake { file, key, operator: None }));
            // The checker reports a malformed mark with its declaration.
            for head in read.operators_declared.iter().filter(|head| head.group == DeclaredGroup::Malformed) {
                let symbol = read.range_text(head.symbol);
                let operator = symbol_key(symbol.as_bytes(), 0..symbol.len(), head.fixity);
                let key = head.place.declaration.signature(db) as u64;
                outlined_mistakes.push(OutlinedMistake { file, key, operator });
            }
        }
        imported.push(targets);
    }
    let whole = files.iter().zip(&imported).filter(|(read, _)| !read.outlined);
    let has_failed_import = whole.flat_map(|(_, targets)| targets).any(Option::is_none);
    let mut builder = TableBuilder {
        files: &files,
        has_prelude: prelude.is_some(),
        by_name: BTreeMap::new(),
        groups: Vec::new(),
        partial,
        edges: Vec::new(),
        tighter: GroupReach::default(),
        symbol_groups: BTreeMap::new(),
        symbols: BTreeMap::new(),
        table: PrecedenceTable {
            incomplete: files.iter().any(|read| read.broken) || has_failed_import,
            problems: files.iter().flat_map(|read| read.problems.iter().cloned()).collect(),
            ..PrecedenceTable::default()
        },
        imported,
    };
    builder.groups_join();
    builder.relations_join();
    builder.symbols_join();
    let mut table = builder.table;
    let is_outlined = |file: SourceFile| queries::file_outline(db, file).is_some();
    for problem in &table.problems {
        let declaration = problem.place.declaration;
        let file = declaration.file(db);
        if is_outlined(file) {
            let key = declaration.signature(db) as u64;
            outlined_mistakes.push(OutlinedMistake { file, key, operator: problem.operator });
        }
    }
    table.outlined_mistakes = outlined_mistakes;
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

    pub fn operator(index: usize) -> Self {
        Self(index as u32 | Self::OPERATOR_BIT)
    }

    /// An operand written as one node, which is no tree's root, `ABSENT`'s index.
    pub fn syntax(node: NodeIndex) -> Self {
        assert!(node != SyntaxTree::ROOT, "an operand stands below its declaration");
        assert!(node.0 < Self::OPERATOR_BIT, "an operand's index leaves the operator bit clear");
        Self(node.0)
    }

    pub fn get(self) -> Folded {
        match self {
            Self::ABSENT => Folded::Absent,
            Self(word) if word & Self::OPERATOR_BIT != 0 => Folded::Operator(word & !Self::OPERATOR_BIT),
            Self(word) => Folded::Syntax(NodeIndex(word)),
        }
    }
}

impl From<NodeIndex> for FoldRef {
    fn from(node: NodeIndex) -> Self {
        Self::syntax(node)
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

/// Every chain of a declaration, folded: `expression_fold`'s result. A chain that did not fold for a mistake of the
/// table, which has the error, `table_mistakes_note`, sets `awaits_table`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FoldedChains {
    /// In node order, one per `Chain` node of the copy.
    pub chains: Vec<FoldedChain>,
    /// The chains' trees one after another, each in post-order, its root last.
    pub nodes: Vec<FoldNode>,
    /// The entries of `requires` clauses that are operators over operands, each a run of its clause's chain, by its
    /// first node: an `and` between two entries is no operator, R-240.
    pub entries: Vec<FoldedChain>,
    /// At most one per chain and per entry, positioned in the copy.
    pub diagnostics: Vec<Diagnostic>,
    pub awaits_table: bool,
}

impl FoldedChains {
    /// The root of the tree a `Chain` node folded into; `None` when it did not, its error reported.
    pub fn root(&self, chain: NodeIndex) -> Option<FoldRef> {
        let found = self.chains.binary_search_by_key(&chain, |folded| folded.chain).ok()?;
        self.chains[found].root
    }

    /// The root of the tree a clause's entry folded into, by the entry's first node; `None` when it did not.
    pub fn entry_root(&self, first: NodeIndex) -> Option<FoldRef> {
        self.entries.iter().find(|folded| folded.chain == first)?.root
    }

    /// The bytes a tree spans in the copy, its operators included.
    pub fn span(&self, tree: &SyntaxTree, folded: FoldRef) -> TextRange {
        self.edges(folded).map_or([0, 0], |[first, last]| [tree.byte_range(first).start, tree.byte_range(last).end])
    }

    /// The first and the last node a tree writes, operators among them; `None` for an absent operand.
    pub fn edges(&self, folded: FoldRef) -> Option<[NodeIndex; 2]> {
        Some([self.outermost_node(folded, |node| node.left)?, self.outermost_node(folded, |node| node.right)?])
    }

    /// The syntax node at the end of the side `child` descends: an operand, or an operator with none there.
    fn outermost_node(&self, mut folded: FoldRef, child: impl Fn(&FoldNode) -> FoldRef) -> Option<NodeIndex> {
        loop {
            match folded.get() {
                Folded::Absent => return None,
                Folded::Syntax(node) => return Some(node),
                Folded::Operator(index) => {
                    let node = &self.nodes[index as usize];
                    folded = child(node);
                    if folded == FoldRef::ABSENT {
                        return Some(node.operator);
                    }
                }
            }
        }
    }

    /// The indices of an operator's whole tree in `nodes`, the operator's own last.
    pub fn tree_nodes(&self, operator: u32) -> std::ops::Range<usize> {
        let mut first = operator;
        loop {
            let node = &self.nodes[first as usize];
            first = match (node.left.get(), node.right.get()) {
                (Folded::Operator(index), _) | (_, Folded::Operator(index)) => index,
                _ => return first as usize..operator as usize + 1,
            };
        }
    }

    /// The tree written with every pair of parentheses, its operands as the source writes them, `((a * b) + c)`.
    pub fn text(&self, syntax: &DeclarationSyntax, root: FoldRef) -> String {
        let view = CopyView::new(syntax);
        let mut text = String::new();
        // What is still to write, the next last.
        let mut pieces = vec![TextPiece::Tree(root)];
        while let Some(piece) = pieces.pop() {
            match piece {
                TextPiece::Text(words) => text.push_str(words),
                TextPiece::Operator(operator) => text.push_str(view.first_text(operator)),
                TextPiece::Tree(folded) => match folded.get() {
                    Folded::Absent => {}
                    Folded::Syntax(operand) => text.push_str(view.text(view.tree.byte_range(operand))),
                    Folded::Operator(index) => {
                        pieces.extend(operator_pieces(&view, self.nodes[index as usize]).into_iter().rev());
                    }
                },
            }
        }
        text
    }
}

/// A part of a tree written as text.
enum TextPiece {
    Tree(FoldRef),
    Text(&'static str),
    Operator(NodeIndex),
}

/// An operator in its parentheses: an infix spaced on both sides, a word prefix from its operand.
fn operator_pieces(view: &CopyView<'_>, node: FoldNode) -> [TextPiece; 7] {
    let is_word = view.first_text(node.operator).starts_with(|first: char| first.is_alphabetic());
    let is_infix = node.left != FoldRef::ABSENT && node.right != FoldRef::ABSENT;
    let space_before = if is_infix { " " } else { "" };
    let space_after = if is_infix || is_word { " " } else { "" };
    [
        TextPiece::Text("("),
        TextPiece::Tree(node.left),
        TextPiece::Text(space_before),
        TextPiece::Operator(node.operator),
        TextPiece::Text(space_after),
        TextPiece::Tree(node.right),
        TextPiece::Text(")"),
    ]
}

/// A child of a chain as the fold reads it: an operand stands alone, `Nullary`, as a nullary operator does, its group
/// unread.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ChainItem {
    node: NodeIndex,
    group: GroupId,
    fixity: Fixity,
}
const _: () = assert!(size_of::<ChainItem>() == 12);

/// An operator whose right operand is still open, and its left one, absent for a prefix.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct OpenOperator {
    operator: NodeIndex,
    group: GroupId,
    left: FoldRef,
}
const _: () = assert!(size_of::<OpenOperator>() == 12);

/// Why a chain does not fold. `Reported` is one that another diagnostic explains, the parser's; `Unordered` one whose
/// operators the table cannot order, for a mistake or a failed import that has its own diagnostic.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum FoldStop {
    Reported,
    Unordered,
    Undeclared(NodeIndex),
    /// A second operator of a group that does not chain.
    NoChain(NodeIndex),
    /// Two operators whose groups no path joins, and the operand between them as far as it folded, absent before a
    /// prefix.
    Unrelated {
        open: GroupedOperator,
        next: GroupedOperator,
        folded: FoldRef,
    },
    /// A grouped prefix right of a tighter operator, or a grouped postfix left of one, with the postfix's tree.
    Exposed {
        unary: GroupedOperator,
        tighter: GroupedOperator,
        folded: FoldRef,
    },
}

/// An operator an error names, with its group.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct GroupedOperator {
    operator: NodeIndex,
    group: GroupId,
}

thread_local! {
    /// The folder's stack between two declarations, so that a fold allocates for its result alone.
    static PENDING: Cell<Vec<OpenOperator>> = const { Cell::new(Vec::new()) };
}

struct ChainFolder<'fold> {
    view: CopyView<'fold>,
    table: &'fold PrecedenceTable,
    /// The open operators, each looser than the one above it, or of its group where that folds from the right.
    open_operators: Vec<OpenOperator>,
    folded: FoldedChains,
}

/// The chains of a tree's `requires` clauses that are not one operator tree each.
#[derive(Default)]
pub(crate) struct RequiresClauses {
    /// The clauses' whole conditions, whose entries an `and` joins and which fold each on its own, R-240.
    conditions: Vec<NodeIndex>,
    /// The shapes a membership test joins by `+`, `T: Ordered + Hashable`, which are names and no operands.
    shapes: Vec<NodeIndex>,
}

impl RequiresClauses {
    pub(crate) fn of(tree: &SyntaxTree) -> Self {
        let nodes = tree.kinds.iter().enumerate().filter(|&(_, &kind)| kind == NodeKind::Requires);
        let conditions: Vec<NodeIndex> = nodes.filter_map(|(index, _)| tree.slot(NodeIndex(index as u32), 0)).collect();
        let mut shapes = Vec::new();
        let mut open = conditions.clone();
        while let Some(node) = open.pop() {
            match tree.kind(node) {
                NodeKind::Named => shapes.extend(tree.slot(node, 1)),
                // An element `name: T` holds a type.
                NodeKind::Tuple => open.extend(tree.children(node).filter(|&item| tree.kind(item) != NodeKind::Named)),
                _ => open.extend(tree.children(node)),
            }
        }
        Self { conditions, shapes }
    }

    /// Whether `expression_fold` folds a chain, a condition when it folds one of its entries.
    pub(crate) fn chain_folds(&self, tree: &SyntaxTree, source: &[u8], chain: NodeIndex) -> bool {
        if self.conditions.contains(&chain) {
            return entries_to_fold(CopyView { tree, source }, chain).next().is_some();
        }
        !self.shapes.contains(&chain)
    }
}

/// The entries of a clause's condition that are operators over operands, each a run of the condition's children. An
/// entry with an `is`, `meta.kind(T) is .pointer`, asks for a pattern and is read by its shape.
fn entries_to_fold<'syntax>(view: CopyView<'syntax>, condition: NodeIndex) -> impl Iterator<Item = &'syntax [u32]> {
    let is_word = move |child: u32, word: &str| {
        view.tree.kind(NodeIndex(child)) == NodeKind::Operator && view.first_text(NodeIndex(child)) == word
    };
    let entries = chain_children(view.tree, condition).split(move |&child| is_word(child, "and"));
    entries.filter(move |entry| entry.len() > 1 && !entry.iter().any(|&child| is_word(child, "is")))
}

/// Folds the chains of a copy by the part of the program's table that its operators name, or by the whole table where
/// nothing declares one of them.
pub(crate) fn copy_chains_fold(db: Db<'_>, syntax: &DeclarationSyntax) -> FoldedChains {
    if !syntax.tree.kinds.contains(&NodeKind::Chain) {
        return FoldedChains::default();
    }
    let part = operators_named(syntax).and_then(|operators| queries::precedence_part(db, Program::get(db), operators));
    let table = part.unwrap_or_else(|| queries::precedence_table(db));
    let folded = chains_fold(syntax, &table);
    table_mistakes_note(db, syntax, &folded);
    folded
}

/// Notes the table's mistakes in files read by their outline as read, where a chain of the copy did not fold for one:
/// the chain has no error of its own, so what it waits for must be reported. Of the mistakes about one operator only
/// those of the copy's.
pub(crate) fn table_mistakes_note(db: Db<'_>, syntax: &DeclarationSyntax, folded: &FoldedChains) {
    if !folded.awaits_table {
        return;
    }
    let operators = operators_named(syntax);
    let is_awaited = |mistake: &&OutlinedMistake| match (mistake.operator, &operators) {
        (Some(operator), Some(named)) => named.contains(&operator),
        _ => true,
    };
    for mistake in queries::precedence_table(db).outlined_mistakes.iter().filter(is_awaited) {
        queries::name_note(db, mistake.file, mistake.key);
    }
}

/// The operators of a copy, each once as `symbol_key` writes it, sorted; `None` where one is too long for a key.
fn operators_named(syntax: &DeclarationSyntax) -> Option<Vec<u64>> {
    let view = CopyView::new(syntax);
    let nodes = (0..syntax.tree.kinds.len() as u32).map(NodeIndex);
    let operators = nodes.filter_map(|node| operator_read(view, node));
    let keys = operators.map(|(range, fixity)| symbol_key(view.source, range, fixity));
    let mut keys = keys.collect::<Option<Vec<u64>>>()?;
    keys.sort_unstable();
    keys.dedup();
    Some(keys)
}

/// Whether the program declares a symbol of at most `SYMBOL_KEY_BYTES` bytes in this fixity.
pub(crate) fn is_declared(db: Db<'_>, symbol: &str, fixity: Fixity) -> bool {
    let operator = symbol_key(symbol.as_bytes(), 0..symbol.len(), fixity).expect("the symbol fits a key");
    queries::precedence_part(db, Program::get(db), vec![operator]).is_some()
}

/// `expression_fold`'s body: every chain of the copy folded by the table, nested chains each on its own, and of a
/// `requires` clause each entry.
///
/// The fold is precedence climbing with an explicit stack over a partial order, one comparison per operator pushed and
/// one per operator popped, so a chain of any length folds in linear time and without recursion. The trees are
/// `FoldNode`s in post-order beside the syntax tree, whose nodes stay as they were parsed. A chain that does not fold
/// has no root and one diagnostic, or none where a file or an import that failed already gave its own, R-380.
pub fn chains_fold(syntax: &DeclarationSyntax, table: &PrecedenceTable) -> FoldedChains {
    let kinds = syntax.tree.kinds.as_slice();
    let mut chain_count = 0;
    let mut operator_count = 0;
    let mut has_clauses = false;
    for &kind in kinds {
        has_clauses |= kind == NodeKind::Requires;
        chain_count += usize::from(kind == NodeKind::Chain);
        operator_count += usize::from(kind == NodeKind::Operator);
    }
    if chain_count == 0 {
        return FoldedChains::default();
    }
    let view = CopyView::new(syntax);
    let mut open_operators = PENDING.take();
    scratch_reserve(&mut open_operators);
    let mut folder = ChainFolder {
        view,
        table,
        open_operators,
        folded: FoldedChains {
            chains: Vec::with_capacity(chain_count),
            nodes: Vec::with_capacity(operator_count),
            entries: Vec::new(),
            diagnostics: Vec::new(),
            awaits_table: false,
        },
    };
    let of_kind = |wanted: NodeKind| {
        let nodes = kinds.iter().enumerate().filter(move |&(_, &kind)| kind == wanted);
        nodes.map(|(index, _)| NodeIndex(index as u32))
    };
    let clauses = if has_clauses { RequiresClauses::of(&syntax.tree) } else { RequiresClauses::default() };
    for chain in of_kind(NodeKind::Chain).filter(|chain| !clauses.shapes.contains(chain)) {
        if clauses.conditions.contains(&chain) {
            folder.clause_fold(chain);
            continue;
        }
        let root = folder.run_fold(chain, items_read(view, table, chain_children(&syntax.tree, chain)));
        folder.folded.chains.push(FoldedChain { chain, root });
    }
    harness::counter!("fold.chains", folder.folded.chains.len() as u64);
    harness::counter!("fold.nodes", folder.folded.nodes.len() as u64);
    PENDING.set(folder.open_operators);
    folder.folded
}

fn chain_children(tree: &SyntaxTree, chain: NodeIndex) -> &[u32] {
    let [start, end] = tree.data(chain);
    tree.extra.get(start as usize..end as usize).unwrap_or_default()
}

/// A chain's children, or a run of them, as the fold reads them.
fn items_read<'syntax>(
    view: CopyView<'syntax>,
    table: &'syntax PrecedenceTable,
    children: &'syntax [u32],
) -> impl Iterator<Item = ChainItem> + Clone + 'syntax {
    children.iter().map(move |&child| chain_item_read(view, table, NodeIndex(child)))
}

fn chain_item_read(view: CopyView<'_>, table: &PrecedenceTable, node: NodeIndex) -> ChainItem {
    let Some((range, fixity)) = operator_read(view, node) else {
        return ChainItem { node, group: GroupId::TIGHTEST, fixity: Fixity::Nullary };
    };
    ChainItem { node, group: table.symbol_group(view.source, range, fixity), fixity }
}

/// Where an operator's symbol stands in the copy, and its fixity; `None` for an operand, a nullary operator among them.
fn operator_read(view: CopyView<'_>, node: NodeIndex) -> Option<(Range<usize>, Fixity)> {
    let tree = view.tree;
    if tree.kind(node) != NodeKind::Operator {
        return None;
    }
    let fixity = Fixity::from_word(tree.data(node)[0]);
    let token = tree.main_token(node).0 as usize;
    // `Eof` ends the tokens, so an operator's token has one after it.
    let &[start, end] = tree.tokens.starts.get(token..)?.first_chunk::<2>()?;
    (fixity != Fixity::Nullary).then_some((start as usize..end as usize, fixity))
}

impl<'fold> ChainFolder<'fold> {
    /// Folds a chain, or a run of one, reporting why it does not.
    fn run_fold(&mut self, chain: NodeIndex, items: impl Iterator<Item = ChainItem> + Clone) -> Option<FoldRef> {
        let nodes_before = self.folded.nodes.len();
        match self.items_fold(items.clone()) {
            Ok(root) => Some(root),
            Err(stop) => {
                self.stop_report(chain, &items.collect::<Vec<ChainItem>>(), stop);
                self.folded.nodes.truncate(nodes_before);
                None
            }
        }
    }

    /// Folds each entry of a clause that is an operator over operands.
    fn clause_fold(&mut self, condition: NodeIndex) {
        let (view, table) = (self.view, self.table);
        for entry in entries_to_fold(view, condition) {
            let root = self.run_fold(condition, items_read(view, table, entry));
            self.folded.entries.push(FoldedChain { chain: NodeIndex(entry[0]), root });
        }
    }

    /// Folds a chain's items, appending its operators in post-order.
    fn items_fold(&mut self, items: impl Iterator<Item = ChainItem>) -> Result<FoldRef, FoldStop> {
        self.open_operators.clear();
        // The operand just read or folded, absent where one is to come.
        let mut operand = FoldRef::ABSENT;
        // The postfix the operand ends in, exposed to the infix after it.
        let mut postfix: Option<GroupedOperator> = None;
        for ChainItem { node, group, fixity } in items {
            let operand_due = operand == FoldRef::ABSENT;
            let opens_operand = matches!(fixity, Fixity::Nullary | Fixity::Prefix);
            if operand_due != opens_operand {
                return Err(FoldStop::Reported);
            }
            let next = GroupedOperator { operator: node, group };
            match fixity {
                Fixity::Nullary => operand = FoldRef(node.0),
                Fixity::Prefix => {
                    self.prefix_check(next)?;
                    self.open_operators.push(OpenOperator { operator: node, group, left: FoldRef::ABSENT });
                }
                Fixity::Postfix => {
                    let left = self.tighter_operators_close(next, operand)?;
                    operand = self.fold_node_push(FoldNode { operator: node, left, right: FoldRef::ABSENT });
                    postfix = Some(next);
                }
                Fixity::Infix => {
                    if group == GroupId::UNDECLARED {
                        return Err(FoldStop::Undeclared(node));
                    }
                    if let Some(postfix) = postfix.take() {
                        self.postfix_check(postfix, next, operand)?;
                    }
                    let left = self.tighter_operators_close(next, operand)?;
                    self.open_operators.push(OpenOperator { operator: node, group, left });
                    operand = FoldRef::ABSENT;
                }
            }
        }
        if operand == FoldRef::ABSENT {
            return Err(FoldStop::Reported);
        }
        while let Some(open) = self.open_operators.pop() {
            operand = self.open_operator_close(open, operand);
        }
        Ok(operand)
    }

    fn fold_node_push(&mut self, node: FoldNode) -> FoldRef {
        self.folded.nodes.push(node);
        FoldRef::operator(self.folded.nodes.len() - 1)
    }

    /// Gives an open operator its right operand.
    fn open_operator_close(&mut self, open: OpenOperator, right: FoldRef) -> FoldRef {
        self.fold_node_push(FoldNode { operator: open.operator, left: open.left, right })
    }

    /// A prefix stands right of the last open operator unless that one is tighter or unrelated.
    fn prefix_check(&self, next: GroupedOperator) -> Result<(), FoldStop> {
        let Some(open) = self.open_operators.last() else { return Ok(()) };
        let beside = GroupedOperator { operator: open.operator, group: open.group };
        let folded = FoldRef::ABSENT;
        match self.table.order(open.group, next.group) {
            Order::Looser | Order::SameLeft | Order::SameRight => Ok(()),
            Order::SameNone => Err(FoldStop::NoChain(next.operator)),
            Order::Tighter => Err(FoldStop::Exposed { unary: next, tighter: beside, folded }),
            Order::Unrelated => Err(FoldStop::Unrelated { open: beside, next, folded }),
            Order::Unknown => Err(FoldStop::Unordered),
        }
    }

    /// A postfix stands left of an infix unless that one is tighter or unrelated; `folded` is the postfix's tree.
    fn postfix_check(&self, postfix: GroupedOperator, next: GroupedOperator, folded: FoldRef) -> Result<(), FoldStop> {
        match self.table.order(postfix.group, next.group) {
            Order::Tighter | Order::SameLeft | Order::SameRight => Ok(()),
            Order::SameNone => Err(FoldStop::NoChain(next.operator)),
            Order::Looser => Err(FoldStop::Exposed { unary: postfix, tighter: next, folded }),
            Order::Unrelated => Err(FoldStop::Unrelated { open: postfix, next, folded }),
            Order::Unknown => Err(FoldStop::Unordered),
        }
    }

    /// Closes every open operator that takes `operand` before `next` does, and returns what `next` takes.
    fn tighter_operators_close(&mut self, next: GroupedOperator, mut operand: FoldRef) -> Result<FoldRef, FoldStop> {
        while let Some(&open) = self.open_operators.last() {
            let order = self.table.order(open.group, next.group);
            match order {
                Order::Tighter | Order::SameLeft | Order::Unrelated => {}
                Order::Looser | Order::SameRight => break,
                Order::SameNone => return Err(FoldStop::NoChain(next.operator)),
                Order::Unknown => return Err(FoldStop::Unordered),
            }
            self.open_operators.pop();
            operand = self.open_operator_close(open, operand);
            if order == Order::Unrelated {
                let open = GroupedOperator { operator: open.operator, group: open.group };
                return Err(FoldStop::Unrelated { open, next, folded: operand });
            }
        }
        Ok(operand)
    }

    /// Whether the items fold without an error.
    fn can_fold(&mut self, items: impl Iterator<Item = ChainItem>) -> bool {
        self.items_fold(items).is_ok()
    }

    /// The end of what the prefix at `start` takes in parentheses of its own: the first operator after its operand
    /// that does not bind tighter.
    fn prefix_end(&self, items: &[ChainItem], start: usize) -> usize {
        let group = items[start].group;
        let ends = |item: &ChainItem| {
            matches!(item.fixity, Fixity::Infix | Fixity::Postfix)
                && self.table.order(item.group, group) != Order::Tighter
        };
        items[start..].iter().position(ends).map_or(items.len(), |length| start + length)
    }

    /// Gives a chain that did not fold its one diagnostic, or none where another says why.
    fn stop_report(&mut self, chain: NodeIndex, items: &[ChainItem], stop: FoldStop) {
        let position = |node: NodeIndex| items.iter().position(|item| item.node == node).unwrap_or(0);
        let diagnostic = match stop {
            FoldStop::Reported => return,
            FoldStop::Unordered => {
                self.folded.awaits_table = true;
                return;
            }
            FoldStop::Undeclared(operator) => self.error_undeclared(chain, items, position(operator)),
            FoldStop::NoChain(operator) => self.error_no_chain(operator),
            FoldStop::Unrelated { open, next, folded } => {
                let grouped = self.grouped_extent(items, position(next.operator), folded);
                self.error_unrelated(open, next, grouped)
            }
            FoldStop::Exposed { unary, tighter, folded } => {
                let is_certain = self.is_extent_certain(items, position(unary.operator));
                let grouped = self.grouped_extent(items, position(unary.operator), folded);
                self.error_exposed(unary, tighter, is_certain, grouped)
            }
        };
        self.folded.diagnostics.push(diagnostic);
    }

    /// The bytes the fix puts in parentheses: those of `folded`, or before a prefix, where nothing is folded yet, what
    /// the prefix at `position` takes.
    fn grouped_extent(&self, items: &[ChainItem], position: usize, folded: FoldRef) -> TextRange {
        if folded != FoldRef::ABSENT {
            return self.folded.span(self.view.tree, folded);
        }
        let end = self.prefix_end(items, position);
        let [first_byte, _] = self.view.span(items[position].node);
        let [_, last_byte] = self.view.span(items[end - 1].node);
        [first_byte, last_byte]
    }

    /// Whether the exposed prefix or postfix at `position` has one operand its parentheses can hold, and the chain
    /// folds once they stand. After a prefix nothing but prefixes and the last operand may follow, `a == not not b`:
    /// any operator after the operand could stand inside or outside. A postfix takes the chain's first operand alone,
    /// `n.. * x`.
    fn is_extent_certain(&mut self, items: &[ChainItem], position: usize) -> bool {
        let is_prefix = items[position].fixity == Fixity::Prefix;
        let grouped = if is_prefix { position..items.len() } else { 0..position + 1 };
        let has_one_operand = if is_prefix {
            items[position..items.len() - 1].iter().all(|item| item.fixity == Fixity::Prefix)
        } else {
            position == 1
        };
        if !has_one_operand || !self.can_fold(items[grouped.clone()].iter().copied()) {
            return false;
        }
        let parenthesized = ChainItem { fixity: Fixity::Nullary, ..items[position] };
        let before = items[..grouped.start].iter().copied();
        let after = items[grouped.end..].iter().copied();
        self.can_fold(before.chain([parenthesized]).chain(after))
    }

    fn operator_span(&self, operator: NodeIndex) -> Span {
        let [start, end] = self.view.span(operator);
        Span::new(FileId(0), start, end)
    }

    fn group_label(&self, beside: GroupedOperator) -> String {
        format!("joins {}", self.table.group_name(beside.group))
    }

    /// Two operators whose groups no path joins; `grouped` is the tree the fix parenthesizes, one of the two readings.
    fn error_unrelated(&self, open: GroupedOperator, next: GroupedOperator, grouped: TextRange) -> Diagnostic {
        let (left, right) = (self.view.first_text(open.operator), self.view.first_text(next.operator));
        let message = format!("`{left}` and `{right}` have no order between them; one needs parentheses");
        let diagnostic = Diagnostic::error(Code::ParenthesesNeeded, message)
            .with_primary(self.operator_span(next.operator), self.group_label(next))
            .with_secondary(self.operator_span(open.operator), self.group_label(open))
            .with_help(format!("group `{}` first, or parenthesize the other", self.view.text(grouped[0]..grouped[1])));
        parenthesized(diagnostic, Applicability::Suggested, grouped)
    }

    /// A grouped prefix right of a tighter operator, or a grouped postfix left of one: `a == not b`, `n.. * x`.
    fn error_exposed(
        &self,
        unary: GroupedOperator,
        tighter: GroupedOperator,
        is_certain: bool,
        grouped: TextRange,
    ) -> Diagnostic {
        let (symbol, beside) = (self.view.first_text(unary.operator), self.view.first_text(tighter.operator));
        let side = if unary.operator.0 > tighter.operator.0 { "right" } else { "left" };
        let message = format!("`{symbol}` binds looser than `{beside}` and stands {side} of it; it needs parentheses");
        let diagnostic = Diagnostic::error(Code::ParenthesesNeeded, message)
            .with_primary(self.operator_span(unary.operator), self.group_label(unary))
            .with_secondary(self.operator_span(tighter.operator), self.group_label(tighter))
            .with_help(format!("group `{}`", self.view.text(grouped[0]..grouped[1])));
        let applicability = if is_certain { Applicability::Certain } else { Applicability::Suggested };
        parenthesized(diagnostic, applicability, grouped)
    }

    /// A second operator of a group whose `associativity` is `.none`.
    fn error_no_chain(&self, operator: NodeIndex) -> Diagnostic {
        let symbol = self.view.first_text(operator);
        let message = format!("`{symbol}` does not chain: its group is `associativity = .none`; parenthesize one pair");
        Diagnostic::error(Code::ChainInvalid, message).with_primary(self.operator_span(operator), "a second operator")
    }

    /// Whether `infix` in place of the operator at `position` is what the writer meant, by where the chain stands: an
    /// assignment where one does, a statement, a literal's field or `with`'s operand, R-269, and another operator
    /// anywhere but as a whole statement, which would drop its value.
    fn is_infix_meant(&self, chain: NodeIndex, items: &[ChainItem], position: usize, infix: &str) -> bool {
        let tree = self.view.tree;
        let is_assignment = ASSIGNMENTS.contains(&infix);
        let holds_chain = |&node: &NodeIndex| tree.children(node).any(|child| child == chain);
        let Some(parent) = (0..tree.count()).map(NodeIndex).find(holds_chain) else { return !is_assignment };
        let is_statement =
            tree.kind(parent) == NodeKind::ExpressionStatement && tree.last_token(parent) != tree.last_token(chain);
        if !is_assignment {
            return !is_statement;
        }
        match tree.kind(parent) {
            NodeKind::ItemList => {
                let names_field = matches!(tree.kind(items[0].node), NodeKind::Identifier | NodeKind::EnumLiteral);
                infix == "=" && position == 1 && names_field
            }
            NodeKind::Form => infix == "=" && self.view.first_text(parent) == "with",
            _ => is_statement,
        }
    }

    /// An infix run no scope declares, R-257. One written unspaced that is an infix and a prefix, `x=-1`, gets the
    /// spaces that make it both, a certain edit when nothing else is as likely meant and the chain then folds.
    fn error_undeclared(&mut self, chain: NodeIndex, items: &[ChainItem], position: usize) -> Diagnostic {
        let operator = items[position].node;
        let symbol = self.view.first_text(operator);
        let span = self.operator_span(operator);
        let message = format!("no scope declares an infix operator `{symbol}`");
        let mut diagnostic = Diagnostic::error(Code::OperatorUnknown, message).with_primary(span, "this operator");
        if symbol == "!" {
            let help = "`!` stands after a value; a function that may fail returns a `Result(T, E)`";
            diagnostic = diagnostic.with_help(help);
        }
        let Some(joined) = self.joined_operators(operator) else { return diagnostic };
        let JoinedOperators { infix, prefix } = joined;
        let parts = [
            ChainItem { node: operator, group: self.symbol_group_find(infix, Fixity::Infix), fixity: Fixity::Infix },
            ChainItem { node: operator, group: self.symbol_group_find(prefix, Fixity::Prefix), fixity: Fixity::Prefix },
        ];
        let before = items[..position].iter().copied();
        let after = items[position + 1..].iter().copied();
        // `a&&b` and `a**b` are rather another language's operators.
        let is_foreign = matches!(prefix, "&" | "*") && !ASSIGNMENTS.contains(&infix);
        let is_certain = !is_foreign
            && self.can_fold(before.chain(parts).chain(after))
            && self.is_infix_meant(chain, items, position, infix);
        let applicability = if is_certain { Applicability::Certain } else { Applicability::Suggested };
        diagnostic
            .with_help(format!("a run of symbols is one operator; `{infix}` and a prefix `{prefix}` take a space"))
            .with_edit(applicability, span, format!(" {infix} {prefix}"))
    }

    /// The infix and the prefix that an operator's run is when written without a space before it, the longest infix
    /// first.
    fn joined_operators(&self, operator: NodeIndex) -> Option<JoinedOperators<'fold>> {
        let tokens = &self.view.tree.tokens;
        let token = self.view.tree.main_token(operator).0;
        let is_unspaced = token > 0 && !tokens.kind(TokenIndex(token - 1)).is_trivia();
        if !is_unspaced {
            return None;
        }
        let before_number = tokens.kind(TokenIndex(token + 1)) == TokenKind::Number;
        let symbol = self.view.first_text(operator);
        for at in (1..symbol.len()).rev() {
            let Some((infix, prefix)) = symbol.split_at_checked(at) else { continue };
            let is_infix = self.symbol_group_find(infix, Fixity::Infix) != GroupId::UNDECLARED;
            let is_prefix = self.table.declares(prefix, Fixity::Prefix) || (prefix == "-" && before_number);
            if is_infix && is_prefix {
                return Some(JoinedOperators { infix, prefix });
            }
        }
        None
    }

    fn symbol_group_find(&self, symbol: &str, fixity: Fixity) -> GroupId {
        self.table.symbol_group(symbol.as_bytes(), 0..symbol.len(), fixity)
    }
}

/// `=-` of `x=-1`.
struct JoinedOperators<'syntax> {
    infix: &'syntax str,
    prefix: &'syntax str,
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
    use crate::database::{Database, SourceText, shaders_refused};
    use crate::loader::{Layout, Library};

    const MAIN: &str = "/project/main.nl";
    const CORE: &str = "/toolchain/language/core.nl";

    /// `language/core`'s groups, R-269, and a head for each symbol of its table, prefix `not` and every `..` among
    /// them.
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
        let database = program_faulty(core, files);
        for &file in database.files() {
            let diagnostics = database.file_diagnostics(file);
            assert!(diagnostics.is_empty(), "{} parses: {diagnostics:?}", database.path(file).display());
        }
        database
    }

    /// A program of `core`, `std/meta` and `files`, whose texts may hold syntax errors.
    fn program_faulty(core: &str, files: &[(&str, &str)]) -> Database {
        let layout = Layout {
            library: Library::of_scopes("/toolchain", &["engine", "std"]),
            project: PathBuf::from("/project"),
        };
        let mut database = Database::new(layout, 1, shaders_refused);
        let mut paths = vec![PathBuf::from(CORE), PathBuf::from("/toolchain/std/meta.nl")];
        let mut texts = vec![core.to_owned(), "scope meta;\n".to_owned()];
        for (path, text) in files {
            paths.push(PathBuf::from(path));
            texts.push((*text).to_owned());
        }
        database.apply_edit(&paths, texts.into_iter().map(|text| SourceText::read(text.into_bytes())).collect());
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
        phase_reached(&program(&core(), files))
    }

    fn phase_reached(database: &Database) -> Option<&'static str> {
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| database.precedence_table()));
        ran.err().map(|payload| payload.downcast_ref::<harness::crash::NotSupported>().expect("not supported yet").0)
    }

    #[test]
    fn a_held_program_is_edited_past_a_literal_that_waits_for_its_phase() {
        let core = core();
        let waiting = "scope main;\n\nconst .{ meta } := value;\nconst GROUPS := meta.precedence_groups(.{});\n";
        let operators = format!("scope operators;\n\n@precedence(.add) {INFIX}");
        let mut database = program_faulty(&core, &[(MAIN, waiting)]);
        database.precedence_hold();
        let mut write = |path: &str, text: &str| {
            database.apply_edit(&[PathBuf::from(path)], vec![SourceText::read(text.as_bytes().to_vec())]);
            phase_reached(&database)
        };
        assert_eq!(write("/project/operators.nl", &operators), Some("P6"));
        assert_eq!(write(MAIN, &function("a + b <+> c")), None);
        assert_eq!(write(MAIN, waiting), Some("P6"));
        assert_eq!(write(MAIN, &function("a + b <+> c")), None);
        assert_eq!(tree(&database, "value").as_deref(), Some("((a + b) <+> c)"));
        assert_eq!(problems(&database, MAIN), []);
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
    fn a_held_table_follows_every_edit_as_a_fresh_program_reads_it() {
        const OPERATORS: &str = "/project/operators.nl";
        let core = core();
        let main = function("a + b <+> c");
        let grouped = |group: &str| format!("scope operators;\n\n@precedence(.{group}) {INFIX}");
        let added = grouped("add");
        // An error in the function's body, one in its mark, and one that ends the group literal early.
        let body_faulty = added.replace("return left;", "return left +;");
        let head_faulty = added.replace("(.add)", "(.add");
        let literal = "\nconst meta := scope \"std/meta\";\nconst GROUPS := meta.precedence_groups(.{\n    \
                       .merge = .{ higher_than = .{ .add } },\n});\n";
        let declared = grouped("merge") + literal;
        let literal_faulty = declared.replace("});", "");
        // A string left open takes the operator with it, to the file's end or to the next quote, wherever that stands.
        let string_open = added.replacen("\n\n", "\n\nconst early := fn() {\n    let text := \"abc;\n};\n\n", 1);
        let followed = |late: &str| format!("{string_open}\nconst late := fn() {{\n    let late := {late};\n}};\n");
        let strings = ["\"done\"", "'\"'", "\"https://example.com\"", "\"say \\\"hi\""].map(followed);
        let mut faulty_texts = vec![&body_faulty, &head_faulty, &literal_faulty, &string_open];
        faulty_texts.extend(&strings);
        for faulty in &faulty_texts {
            let database = program_faulty(&core, &[(MAIN, &main), (OPERATORS, faulty)]);
            let file = database.file(std::path::Path::new(OPERATORS)).expect("the file is held");
            assert!(!database.file_diagnostics(file).is_empty(), "a syntax error stands in {faulty}");
            assert_eq!(problems(&database, MAIN), [], "nothing is said of an operator lost in {faulty}");
        }
        let read = |database: &Database, paths: &[&str]| {
            let messages = |path: &&str| -> Vec<String> {
                problems(database, path).into_iter().map(|problem| problem.message).collect()
            };
            (tree(database, "value"), paths.iter().map(messages).collect::<Vec<_>>())
        };
        let mut database = program(&core, &[(MAIN, &main)]);
        database.precedence_hold();
        assert_eq!(read(&database, &[MAIN]), read(&program(&core, &[(MAIN, &main)]), &[MAIN]));
        // The first adds the file; each text then follows each other one, so every group and head appears and vanishes.
        let none = "scope operators;\n".to_owned();
        let multiplied = grouped("multiply");
        let mut texts = vec![&none, &added, &declared, &multiplied];
        texts.extend(&faulty_texts);
        for &from in &texts {
            for &to in &texts {
                for text in [from, to] {
                    database.apply_edit(&[PathBuf::from(OPERATORS)], vec![SourceText::read(text.clone().into_bytes())]);
                }
                let fresh = program_faulty(&core, &[(MAIN, &main), (OPERATORS, to)]);
                let paths = [MAIN, OPERATORS];
                assert_eq!(read(&database, &paths), read(&fresh, &paths), "from {from} to {to}");
            }
        }
        // A file before every other one by path moves each file's place in the held list.
        let first = "/project/a.nl";
        let unrelated = format!("scope a;\n\n@precedence(.shift) {}", INFIX.replace("<+>", "<->"));
        database.apply_edit(
            &[PathBuf::from(first), PathBuf::from(OPERATORS)],
            [&unrelated, &added].map(|text| SourceText::read(text.clone().into_bytes())).to_vec(),
        );
        let fresh = program(&core, &[(MAIN, &main), (OPERATORS, &added), (first, &unrelated)]);
        let paths = [MAIN, OPERATORS, first];
        assert_eq!(read(&database, &paths), read(&fresh, &paths));
    }

    #[test]
    fn a_held_program_is_edited_on_after_a_file_left_and_after_it_came_back() {
        const FIRST: &str = "/project/a.nl";
        const LAST: &str = "/project/operators.nl";
        let core = core();
        let added = |symbol: &str| format!("scope a;\n\n@precedence(.add) {}", INFIX.replace("<+>", symbol));
        let main = function("a + b <+> c");
        let edited = function("a <+> b + c");
        let texts = [(MAIN, main.as_str()), (FIRST, &added("<->")), (LAST, &added("<+>"))];
        for left in [FIRST, LAST] {
            let stays = |path: &str| path != left;
            let read = |database: &Database| (tree(database, "value"), problems(database, MAIN));
            let mut database = program(&core, &texts);
            database.precedence_hold();
            let kept =
                database.files().iter().copied().filter(|&file| database.path(file) != std::path::Path::new(left));
            database.program_set(kept.collect(), BTreeMap::new());
            let staying = |main: &str| {
                let files: Vec<(&str, &str)> = texts.iter().copied().filter(|&(path, _)| stays(path)).collect();
                let files: Vec<(&str, &str)> =
                    files.into_iter().map(|(path, text)| (path, if path == MAIN { main } else { text })).collect();
                program(&core, &files)
            };
            assert_eq!(read(&database), read(&staying(&main)), "{left} left");
            let mut write = |path: &str, text: &str| {
                database.apply_edit(&[PathBuf::from(path)], vec![SourceText::read(text.as_bytes().to_vec())]);
                read(&database)
            };
            assert_eq!(write(MAIN, &edited), read(&staying(&edited)), "an edit after {left} left");
            // It comes back with another text: what it declared before is held no more.
            let changed = added("<%>");
            let whole = |main: &str| {
                let stayed = texts[1..].iter().copied().find(|&(path, _)| path != left).expect("the other text");
                program(&core, &[(MAIN, main), stayed, (left, &changed)])
            };
            assert_eq!(write(left, &changed), read(&whole(&edited)), "{left} came back");
            assert_eq!(write(MAIN, &main), read(&whole(&main)), "an edit before the next hold");
            database.precedence_hold();
            assert_eq!(read(&database), read(&whole(&main)), "held again");
        }
    }

    /// What is written into a body in error, and whether it takes the file's operators from the table: only text that can
    /// declare an operator, a group or an import, which stands in a body once the body's end is lost.
    #[test]
    fn an_error_in_a_body_drops_the_operators_only_where_it_may_have_swallowed_one() {
        const OPERATORS: &str = "/project/operators.nl";
        let core = core();
        let main = function("a + b <+> c");
        let operators = |body: &str| {
            format!("scope operators;\n\n@precedence(.add) {INFIX}\nconst late := fn() {{\n    {body}\n}};\n")
        };
        let mut database = program(&core, &[(MAIN, &main), (OPERATORS, &operators("let a := 1;"))]);
        database.precedence_hold();
        let table = database.precedence_table();
        for (body, dropped) in [
            ("let a := 1 +;", false),
            ("const LOST := (length;", false),
            ("const LOST: u32 = 1 +;", false),
            ("const helper := fn(_: u32) { let a := (1; };", false),
            ("let .{ a := 1;", false),
            ("let text := \"a constant;", false),
            ("let text := \"abc;\n};\n\nconst LIMIT := 2;\n\nconst last := fn() {", false),
            ("let a := (1;\n\nconst (_ <-> _) := join;", true),
            ("let a := (1;\n\nconst u8.(- _) := negate;", true),
            ("let a := (1;\n\nconst GROUPS := meta.precedence_groups(.{});", true),
            ("let a := (1;\n\nconst meta := scope \"std/meta\";", true),
            ("let text := \"abc;\n};\n\nconst (_ <-> _) := join;\n\nconst last := fn() {", true),
            (
                "let text := \"abc;\n};\n\n@deprecated(\"old\") const (_ <-> _) := pick(\"x\");\n\nconst last := fn() {",
                true,
            ),
        ] {
            database.apply_edit(&[PathBuf::from(OPERATORS)], vec![SourceText::read(operators(body).into_bytes())]);
            let file = database.file(std::path::Path::new(OPERATORS)).expect("the file is held");
            assert!(!database.file_diagnostics(file).is_empty(), "a syntax error stands in {body:?}");
            assert_eq!(!Arc::ptr_eq(&table, &database.precedence_table()), dropped, "{body:?}");
            assert_eq!(problems(&database, MAIN), [], "nothing is said of an operator lost in {body:?}");
        }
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
