//! What a file or a function's body declares, from its syntax alone, and a declaration's own copy of its syntax: the
//! results of the queries of `database.rs` that read a tree, each position-free where its fields say so. In the order of
//! the file:
//! 1. `summary_build` reads a file's tree into its `FileSummary`: the declarations, the names a scope looks up in
//!    `DeclarationTable`, the imports and the names an error lost.
//! 2. `body_summary_build` reads a function's copy into what its body declares and uses, `BodySummary`.
//! 3. `subtree_copy` copies one declaration out of its file, `DeclarationSyntax`, and `signature_of` drops its body.
//! 4. `declarations_visit` places a file's declarations and those of their bodies, from its summary or its outline.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use crate::check;
use crate::database::{
    Declaration, ScopeTarget, SourceFile, SourceText, body_summary, declaration_index, file_outline, file_summary,
    name_interner, outline_declaration,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::lang::{self, name_prefix};
use crate::outline::{self, OutlineEntry};
use crate::precedence::{GROUPS_FUNCTION, RequiresClauses};
use crate::syntax::{
    NodeIndex, NodeKind, Shape, SyntaxTree, TokenIndex, TokenKind, Tokens, names_bound, parse, pattern_names_check,
    tokens_scan,
};

/// What a declaration is, from syntax alone, which name and type resolution read instead of its signature.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DeclarationKind {
    Constant,
    Function,
    Type,
    Import,
    /// Another name of what a name finds, without a type of its own: `const area := geometry.area;`, or a name of a
    /// scope pattern, `const .{ area } := geometry;`, R-021.
    Alias,
    /// A tag's value, R-073, which its declaration holds.
    Tag,
    Clause,
}

impl DeclarationKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Function => "function",
            Self::Type => "type",
            Self::Import => "import",
            Self::Alias => "alias",
            Self::Tag => "tag",
            Self::Clause => "clause",
        }
    }
}

/// Where a syntax error stands in a declaration, the first of two parts: an error in the body alone leaves the
/// signature read, so its uses check against it.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Default)]
pub enum SyntaxFault {
    #[default]
    None,
    Body,
    Signature,
}

/// The names a file's syntax errors could have lost: every name when the file did not read or a declaration's own name
/// is missing, else each name a statement with an error could have declared, `_` for an operator's.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct NamesLost {
    pub every: bool,
    /// Whether what is lost may be an operator, a precedence group or an import a group is named through, so the file's
    /// part of the precedence table is in doubt, R-269. A mistake inside one body leaves it false.
    pub precedence: bool,
    /// The names in source order, a zero byte after each: collected with every parse and searched only by a lookup that
    /// found nothing, so neither sorted nor each held once.
    pub(crate) names: Vec<u8>,
}

impl NamesLost {
    fn name_push(&mut self, name: &[u8]) {
        self.names.extend_from_slice(name);
        self.names.push(0);
    }

    /// Adds each name a run of tokens declares or, when it is a `whole` statement, spells: declared is one between a
    /// `const` and its type or value, `_` among an operator's. A whole statement in error may be any declaration. A
    /// body puts the precedence table in doubt only by text that a body seldom holds of its own, which is taken for
    /// declarations below it that it swallowed: an operator's name, a group literal's function or an import's `scope`.
    fn tokens_push(&mut self, tokens: &Tokens, source: &[u8], run: Range<u32>, whole: bool) {
        let kinds = tokens.kinds.get(run.start as usize..run.end as usize).unwrap_or_default();
        let mut declared = false;
        for (token, kind) in (run.start..).map(TokenIndex).zip(kinds) {
            match kind {
                TokenKind::Const => declared = true,
                TokenKind::Colon | TokenKind::ColonEqual => declared = false,
                TokenKind::Symbol if declared => declared = tokens.text(token, source) != b"=",
                TokenKind::Scope => self.precedence = true,
                TokenKind::Identifier => {
                    let name = tokens.text(token, source);
                    if declared || whole {
                        self.name_push(name);
                    }
                    let operator = declared && name == b"_";
                    self.precedence |= whole || operator || name == GROUPS_FUNCTION.as_bytes();
                }
                _ => {}
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.every && self.names.is_empty()
    }

    pub fn holds(&self, name: &str) -> bool {
        self.every || self.names.split(|&byte| byte == 0).any(|lost| lost == name.as_bytes() && !lost.is_empty())
    }
}

/// A declaration of a file's or a body's summary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DeclarationEntry {
    /// Its node in the summary's tree, the `Annotated` node when it carries marks.
    pub node: NodeIndex,
    /// Its name in `FileSummary::text`, a type's member's as `Counter.doubled`, empty for an
    /// operator's and for a pattern over a value, whose
    /// names R-212 binds at P6.
    pub name: [u32; 2],
    /// An alias's path in `FileSummary::text`, as `NameEntry::target` holds it, else empty.
    pub target: [u32; 2],
    /// Its place among the names of its scope pattern, 0 outside one.
    pub binding: u32,
    pub ordinal: u32,
    /// Its signature syntax hash when it is a function, else 0, held as two words.
    pub signature: [u64; 2],
    /// Where its copy starts in the summary's source, its first token's byte.
    pub start: u32,
    pub kind: DeclarationKind,
    /// Whether it is `pub`, which an import's member names need, R-021.
    pub public: bool,
    /// Whether it is a function written by its type alone, `const write: fn(...);`, which has no body to check.
    pub is_bodiless: bool,
    /// Whether `body_summary` may hold declarations of its own, the constants and function literals its body or value
    /// declares or tags, and it holds no syntax error, which skips them.
    pub holds_declarations: bool,
    /// Whether an operator chain stands in it, which `expression_fold` folds.
    pub has_chains: bool,
    pub is_tagged: bool,
    pub fault: SyntaxFault,
    pub expands: Expands,
}

/// Whether a use of a declaration may stand for what its function returns, told by its syntax alone.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Expands {
    No,
    /// A free operator's function, `(if _ {_})`, R-268.
    Operator,
    /// A function called by its name whose result is written `meta.Code`, R-255.
    Call,
}

/// A declaration of a scope's `DeclarationTable`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NameEntry {
    /// Its name in `DeclarationTable::text`.
    pub name: [u32; 2],
    /// An alias's path in `DeclarationTable::text`, its names joined by `.`, `geometry.area`, or after an import's
    /// path in quotes, its literal's text after its escapes, `"std".io.println`; else empty.
    pub target: [u32; 2],
    /// Its place among the names of its scope pattern, 0 outside one.
    pub binding: u32,
    pub declaration: Declaration,
    pub kind: DeclarationKind,
    pub public: bool,
    /// Whether a syntax error stands outside its body, so `kind` may not be the one meant.
    pub faulty: bool,
    pub expands: Expands,
}

impl NameEntry {
    fn is_import_or_alias(&self) -> bool {
        matches!(self.kind, DeclarationKind::Import | DeclarationKind::Alias)
    }
}

/// A file scope's declarations in source order with their names, kinds and visibility, sorted by name so an overload
/// set is a range: the summary without positions.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DeclarationTable {
    pub entries: Vec<NameEntry>,
    /// The entries' indices sorted by name, then source order, for `named`.
    pub order: Vec<u32>,
    /// The `name_prefix` of the name at each position of `order`.
    prefixes: Vec<u64>,
    /// The positions in `order` of the types' members, `Counter.doubled`, sorted by the name after the last `.`, then
    /// source order, for `members_named`.
    pub members: Vec<u32>,
    pub has_imports: bool,
    pub(crate) gives_arguments: bool,
    pub text: String,
}

impl DeclarationTable {
    pub(crate) fn new(summary: &FileSummary) -> Self {
        let mut names = Self::default();
        for (entry, &declaration) in summary.entries.iter().zip(&summary.declarations) {
            let name = text_push(&mut names.text, summary.text_of(entry.name));
            let target = text_push(&mut names.text, summary.text_of(entry.target));
            names.entries.push(NameEntry {
                name,
                target,
                binding: entry.binding,
                declaration,
                kind: entry.kind,
                public: entry.public,
                faulty: entry.fault == SyntaxFault::Signature,
                expands: entry.expands,
            });
        }
        // The summary's order goes by name first, so only each name's own run is left to sort.
        let mut order = summary.order.clone();
        for run in order.chunk_by_mut(|&left, &right| names.name_of(left) == names.name_of(right)) {
            run.sort_unstable();
        }
        names.order_set(order);
        names.has_imports = names.entries.iter().any(NameEntry::is_import_or_alias);
        names
    }

    pub(crate) fn order_set(&mut self, order: Vec<u32>) {
        self.prefixes = order.iter().map(|&index| name_prefix(self.name_of(index))).collect();
        self.order = order;
        let is_member = |position: &u32| self.name_of(self.order[*position as usize]).contains('.');
        let mut members: Vec<u32> = (0..self.order.len() as u32).filter(is_member).collect();
        let key = |position: u32| (self.member_of(position), self.order[position as usize]);
        members.sort_by(|&left, &right| key(left).cmp(&key(right)));
        self.members = members;
        let mut leading = self.entries.iter().filter(|entry| entry.is_import_or_alias());
        self.gives_arguments = leading.any(|entry| target_gives_arguments(self.text_of(entry.target)));
    }

    /// The name after the last `.` of the member at a position of `order`.
    fn member_of(&self, position: u32) -> &str {
        let name = self.name_of(self.order[position as usize]);
        name.rsplit_once('.').map_or(name, |(_, member)| member)
    }

    /// The positions in `order` of the members named `name`, whatever type each is of, in source order.
    pub fn members_named(&self, name: &str) -> &[u32] {
        let start = self.members.partition_point(|&position| self.member_of(position) < name);
        let count = self.members[start..].partition_point(|&position| self.member_of(position) == name);
        &self.members[start..start + count]
    }

    fn name_of(&self, index: u32) -> &str {
        self.text_of(self.entries[index as usize].name)
    }

    pub fn text_of(&self, range: [u32; 2]) -> &str {
        self.text.get(range[0] as usize..range[1] as usize).unwrap_or_default()
    }

    /// The entry of a declaration of name `name`; `None` once the file no longer declares it.
    pub fn entry(&self, name: &str, declaration: Declaration) -> Option<&NameEntry> {
        self.named(name).map(|position| self.ordered(position)).find(|entry| entry.declaration == declaration)
    }

    /// The entry of the first name that the statement of a declaration of name `name` binds: of a scope pattern its
    /// first, which holds what the pattern's import sets once.
    pub fn statement_first(&self, name: &str, declaration: Declaration) -> Option<&NameEntry> {
        let indices = self.named(name).map(|position| self.order[position] as usize);
        let index = indices.into_iter().find(|&index| self.entries[index].declaration == declaration)?;
        // The names of one pattern stand side by side.
        Some(&self.entries[index - self.entries[index].binding as usize])
    }

    /// The indices into `order` of the declarations named `name`, by binary search, source order within.
    pub fn named(&self, name: &str) -> std::ops::Range<usize> {
        let prefix = name_prefix(name);
        let alike_start = self.prefixes.partition_point(|&other| other < prefix);
        let alike = self.prefixes[alike_start..].partition_point(|&other| other == prefix);
        let alike_order = &self.order[alike_start..alike_start + alike];
        let start = alike_start + alike_order.partition_point(|&index| self.name_of(index) < name);
        // A name has few declarations, so its run is walked.
        let count = self.order[start..].iter().take_while(|&&index| self.name_of(index) == name).count();
        start..start + count
    }

    /// The entries of the names attached to `owner`, `Owner.name`, in source order.
    pub fn attached_to(&self, owner: &str) -> Vec<&NameEntry> {
        let prefix = format!("{owner}.");
        let start = self.order.partition_point(|&index| self.name_of(index) < prefix.as_str());
        let count = self.order[start..].partition_point(|&index| self.name_of(index).starts_with(&prefix));
        let mut indices = self.order[start..start + count].to_vec();
        indices.sort_unstable();
        indices.into_iter().map(|index| &self.entries[index as usize]).collect()
    }

    /// The entry at a position of `order`.
    pub fn ordered(&self, position: usize) -> &NameEntry {
        &self.entries[self.order[position] as usize]
    }
}

/// The parent of a body's outermost block, and the block of a tag, which sees the names around its declaration.
pub const BLOCK_NONE: u32 = u32::MAX;

/// A block of a function's body that declares constants, by its node in the function's copy, and the nearest such block
/// around it, `BLOCK_NONE` without one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ConstantBlock {
    pub node: NodeIndex,
    pub parent: u32,
}

/// The tags of a declaration, which stand in no block, and the constants and function literals of a function's body,
/// those of a function inside it left to its own summary: a summary whose nodes and positions are the declaration's
/// copy's, and the block each constant or literal stands in.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct BodySummary {
    pub names: FileSummary,
    /// The index in `blocks` of each entry's block, `BLOCK_NONE` for a tag.
    pub entry_blocks: Vec<u32>,
    /// In source order, so a block before the blocks inside it.
    pub blocks: Vec<ConstantBlock>,
    /// In source order.
    pub local_uses: Vec<LocalUse>,
}

/// A path of a constant of a body, in its type, its signature or its value, that starts from a name some local around
/// the constant has, R-210.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LocalUse {
    /// The range of entries the constant's statement declares, a scope pattern's names all of them.
    pub entries: [u32; 2],
    /// The name in the summary's text.
    pub name: [u32; 2],
    /// The name's bytes in the function's copy, where it is used and where the innermost local of it is bound.
    pub span: [u32; 2],
    pub bound: [u32; 2],
    /// Whether the path stands where a value does rather than a type.
    pub is_value: bool,
}
const _: () = assert!(size_of::<LocalUse>() == 36);

/// A body's constants by name with their blocks: a `BodySummary` without positions.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct BodyTable {
    pub names: Arc<DeclarationTable>,
    /// The block of each entry of `names`, whose order puts one block's declarations of a name side by side.
    pub entry_blocks: Vec<u32>,
    /// The nearest declaring block around each block, `BLOCK_NONE` without one.
    pub parents: Vec<u32>,
    /// The locals that entries name: a range of entries and a name in `local_text`, by entry.
    locals: Vec<([u32; 2], [u32; 2])>,
    local_text: String,
}

impl BodyTable {
    pub(crate) fn new(summary: &BodySummary) -> Self {
        let mut names = DeclarationTable::new(&summary.names);
        let mut order = std::mem::take(&mut names.order);
        order.sort_by(|&left, &right| {
            let key = |index: u32| (names.name_of(index), summary.entry_blocks[index as usize], index);
            key(left).cmp(&key(right))
        });
        names.order_set(order);
        let mut local_text = String::new();
        let mut local = |used: &LocalUse| (used.entries, text_push(&mut local_text, summary.names.text_of(used.name)));
        Self {
            locals: summary.local_uses.iter().map(&mut local).collect(),
            local_text,
            names: Arc::new(names),
            entry_blocks: summary.entry_blocks.clone(),
            parents: summary.blocks.iter().map(|block| block.parent).collect(),
        }
    }

    /// Whether a local around the constant at `entry` has `name`, which the constant writes.
    pub fn is_local(&self, entry: u32, name: &str) -> bool {
        let first = self.locals.partition_point(|([_, end], _)| *end <= entry);
        let own = self.locals[first..].iter().take_while(|([start, _], _)| *start <= entry);
        own.into_iter().any(|(_, [start, end])| self.local_text.get(*start as usize..*end as usize) == Some(name))
    }

    /// The positions of `names`' order that hold the declarations of `name` in one block, in source order.
    pub fn named(&self, name: &str, block: u32) -> Range<usize> {
        let positions = self.names.named(name);
        let block_of = |index: &u32| self.entry_blocks[*index as usize];
        let order = &self.names.order[positions.clone()];
        let start = positions.start + order.partition_point(|index| block_of(index) < block);
        let end = positions.start + order.partition_point(|index| block_of(index) <= block);
        start..end
    }
}

/// A scope a directory's scope holds: its name, a range of `DirectoryTable::text`, and what it is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DirectoryEntry {
    pub name: [u32; 2],
    pub target: ScopeTarget,
}

/// A directory's scopes sorted by name, then files before directories in path order, and whether a file of it states no
/// name, one that did not read or whose scope line is in error.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DirectoryTable {
    pub entries: Vec<DirectoryEntry>,
    pub text: String,
    pub name_lost: bool,
}

impl DirectoryTable {
    pub fn name_of(&self, entry: &DirectoryEntry) -> &str {
        self.text.get(entry.name[0] as usize..entry.name[1] as usize).unwrap_or_default()
    }

    /// The scopes named `name`, more than one an error of R-021.
    pub fn named(&self, name: &str) -> &[DirectoryEntry] {
        let start = self.entries.partition_point(|entry| self.name_of(entry) < name);
        let count = self.entries[start..].partition_point(|entry| self.name_of(entry) == name);
        &self.entries[start..start + count]
    }

    /// Adds a scope, in any order; `sort` orders them once all are added.
    pub fn push(&mut self, name: &str, target: ScopeTarget) {
        let name = text_push(&mut self.text, name);
        self.entries.push(DirectoryEntry { name, target });
    }

    /// Orders the scopes by name, those of one name as they were added.
    pub fn sort(&mut self) {
        let mut entries = std::mem::take(&mut self.entries);
        entries.sort_by(|left, right| self.name_of(left).cmp(self.name_of(right)));
        self.entries = entries;
    }
}

/// A `scope "path"` of a file, anywhere in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Import {
    /// The path in `FileSummary::text`, its literal's text after its escapes, R-106.
    pub path: [u32; 2],
    /// The bytes of the path literal in its file, quotes included, where a diagnostic of a path that does not load
    /// points, R-143.
    pub span: [u32; 2],
}

const _: () = assert!(size_of::<DeclarationEntry>() == 56);
const _: () = assert!(size_of::<NameEntry>() == 28);
const _: () = assert!(size_of::<DirectoryEntry>() == 20);
const _: () = assert!(size_of::<ConstantBlock>() == 8);
const _: () = assert!(size_of::<Import>() == 16);
const _: () = assert!(size_of::<DeclarationKind>() == 1);
const _: () = assert!(size_of::<Expands>() == 1);
const _: () = assert!(size_of::<SyntaxFault>() == 1);

/// A file's summary, COMPILER_SPEC, Pipeline: its scope line's name, its top level declarations in source order with
/// their names, kinds and signature hashes, its imports in source order, names and paths in one text, and its parse
/// diagnostics. It is keyed by the file, so it may hold positions; an edit that changes only positions changes it and
/// nothing below it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileSummary {
    /// The scope line's stated name in `text`, empty when the file has none.
    pub scope_name: [u32; 2],
    /// The stated name's bytes in the file, where a diagnostic about it points.
    pub scope_name_span: [u32; 2],
    pub scope_parameter_count: u32,
    pub is_single: bool,
    pub gives_arguments: bool,
    pub declarations: Vec<Declaration>,
    /// One per declaration, in the same order.
    pub entries: Vec<DeclarationEntry>,
    /// The entries' indices sorted by stable key, name, signature and ordinal, for `find`.
    pub order: Vec<u32>,
    /// The entries' indices sorted by `declaration_index`, for `declared` alone: the order differs between runs, so
    /// nothing else reads it.
    by_declaration: Vec<u32>,
    pub imports: Vec<Import>,
    /// The path of each call of a function named `embed` with one string, for the loader to read, R-105. What the name
    /// means is the checker's to say, so a file may be read that nothing embeds.
    pub embeds: Vec<String>,
    pub text: String,
    pub diagnostics: Arc<Vec<Diagnostic>>,
    pub names_lost: Arc<NamesLost>,
}

impl FileSummary {
    pub fn text_of(&self, range: [u32; 2]) -> &str {
        self.text.get(range[0] as usize..range[1] as usize).unwrap_or_default()
    }

    pub fn scope_name(&self) -> &str {
        self.text_of(self.scope_name)
    }

    pub fn import_path(&self, import: &Import) -> &str {
        self.text_of(import.path)
    }

    fn key(&self, entry: &DeclarationEntry) -> (&str, u128, u32) {
        (self.text_of(entry.name), signature_join(entry.signature), entry.ordinal)
    }

    /// Interns each entry's declaration, of `file`'s scope or of `owner`'s body.
    pub(crate) fn declarations_intern(
        &mut self,
        db: &dyn salsa::Database,
        file: SourceFile,
        owner: Option<Declaration>,
    ) {
        let names = name_interner(db);
        self.declarations = self
            .entries
            .iter()
            .map(|entry| {
                let name = names.intern(self.text_of(entry.name));
                Declaration::new(db, file, owner, name, signature_join(entry.signature), entry.ordinal)
            })
            .collect();
        self.by_declaration = (0..self.declarations.len() as u32).collect();
        self.by_declaration.sort_unstable_by_key(|&index| declaration_index(self.declarations[index as usize]));
    }

    /// Sorts `order` by stable key, for `find`.
    fn entries_order(&mut self) {
        let mut order: Vec<u32> = (0..self.entries.len() as u32).collect();
        order.sort_by(|&left, &right| {
            self.key(&self.entries[left as usize]).cmp(&self.key(&self.entries[right as usize]))
        });
        self.order = order;
    }

    /// The entry of a declaration of this scope.
    pub(crate) fn declared(&self, declaration: Declaration) -> Option<&DeclarationEntry> {
        let key_of = |&index: &u32| declaration_index(self.declarations[index as usize]);
        let place = self.by_declaration.binary_search_by_key(&declaration_index(declaration), key_of).ok()?;
        self.entries.get(self.by_declaration[place] as usize)
    }

    /// The entry of a stable key, by binary search over `order`.
    pub fn find(&self, name: &str, signature: u128, ordinal: u32) -> Option<&DeclarationEntry> {
        self.entries.get(self.position(name, signature, ordinal)?)
    }

    fn position(&self, name: &str, signature: u128, ordinal: u32) -> Option<usize> {
        let index = self
            .order
            .binary_search_by(|&index| self.key(&self.entries[index as usize]).cmp(&(name, signature, ordinal)))
            .ok()?;
        Some(self.order[index] as usize)
    }

    /// The index of the declaration whose bytes hold `offset` of the file.
    pub fn declaration_at(&self, offset: u32) -> Option<usize> {
        self.entries.partition_point(|entry| entry.start <= offset).checked_sub(1)
    }
}

fn signature_split(signature: u128) -> [u64; 2] {
    [(signature >> 64) as u64, signature as u64]
}

fn signature_join(signature: [u64; 2]) -> u128 {
    (u128::from(signature[0]) << 64) | u128::from(signature[1])
}

/// A declaration of a text the database does not hold, for an answer no revision keeps.
pub(crate) struct EditedDeclaration {
    /// The held file's.
    pub declaration: Declaration,
    /// Where the copy starts in the edited text.
    pub start: u32,
    pub syntax: DeclarationSyntax,
    /// The constants the copy's body declares, when they are the held function's: a name finds them by the held one's
    /// table, so the edit may move them but not add or remove one.
    pub constants: Option<Arc<BodySummary>>,
}

/// The declaration at `offset` of `text`, `file`'s with an edit at `offset`; `None` where the held file has no
/// declaration of that name at the same start or its copy does not parse. The start decides, since the edit may have
/// closed a body whose open bracket made the held header another one.
pub(crate) fn declaration_edited(
    db: &dyn salsa::Database,
    file: SourceFile,
    text: Vec<u8>,
    offset: u32,
) -> Option<EditedDeclaration> {
    let text = SourceText::read(text);
    let tree = tree_of(file.path(db), &text);
    let edited = summary_build(&tree, text.bytes(), check::file_is_std(db, file));
    let edited_index = edited.declaration_at(offset)?;
    let entry = &edited.entries[edited_index];
    // An error before the edit was there already; one behind it says that the edit does not fit there.
    let end = edited.entries.get(edited_index + 1).map_or(u32::MAX, |next| next.start);
    let is_behind_edit =
        |diagnostic: &Diagnostic| diagnostic.primary().is_some_and(|label| (offset..end).contains(&label.span.start));
    if tree.diagnostics.iter().any(is_behind_edit) {
        return None;
    }
    let held = file_summary(db, file);
    let index = held.declaration_at(entry.start)?;
    let held_entry = &held.entries[index];
    if held_entry.start != entry.start || held.text_of(held_entry.name) != edited.text_of(entry.name) {
        return None;
    }
    if entry.fault != SyntaxFault::None {
        return None;
    }
    let declaration = held.declarations[index];
    let syntax = subtree_copy(&tree, text.bytes(), entry.node, None);
    let constants = body_summary_build(&syntax);
    let is_as_held = constants.entry_blocks == body_summary(db, declaration).entry_blocks;
    let constants = (entry.holds_declarations && is_as_held).then(|| Arc::new(constants));
    Some(EditedDeclaration { declaration, start: entry.start, syntax, constants })
}

/// The scope name and the entries of a text the database does not hold, its declarations not interned.
pub(crate) fn text_entries(path: &Path, text: Vec<u8>) -> FileSummary {
    let text = SourceText::read(text);
    let tree = tree_of(path, &text);
    entries_read(&EntrySource::read(&tree, text.bytes(), true))
}

/// The tree of a file's text; a file that did not read is an empty file without diagnostics, R-380.
pub(crate) fn tree_of(path: &Path, text: &SourceText) -> SyntaxTree {
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let mut tree = parse(text.bytes(), FileId(0), &stem);
    if let SourceText::Failed(_) = text {
        tree.diagnostics.clear();
    }
    tree
}

/// The declaration under a top level statement, `Annotated` unwrapped.
pub(crate) fn declaration_node(tree: &SyntaxTree, statement: NodeIndex) -> Option<NodeIndex> {
    match tree.kind(statement) {
        NodeKind::Declaration => Some(statement),
        NodeKind::Annotated => tree.slot(statement, 1).filter(|&item| tree.kind(item) == NodeKind::Declaration),
        _ => None,
    }
}

/// A name a scope pattern binds and the names from the pattern's scope down to what it binds, R-021.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct PatternBinding {
    pub name: NodeIndex,
    pub path: Vec<NodeIndex>,
}

const _: () = assert!(size_of::<PatternBinding>() == 32);

/// An item of a pattern's `.{ }`: the field, and what matches or names it.
struct ItemPattern {
    field: NodeIndex,
    pattern: NodeIndex,
}

/// `field`, `field as name` or `field = pattern`, `None` for any other item.
fn item_pattern(tree: &SyntaxTree, source: &[u8], item: NodeIndex) -> Option<ItemPattern> {
    let is_assignment = |node: NodeIndex| tree.tokens.text(tree.main_token(node), source) == b"=";
    let mut parts = tree.children(item);
    let found = match tree.kind(item) {
        NodeKind::Identifier => return Some(ItemPattern { field: item, pattern: item }),
        NodeKind::Rename => ItemPattern { field: parts.next()?, pattern: parts.next()? },
        NodeKind::Chain => {
            let field = parts.next()?;
            parts.next().filter(|&operator| is_assignment(operator))?;
            ItemPattern { field, pattern: parts.next()? }
        }
        _ => return None,
    };
    (tree.kind(found.field) == NodeKind::Identifier && parts.next().is_none()).then_some(found)
}

/// A pattern not yet read: the field it is of and how many names stand above that field.
struct OpenPattern {
    pattern: NodeIndex,
    field: Option<NodeIndex>,
    names_above: usize,
}

/// The names `.{ area, volume as size, solid = whole @ .{ cube } }` binds, in source order; `None` for a plain name
/// and any other pattern.
pub(crate) fn pattern_bindings(tree: &SyntaxTree, source: &[u8], pattern: NodeIndex) -> Option<Vec<PatternBinding>> {
    if tree.kind(pattern) == NodeKind::Identifier {
        return None;
    }
    let mut bindings = Vec::new();
    // The next one last.
    let mut open = vec![OpenPattern { pattern, field: None, names_above: 0 }];
    let mut path: Vec<NodeIndex> = Vec::new();
    while let Some(OpenPattern { pattern, field, names_above }) = open.pop() {
        path.truncate(names_above);
        path.extend(field);
        match tree.kind(pattern) {
            NodeKind::Identifier => bindings.push(PatternBinding { name: pattern, path: path.clone() }),
            NodeKind::WholePattern => {
                bindings.push(PatternBinding { name: tree.slot(pattern, 0)?, path: path.clone() });
                open.push(OpenPattern { pattern: tree.slot(pattern, 1)?, field: None, names_above: path.len() });
            }
            NodeKind::Literal if tree.slot(pattern, 0).is_none() => {
                let first = open.len();
                for item in tree.children(tree.slot(pattern, 1)?) {
                    let ItemPattern { field, pattern } = item_pattern(tree, source, item)?;
                    open.push(OpenPattern { pattern, field: Some(field), names_above: path.len() });
                }
                open[first..].reverse();
            }
            _ => return None,
        }
    }
    (!bindings.is_empty()).then_some(bindings)
}

/// The first name of the path `path_tokens` reads, without a list of the others; `None` where that reads none.
pub(crate) fn path_root(tree: &SyntaxTree, node: NodeIndex) -> Option<TokenIndex> {
    let mut root = None;
    path_tokens_walk(tree, node, |name| root = Some(name)).then_some(root)?
}

/// The names of `name` or `scope.inner.name`, parentheses around it unwrapped, each by its token; `None` for any other
/// expression.
pub(crate) fn path_tokens(tree: &SyntaxTree, node: NodeIndex) -> Option<Vec<TokenIndex>> {
    let mut names = Vec::new();
    let is_path = path_tokens_walk(tree, node, |name| names.push(name));
    names.reverse();
    is_path.then_some(names)
}

/// Gives `found` the tokens of a path, the last first; `false` where the node is no path, with some of them given.
pub(crate) fn path_tokens_walk<Take>(tree: &SyntaxTree, node: NodeIndex, mut found: Take) -> bool
where
    Take: FnMut(TokenIndex),
{
    let mut at = node;
    while let (NodeKind::Paren, Some(inner)) = (tree.kind(at), tree.slot(at, 0)) {
        at = inner;
    }
    let mut are_names = true;
    while tree.kind(at) == NodeKind::Member {
        // After `.` any word is a name, `game.last.or`, R-257.
        let name = tree.last_token(at);
        let kind = tree.tokens.kind(name);
        are_names &= kind == TokenKind::Identifier || kind.is_keyword();
        found(name);
        let Some(before) = tree.slot(at, 0) else { return false };
        at = before;
    }
    if tree.kind(at) != NodeKind::Identifier {
        return false;
    }
    let name = tree.main_token(at);
    found(name);
    are_names && tree.tokens.kind(name) == TokenKind::Identifier
}

/// A name a declaration gives another and the path it names, as `NameEntry::target` writes it.
pub(crate) struct AliasName {
    name: NodeIndex,
    pub(crate) target: String,
}

const _: () = assert!(size_of::<AliasName>() == 32);

impl AliasName {
    /// Where the name starts in the tree's source.
    pub(crate) fn start(&self, tree: &SyntaxTree) -> u32 {
        tree.byte_range(self.name).start
    }
}

/// An import's path as `NameEntry::target` quotes it, whatever its arguments; `None` for any other value.
pub(crate) fn import_target(tree: &SyntaxTree, source: &[u8], value: NodeIndex) -> Option<String> {
    let path = tree.slot(value, 0).filter(|_| tree.kind(value) == NodeKind::ScopeImport)?;
    // One that does not decode names no scope, and its error is the declaration's.
    let decoded = lang::string_text(tree.tokens.text(tree.main_token(path), source)).unwrap_or_default();
    let arguments = if tree.slot(value, 1).is_some() { ARGUMENTS_MARK } else { "" };
    Some(format!("\"{decoded}\"{arguments}"))
}

/// What stands behind the quoted path of an import that sets parameters of what it names, R-229: which file that is
/// follows from the values of its arguments.
const ARGUMENTS_MARK: &str = "()";

/// Whether the import that a path, `NameEntry::target`, starts from sets parameters.
pub(crate) fn target_gives_arguments(target: &str) -> bool {
    target.rsplit_once('"').is_some_and(|(_, rest)| rest.starts_with(ARGUMENTS_MARK))
}

/// The aliases a declaration states: its one name over a path, or every name of its scope pattern over a path or an
/// import, R-021; none for a declaration with a type or a value of its own.
pub(crate) fn aliases_of(tree: &SyntaxTree, source: &[u8], declaration: NodeIndex) -> Vec<AliasName> {
    let (Some(name), None, Some(value)) =
        (tree.slot(declaration, 0), tree.slot(declaration, 1), tree.slot(declaration, 2))
    else {
        return Vec::new();
    };
    let text = |token: TokenIndex| String::from_utf8_lossy(tree.tokens.text(token, source)).into_owned();
    let path = path_tokens(tree, value).map(|names| names.into_iter().map(text).collect::<Vec<String>>().join("."));
    if tree.kind(name) == NodeKind::Identifier {
        return path.into_iter().map(|target| AliasName { name, target }).collect();
    }
    let Some(base) = path.or_else(|| import_target(tree, source, value)) else { return Vec::new() };
    let bindings = pattern_bindings(tree, source, name).unwrap_or_default();
    let under = |binding: PatternBinding| {
        let names = binding.path.iter().map(|&name| text(tree.main_token(name)));
        let target = [base.clone()].into_iter().chain(names).collect::<Vec<String>>().join(".");
        AliasName { name: binding.name, target }
    };
    bindings.into_iter().map(under).collect()
}

/// A declaration's kind and, for a function with one, its body.
fn declaration_shape(tree: &SyntaxTree, declaration: NodeIndex) -> (DeclarationKind, Option<NodeIndex>) {
    let declared_type = tree.slot(declaration, 1);
    match tree.slot(declaration, 2).map(|value| (value, tree.kind(value))) {
        Some((value, NodeKind::Function)) => match tree.slot(value, 5) {
            Some(body) => (DeclarationKind::Function, Some(body)),
            // `const Operation := fn(value: u64) -> u64;` names a type, R-071.
            None => (DeclarationKind::Constant, None),
        },
        Some((_, NodeKind::Struct | NodeKind::Union | NodeKind::Enum | NodeKind::Distinct)) => {
            (DeclarationKind::Type, None)
        }
        Some((_, NodeKind::ScopeImport)) => (DeclarationKind::Import, None),
        None if declared_type.is_some_and(|node| tree.kind(node) == NodeKind::Function) => {
            (DeclarationKind::Function, None)
        }
        _ => (DeclarationKind::Constant, None),
    }
}

/// Whether a mark says what runs in a function's place, as in `@intrinsic("file.embed") const embed := fn(...) -> ...;`.
fn is_implemented_elsewhere(tree: &SyntaxTree, source: &[u8], statement: NodeIndex) -> bool {
    if tree.kind(statement) != NodeKind::Annotated {
        return false;
    }
    let annotations = tree.slot(statement, 0).into_iter().flat_map(|list| tree.children(list));
    annotations.filter(|&annotation| tree.kind(annotation) != NodeKind::Tag).any(|mark| {
        let Some(operand) = tree.slot(mark, 0) else { return false };
        let name = if tree.kind(operand) == NodeKind::Call { tree.slot(operand, 0) } else { Some(operand) };
        let text = name.map(|name| tree.tokens.text(tree.main_token(name), source));
        text.is_some_and(|text| matches!(text, b"intrinsic" | b"c_import"))
    })
}

/// A constant's value, whose blocks may declare constants as a function's body does.
fn value_of_constant(tree: &SyntaxTree, declaration: NodeIndex) -> Option<NodeIndex> {
    let is_constant = declaration_shape(tree, declaration).0 == DeclarationKind::Constant;
    tree.slot(declaration, 2).filter(|_| is_constant)
}

/// The function that a `const` declares, `None` for a `let`, whose value is a literal, and for every other node.
fn declares_function(tree: &SyntaxTree, node: NodeIndex) -> Option<NodeIndex> {
    if tree.kind(node) != NodeKind::Declaration || tree.tokens.kind(tree.main_token(node)) == TokenKind::Let {
        return None;
    }
    tree.slot(node, 2).filter(|&value| tree.kind(value) == NodeKind::Function)
}

/// How a declaration's uses may expand, by its name and the result it writes.
pub(crate) fn declaration_expands(tree: &SyntaxTree, source: &[u8], declaration: NodeIndex) -> Expands {
    let function = tree.slot(declaration, 2).filter(|&value| tree.kind(value) == NodeKind::Function);
    let (Some(name), Some(function)) = (tree.slot(declaration, 0), function) else { return Expands::No };
    match tree.kind(name) {
        NodeKind::OperatorName => Expands::Operator,
        NodeKind::Identifier => {
            let result = tree.slot(function, 2).filter(|&result| tree.kind(result) == NodeKind::Member);
            let is_code = result.is_some_and(|result| tree.tokens.text(tree.last_token(result), source) == b"Code");
            if is_code { Expands::Call } else { Expands::No }
        }
        _ => Expands::No,
    }
}

/// What the name of a tag in its declaration's `body_summary` starts with, which no other name does: the declaration's
/// own tag is `#`, a field's or variant's `#volume`, a parameter's `#(volume)` and the result's `#->`.
pub(crate) const TAG_NAME_START: char = '#';

/// A tag and the name its declaration's summary knows it by.
struct NamedTag {
    node: NodeIndex,
    name: String,
}

const _: () = assert!(size_of::<NamedTag>() == 32);

/// The tags of a declaration in source order: its own, then those of its parameters and its result or of its fields or
/// variants, R-073.
fn declaration_tags_collect(tree: &SyntaxTree, source: &[u8], statement: NodeIndex) -> Vec<NamedTag> {
    let mut tags = annotation_tags_collect(tree, statement, &TAG_NAME_START.to_string());
    let Some(declaration) = declaration_node(tree, statement) else { return tags };
    let is_function = |node: &NodeIndex| tree.kind(*node) == NodeKind::Function;
    let declared_type = tree.slot(declaration, 1);
    let value = tree.slot(declaration, 2);
    if let Some(function) = value.filter(is_function).or(declared_type.filter(is_function)) {
        tags.extend(signature_tags_collect(tree, source, function));
    } else if let Some(value) = value {
        tags.extend(member_tags_collect(tree, source, value));
    }
    tags
}

fn signature_tags_collect(tree: &SyntaxTree, source: &[u8], function: NodeIndex) -> Vec<NamedTag> {
    let mut tags = Vec::new();
    for parameter in tree.slot(function, 1).into_iter().flat_map(|list| tree.children(list)) {
        let name = format!("{TAG_NAME_START}({})", item_name(tree, source, parameter));
        tags.extend(annotation_tags_collect(tree, parameter, &name));
    }
    let Some(result) = tree.slot(function, 2) else { return tags };
    // The type of a result with a name, R-319.
    let result_type = if tree.kind(result) == NodeKind::Named { tree.slot(result, 1) } else { Some(result) };
    if let Some(result_type) = result_type {
        tags.extend(annotation_tags_collect(tree, result_type, &format!("{TAG_NAME_START}->")));
    }
    tags
}

/// The tags of a struct's fields, a union's variants or an enum's values.
fn member_tags_collect(tree: &SyntaxTree, source: &[u8], value: NodeIndex) -> Vec<NamedTag> {
    if !matches!(tree.kind(value), NodeKind::Struct | NodeKind::Union | NodeKind::Enum) {
        return Vec::new();
    }
    let mut tags = Vec::new();
    for member in tree.slot(value, 2).into_iter().flat_map(|list| tree.children(list)) {
        let name = format!("{TAG_NAME_START}{}", item_name(tree, source, member));
        tags.extend(annotation_tags_collect(tree, member, &name));
    }
    tags
}

/// The name of a parameter or a member behind its marks and tags, empty for one without.
fn item_name(tree: &SyntaxTree, source: &[u8], annotated: NodeIndex) -> String {
    let item = if tree.kind(annotated) == NodeKind::Annotated { tree.slot(annotated, 1) } else { Some(annotated) };
    let Some(name) = item.and_then(|item| tree.slot(item, 0)) else { return String::new() };
    String::from_utf8_lossy(tree.tokens.text(tree.last_token(name), source)).into_owned()
}

/// The tags among the annotations before an item, all of one name.
fn annotation_tags_collect(tree: &SyntaxTree, annotated: NodeIndex, name: &str) -> Vec<NamedTag> {
    if tree.kind(annotated) != NodeKind::Annotated {
        return Vec::new();
    }
    let annotations = tree.slot(annotated, 0).into_iter().flat_map(|list| tree.children(list));
    let tags = annotations.filter(|&annotation| tree.kind(annotation) == NodeKind::Tag);
    tags.map(|node| NamedTag { node, name: name.to_owned() }).collect()
}

/// The xxh3-128 of a function's significant tokens, kinds and texts, its body's and its tags' left out, so neither
/// whitespace, comments, positions, a body edit nor a tag's, R-073, change it.
fn signature_hash(
    tree: &SyntaxTree,
    source: &[u8],
    statement: NodeIndex,
    body: Option<NodeIndex>,
    tags: &[NamedTag],
) -> u128 {
    // One run of bytes hashed at once, which costs a fraction of a hasher fed three pieces for each token.
    let body_token_count = body.map_or(0, |body| tree.last_token(body).0 + 1 - tree.main_token(body).0);
    let token_count = tree.last_token(statement).0 + 1 - tree.main_token(statement).0 - body_token_count;
    let text_bytes = tree.byte_range(statement).len() - body.map_or(0, |body| tree.byte_range(body).len());
    let mut significant: Vec<u8> = Vec::with_capacity(text_bytes + 5 * token_count as usize);
    let mut start = tree.main_token(statement).0;
    // In source order, a signature's tags before its body.
    for left_out in tags.iter().map(|tag| tag.node).chain(body) {
        significant_push(&mut significant, tree, source, start..tree.main_token(left_out).0);
        start = tree.last_token(left_out).0 + 1;
    }
    significant_push(&mut significant, tree, source, start..tree.last_token(statement).0 + 1);
    xxhash_rust::xxh3::xxh3_128(&significant)
}

fn significant_push(significant: &mut Vec<u8>, tree: &SyntaxTree, source: &[u8], tokens: Range<u32>) {
    for token in tokens.map(TokenIndex) {
        let kind = tree.tokens.kind(token);
        if kind.is_trivia() {
            continue;
        }
        let text = tree.tokens.text(token, source);
        significant.push(kind as u8);
        significant.extend_from_slice(&(text.len() as u32).to_le_bytes());
        significant.extend_from_slice(text);
    }
}

pub(crate) fn text_push(text: &mut String, pushed: &str) -> [u32; 2] {
    let start = text.len() as u32;
    text.push_str(pushed);
    [start, text.len() as u32]
}

/// How many declarations of each name and signature a summary holds so far. The names are borrowed from the source
/// when it is valid UTF-8, so no declaration allocates its name here.
type Ordinals<'source> = BTreeMap<(Cow<'source, str>, u128), u32>;

/// A file's or a copy's tree with its text, and the tokens, in order, that a declaration's entry asks for: where its
/// syntax errors stand, `fault_tokens`, and where its operator chains begin, `chain_tokens`. `by_name` is for a file of
/// `std/`, whose declarations' key is their name's.
struct EntrySource<'text> {
    tree: &'text SyntaxTree,
    source: &'text [u8],
    faults: Vec<u32>,
    chains: Vec<u32>,
    by_name: bool,
}

impl<'text> EntrySource<'text> {
    fn read(tree: &'text SyntaxTree, source: &'text [u8], by_name: bool) -> Self {
        Self { tree, source, faults: fault_tokens(tree), chains: chain_tokens(tree, source), by_name }
    }

    fn has_chain(&self, first: u32, last: u32) -> bool {
        let next = self.chains.partition_point(|&chain| chain < first);
        self.chains.get(next).is_some_and(|&chain| chain <= last)
    }
}

/// Adds the declaration `statement` holds to a summary, or each name its scope pattern binds, in source order;
fn entry_push<'source>(
    summary: &mut FileSummary,
    ordinals: &mut Ordinals<'source>,
    read: &EntrySource<'source>,
    statement: NodeIndex,
) {
    let EntrySource { tree, source, by_name, .. } = *read;
    let Some(declaration) = declaration_node(tree, statement) else { return };
    let public = tree.tokens.kind(tree.main_token(declaration)) == TokenKind::Pub;
    let start = tree.byte_range(statement).start;
    let (mut kind, body) = declaration_shape(tree, declaration);
    // Without a body, such a one names a type unless a mark says what runs in its place.
    let has_function_value = tree.slot(declaration, 2).is_some_and(|value| tree.kind(value) == NodeKind::Function);
    if kind == DeclarationKind::Constant && has_function_value && is_implemented_elsewhere(tree, source, statement) {
        kind = DeclarationKind::Function;
    }
    let is_bodiless = kind == DeclarationKind::Function && tree.slot(declaration, 2).is_none();
    let (first, last) = (tree.main_token(statement).0, tree.last_token(statement).0);
    let fault = fault_within(&read.faults, first, last, body_tokens(tree, body));
    let has_chains = read.has_chain(first, last);
    let is_tagged = fault == SyntaxFault::None && !annotation_tags_collect(tree, statement, "").is_empty();
    let name_of = |name: NodeIndex| String::from_utf8_lossy(tree.tokens.text(tree.main_token(name), source));
    let expands = declaration_expands(tree, source, declaration);
    let mut push =
        |name_text: Cow<'source, str>, (target, binding): (&str, u32), kind, signature: u128, holds_declarations| {
            let written = match tree.slot(declaration, 0).filter(|_| by_name && name_text.is_empty()) {
                Some(name) => Some(tree.tokens.text_between(tree.byte_range(name), source)),
                None => Some(name_text.as_bytes()),
            };
            let signature = match by_name {
                true => u128::from(outline::name_key([written.unwrap_or_default()])),
                false => signature,
            };
            let name = text_push(&mut summary.text, &name_text);
            let target = text_push(&mut summary.text, target);
            let ordinal = ordinals.entry((name_text, signature)).or_insert(0);
            summary.entries.push(DeclarationEntry {
                node: statement,
                name,
                target,
                binding,
                ordinal: *ordinal,
                signature: signature_split(signature),
                start,
                kind,
                public,
                is_bodiless,
                holds_declarations,
                has_chains,
                is_tagged,
                fault,
                expands,
            });
            *ordinal += 1;
        };
    let tags = match token_within(tree, statement, TokenKind::Hash) {
        true => declaration_tags_collect(tree, source, statement),
        false => Vec::new(),
    };
    let holds_tags = fault == SyntaxFault::None && !tags.is_empty();
    let aliases = aliases_of(tree, source, declaration);
    for (binding, alias) in aliases.iter().enumerate() {
        // The names of one scope pattern stand in one copy, whose tags the first of them holds.
        let is_holder = binding == 0 && holds_tags;
        push(name_of(alias.name), (&alias.target, binding as u32), DeclarationKind::Alias, 0, is_holder);
    }
    if !aliases.is_empty() {
        return;
    }
    // A type's member, `Counter.doubled`, is a name of the type's scope that no identifier equals.
    let name = tree.slot(declaration, 0).and_then(|name| path_tokens(tree, name)).map(|names| match names.as_slice() {
        [name] => String::from_utf8_lossy(tree.tokens.text(*name, source)),
        names => {
            let texts = names.iter().map(|&name| String::from_utf8_lossy(tree.tokens.text(name, source)));
            Cow::Owned(texts.collect::<Vec<_>>().join("."))
        }
    });
    let signature = match kind {
        DeclarationKind::Function if !by_name => signature_hash(tree, source, statement, body, &tags),
        _ => 0,
    };
    let declaring = body.or(value_of_constant(tree, declaration));
    let has_declaring_body = fault == SyntaxFault::None && declaring.is_some_and(|node| body_declares(tree, node));
    // An import that sets parameters names a file that only its arguments' values give, so its path is at hand here.
    let arguments_target = tree
        .slot(declaration, 2)
        .filter(|&value| kind == DeclarationKind::Import && tree.slot(value, 1).is_some())
        .and_then(|value| import_target(tree, source, value))
        .unwrap_or_default();
    push(name.unwrap_or_default(), (&arguments_target, 0), kind, signature, has_declaring_body || holds_tags);
}

/// Adds a tag to its declaration's summary, an entry without a pattern, an alias or a signature.
fn tag_entry_push(summary: &mut FileSummary, ordinals: &mut Ordinals<'_>, read: &EntrySource<'_>, tag: NamedTag) {
    let tree = read.tree;
    let name = text_push(&mut summary.text, &tag.name);
    let ordinal = ordinals.entry((tag.name.into(), 0)).or_insert(0);
    summary.entries.push(DeclarationEntry {
        node: tag.node,
        name,
        target: [name[1]; 2],
        binding: 0,
        ordinal: *ordinal,
        signature: [0; 2],
        start: tree.byte_range(tag.node).start,
        kind: DeclarationKind::Tag,
        public: false,
        is_bodiless: false,
        holds_declarations: false,
        has_chains: read.has_chain(tree.main_token(tag.node).0, tree.last_token(tag.node).0),
        is_tagged: false,
        fault: SyntaxFault::None,
        expands: Expands::No,
    });
    *ordinal += 1;
}

/// Whether a `const` or a `fn` stands among a node's tokens, without which a body declares nothing.
pub(crate) fn body_declares(tree: &SyntaxTree, node: NodeIndex) -> bool {
    token_within(tree, node, TokenKind::Const) || token_within(tree, node, TokenKind::Fn)
}

fn token_within(tree: &SyntaxTree, node: NodeIndex, kind: TokenKind) -> bool {
    let (first, last) = (tree.main_token(node).0 as usize, tree.last_token(node).0 as usize);
    tree.tokens.kinds.get(first..=last).is_some_and(|kinds| kinds.contains(&kind))
}

/// The name a function literal is declared under in the body it stands in, a word no identifier equals, so no name
/// finds it and its symbol is the body's with `fn`, and `fn#1` for the second.
pub(crate) const LITERAL_NAME: &str = "fn";

/// Whether a function literal is a function of its own, declared by the body around it: it states the type of each
/// parameter and has a body in braces. One with captures has them as compile time parameters, R-053.
pub(crate) fn literal_is_declared(tree: &SyntaxTree, literal: NodeIndex) -> bool {
    let has_block = tree.slot(literal, 5).is_some_and(|body| tree.kind(body) == NodeKind::Block);
    let states_types = tree
        .slot(literal, 1)
        .is_some_and(|parameters| tree.children(parameters).all(|parameter| tree.slot(parameter, 1).is_some()));
    has_block && states_types
}

/// Makes a literal's copy the declaration of a function without a name, so that all that reads a declaration reads it:
/// the literal moves from the root to the end, and a declaration that has it as its value takes the root.
pub(crate) fn literal_declare(tree: &mut SyntaxTree) {
    let literal = tree.count();
    tree.kinds.push(NodeKind::Function);
    tree.main_token.push(tree.main_token[0]);
    // The root ends at the `Eof`, the literal at the token before it.
    tree.last_token.push(tree.last_token[0] - 1);
    tree.data.push(tree.data[0]);

    let (no_name, no_type) = (0, 0);
    root_declare(tree, [no_name, no_type, literal]);
}

/// Makes the root a declaration of a name, a type and a value, each a node or 0.
fn root_declare(tree: &mut SyntaxTree, name_type_value: [u32; 3]) {
    let slots_start = tree.extra.len() as u32;
    tree.extra.extend(name_type_value);
    let (no_operand, no_else) = (0, 0);
    tree.extra.extend([no_operand, no_else]);
    tree.kinds[0] = NodeKind::Declaration;
    tree.data[0] = [slots_start, tree.extra.len() as u32];
}

/// Makes a copy whose root is a parameter of a scope line, `slots: u64 = 8`, the declaration of a constant with the
/// parameter's name, type and default, R-238. No `const` stands before its name, `is_scope_parameter`.
pub(crate) fn scope_parameter_declare(tree: &mut SyntaxTree) {
    let slot = |place| tree.slot(SyntaxTree::ROOT, place).map_or(0, |node| node.0);
    let name_type_default = [0, 1, 2].map(slot);
    root_declare(tree, name_type_default);
}

/// Whether a declaration's copy is that of a parameter of a scope line.
pub(crate) fn is_scope_parameter(tree: &SyntaxTree) -> bool {
    let is_declaration = tree.kind(SyntaxTree::ROOT) == NodeKind::Declaration;
    is_declaration && tree.tokens.kind(tree.main_token(SyntaxTree::ROOT)) == TokenKind::Identifier
}

/// The scope line's name and mark, and an entry for each of its parameters, a constant of the file, and for its
/// `requires`, R-238.
fn scope_line_read<'source>(summary: &mut FileSummary, ordinals: &mut Ordinals<'source>, read: &EntrySource<'source>) {
    let (tree, source) = (read.tree, read.source);
    let Some(line) = tree.children(SyntaxTree::ROOT).find(|&node| tree.kind(node) == NodeKind::ScopeLine) else {
        return;
    };
    if let Some(name) = tree.slot(line, 0).filter(|&name| tree.kind(name) == NodeKind::Identifier) {
        let scope_name = String::from_utf8_lossy(tree.tokens.text(tree.main_token(name), source));
        summary.scope_name = text_push(&mut summary.text, &scope_name);
        let bytes = tree.byte_range(name);
        summary.scope_name_span = [bytes.start, bytes.end];
    }
    let marks = tree.slot(line, 3).into_iter().flat_map(|marks| tree.children(marks));
    let mark_name = |mark: NodeIndex| tree.slot(mark, 0).map(|name| tree.tokens.text(tree.main_token(name), source));
    summary.is_single = marks.filter_map(mark_name).any(|name| name == SINGLE_MARK);

    let clause_name = Cow::Borrowed(CLAUSE_NAME);
    let clause = tree.slot(line, 2).map(|clause| (clause, clause_name, DeclarationKind::Clause, false));
    let parameters = tree.slot(line, 1).into_iter().flat_map(|list| tree.children(list));
    let parameters = parameters.filter_map(|parameter| {
        let name = scope_parameter_name(tree, parameter)?;
        let has_functions = tree.slot(parameter, 2).is_some_and(|default| body_declares(tree, default));
        let name = String::from_utf8_lossy(tree.tokens.text(tree.main_token(name), source));
        Some((parameter, name, DeclarationKind::Constant, has_functions))
    });
    for (node, name, kind, holds_declarations) in parameters.chain(clause) {
        let (first, last) = (tree.main_token(node).0, tree.last_token(node).0);
        let fault = fault_within(&read.faults, first, last, None);
        let signature = if read.by_name { u128::from(outline::name_key([name.as_bytes()])) } else { 0 };
        let name_range = text_push(&mut summary.text, &name);
        let ordinal = ordinals.entry((name, signature)).or_insert(0);
        summary.entries.push(DeclarationEntry {
            node,
            name: name_range,
            target: [name_range[1]; 2],
            binding: 0,
            ordinal: *ordinal,
            signature: signature_split(signature),
            start: tree.byte_range(node).start,
            kind,
            public: false,
            is_bodiless: false,
            holds_declarations: holds_declarations && fault == SyntaxFault::None,
            has_chains: read.has_chain(first, last),
            is_tagged: false,
            fault,
            expands: Expands::No,
        });
        *ordinal += 1;
        summary.scope_parameter_count += u32::from(kind == DeclarationKind::Constant);
    }
}

/// The name of a scope line's parameter that is a name and its type, `None` for any other.
fn scope_parameter_name(tree: &SyntaxTree, parameter: NodeIndex) -> Option<NodeIndex> {
    let name = tree.slot(parameter, 0).filter(|_| tree.kind(parameter) == NodeKind::Parameter)?;
    (tree.kind(name) == NodeKind::Identifier && tree.slot(parameter, 1).is_some()).then_some(name)
}

/// The errors of the parameters of a scope line that are no name with a type, `$slots: u64` or `slots = 8`, R-238.
fn scope_parameters_check(tree: &SyntaxTree) -> Vec<Diagnostic> {
    let line = tree.children(SyntaxTree::ROOT).find(|&node| tree.kind(node) == NodeKind::ScopeLine);
    let parameters = line.and_then(|line| tree.slot(line, 1)).into_iter().flat_map(|list| tree.children(list));
    let is_misread = |&parameter: &NodeIndex| {
        tree.kind(parameter) != NodeKind::Error && scope_parameter_name(tree, parameter).is_none()
    };
    let error = |parameter: NodeIndex| {
        let bytes = tree.byte_range(parameter);
        let span = Span::new(FileId(0), bytes.start, bytes.end);
        let message = "a scope's parameter is a name and its type, `name: Type`, with or without a default";
        Diagnostic::error(Code::UnexpectedToken, message).with_primary(span, "no name with a type")
    };
    parameters.filter(is_misread).map(error).collect()
}

/// Adds a function literal to a body's summary, as `entry_push` adds a declaration.
fn literal_push(summary: &mut FileSummary, ordinals: &mut Ordinals<'_>, read: &EntrySource<'_>, literal: NodeIndex) {
    let (tree, source) = (read.tree, read.source);
    let signature = signature_hash(tree, source, literal, tree.slot(literal, 5), &[]);
    let name = text_push(&mut summary.text, LITERAL_NAME);
    let no_target = text_push(&mut summary.text, "");
    let ordinal = ordinals.entry((Cow::Borrowed(LITERAL_NAME), signature)).or_insert(0);
    summary.entries.push(DeclarationEntry {
        node: literal,
        name,
        target: no_target,
        binding: 0,
        ordinal: *ordinal,
        signature: signature_split(signature),
        start: tree.byte_range(literal).start,
        kind: DeclarationKind::Function,
        public: false,
        is_bodiless: false,
        holds_declarations: tree.slot(literal, 5).is_some_and(|body| body_declares(tree, body)),
        has_chains: read.has_chain(tree.main_token(literal).0, tree.last_token(literal).0),
        is_tagged: false,
        fault: SyntaxFault::None,
        expands: Expands::No,
    });
    *ordinal += 1;
}

/// The tags of a declaration, and the constants and the function literals of a function's body or a constant's value,
/// from its copy, their declarations not yet interned. A function written inside the body keeps its own, and those of a
/// scope literal are its members.
pub(crate) fn body_summary_build(syntax: &DeclarationSyntax) -> BodySummary {
    let (tree, source) = (&syntax.tree, syntax.source.as_slice());
    let mut summary = BodySummary::default();
    let mut ordinals = Ordinals::new();
    // A body and a tag are read only when the declaration holds no syntax error.
    let read = EntrySource { tree, source, faults: Vec::new(), chains: chain_tokens(tree, source), by_name: false };
    if token_within(tree, SyntaxTree::ROOT, TokenKind::Hash) {
        for tag in declaration_tags_collect(tree, source, SyntaxTree::ROOT) {
            tag_entry_push(&mut summary.names, &mut ordinals, &read, tag);
        }
        summary.entry_blocks.resize(summary.names.entries.len(), BLOCK_NONE);
    }
    let body = declaration_node(tree, SyntaxTree::ROOT)
        .and_then(|declaration| declaration_shape(tree, declaration).1.or(value_of_constant(tree, declaration)));
    let mut declared: Vec<(NodeIndex, u32)> = Vec::new();
    let mut stack: Vec<(NodeIndex, u32)> = body.map(|body| (body, BLOCK_NONE)).into_iter().collect();
    while let Some((node, around)) = stack.pop() {
        if tree.kind(node) == NodeKind::Function {
            if literal_is_declared(tree, node) {
                declared.push((node, around));
            }
            continue;
        }
        if tree.kind(node) == NodeKind::ScopeBlock || !body_declares(tree, node) {
            continue;
        }
        let mut block = around;
        if tree.kind(node) == NodeKind::Block {
            let declares = |statement: NodeIndex| {
                declaration_node(tree, statement)
                    .is_some_and(|declaration| tree.tokens.kind(tree.main_token(declaration)) != TokenKind::Let)
            };
            let declared_before = declared.len();
            let next = summary.blocks.len() as u32;
            declared.extend(tree.children(node).filter(|&child| declares(child)).map(|child| (child, next)));
            if declared.len() > declared_before {
                summary.blocks.push(ConstantBlock { node, parent: around });
                block = next;
            }
        }
        let children = stack.len();
        // The function a constant names is the constant's own declaration.
        let named_function = declares_function(tree, node);
        let inside = tree.children(node).filter(|&child| Some(child) != named_function);
        stack.extend(inside.map(|child| (child, block)));
        // The first child is the next one read.
        stack[children..].reverse();
    }
    declared.sort_unstable_by_key(|&(node, _)| tree.main_token(node).0);
    let mut uses: Vec<([u32; 2], TokenIndex, bool)> = Vec::new();
    for (node, block) in declared {
        if tree.kind(node) == NodeKind::Function {
            literal_push(&mut summary.names, &mut ordinals, &read, node);
            summary.entry_blocks.push(block);
            continue;
        }
        let first = summary.names.entries.len() as u32;
        entry_push(&mut summary.names, &mut ordinals, &read, node);
        summary.entry_blocks.resize(summary.names.entries.len(), block);
        let entries = [first, summary.names.entries.len() as u32];
        let Some(constant) = declaration_node(tree, node) else { continue };
        for (path, is_value) in constant_paths(tree, constant) {
            let first = path_tokens(tree, path).and_then(|names| names.first().copied());
            uses.extend(first.map(|name| (entries, name, is_value)));
        }
    }
    summary.names.entries_order();
    // The language's own types are no local's name, R-210, and most constants name nothing else.
    let text = |token: TokenIndex| std::str::from_utf8(tree.tokens.text(token, source)).unwrap_or_default();
    uses.retain(|&(_, name, _)| !lang::is_type_name(text(name)));
    let bytes = |token: TokenIndex| {
        let range = tree.tokens.range(token);
        [range.start, range.end]
    };
    let function = declaration_node(tree, SyntaxTree::ROOT).and_then(|declaration| tree.slot(declaration, 2));
    let Some(function) = function.filter(|_| !uses.is_empty()) else { return summary };
    let wanted: BTreeSet<&str> = uses.iter().map(|&(_, name, _)| text(name)).collect();
    // By name, then by where its scope starts.
    let mut locals: Vec<(&str, BodyLocal)> = body_locals(tree, function)
        .into_iter()
        .map(|local| (text(local.name), local))
        .filter(|(name, _)| *name != "_" && wanted.contains(name))
        .collect();
    locals.sort_unstable_by_key(|(name, local)| (*name, local.seen[0]));
    for (entries, token, is_value) in uses {
        let name = text(token);
        let before = locals.partition_point(|(other, local)| (*other, local.seen[0]) <= (name, token.0));
        let of_name = locals[..before].iter().rev().take_while(|(other, _)| *other == name);
        let Some((_, local)) = of_name.into_iter().find(|(_, local)| token.0 < local.seen[1]) else { continue };
        let name = text_push(&mut summary.names.text, name);
        summary.local_uses.push(LocalUse { entries, name, span: bytes(token), bound: bytes(local.name), is_value });
    }
    summary
}

/// A name a function binds to a local and the tokens it is seen in, the first and the one past the last.
#[derive(Clone, Copy)]
pub(crate) struct BodyLocal {
    name: TokenIndex,
    seen: [u32; 2],
}
const _: () = assert!(size_of::<BodyLocal>() == 12);

impl BodyLocal {
    /// Whether the name at a token is this one: the token that binds it, or one that sees it.
    pub(crate) fn names(&self, tree: &SyntaxTree, source: &[u8], token: TokenIndex) -> bool {
        let is_seen = (self.seen[0]..self.seen[1]).contains(&token.0);
        let text = |token: TokenIndex| tree.tokens.text(token, source);
        self.name == token || is_seen && text(self.name) == text(token)
    }
}

/// What a constant's value names itself, wherever it stands in the value: its locals, and the constants of its blocks,
/// each seen in the whole of its block.
pub(crate) fn value_names(tree: &SyntaxTree, value: NodeIndex) -> Vec<BodyLocal> {
    let mut names = body_locals(tree, value);
    let mut open = vec![value];
    while let Some(node) = open.pop() {
        if tree.kind(node) == NodeKind::Function || !body_declares(tree, node) {
            continue;
        }
        open.extend(tree.children(node));
        if tree.kind(node) != NodeKind::Block {
            continue;
        }
        let seen = [tree.main_token(node).0, tree.last_token(node).0 + 1];
        for declaration in tree.children(node).filter_map(|statement| declaration_node(tree, statement)) {
            let is_constant = tree.tokens.kind(tree.main_token(declaration)) != TokenKind::Let;
            let name = tree.slot(declaration, 0).filter(|&name| is_constant && tree.kind(name) == NodeKind::Identifier);
            names.extend(name.map(|name| BodyLocal { name: tree.main_token(name), seen }));
        }
    }
    names
}

/// The locals of a function or of a constant's value, those of a function inside it left out: its parameters, seen in
/// the whole of it, each `let`, seen after it to the end of its block, and the names of a pattern, seen to the end of
/// its `case` or form.
fn body_locals(tree: &SyntaxTree, function: NodeIndex) -> Vec<BodyLocal> {
    let past = |node: NodeIndex| tree.last_token(node).0 + 1;
    let mut locals = Vec::new();
    let is_function = tree.kind(function) == NodeKind::Function;
    let parameters = tree.slot(function, 1).filter(|_| is_function);
    for item in parameters.into_iter().flat_map(|list| tree.children(list)) {
        // A mark before a parameter, `@gpu.uniform(0) camera: *Camera`, holds it.
        let is_marked = tree.kind(item) == NodeKind::Annotated;
        let parameter = if is_marked { tree.slot(item, 1) } else { Some(item) };
        let Some(parameter) = parameter.filter(|&parameter| tree.kind(parameter) == NodeKind::Parameter) else {
            continue;
        };
        let name = tree.slot(parameter, 0);
        let seen = [tree.main_token(function).0, past(function)];
        locals.extend(name.map(|name| BodyLocal { name: tree.main_token(name), seen }));
    }
    let body = if is_function { tree.slot(function, 5) } else { Some(function) };
    let mut stack: Vec<(NodeIndex, u32)> = body.map(|body| (body, past(body))).into_iter().collect();
    while let Some((node, end)) = stack.pop() {
        let mut bind = |pattern: NodeIndex, bound: NodeIndex, end: u32| {
            let seen = [past(bound), end];
            locals.extend(pattern_locals(tree, pattern).into_iter().map(|name| BodyLocal { name, seen }));
        };
        let mut inner = end;
        match tree.kind(node) {
            NodeKind::Function => continue,
            NodeKind::Block | NodeKind::Form => inner = past(node),
            NodeKind::Case => {
                inner = past(node);
                let children: Vec<NodeIndex> = tree.children(node).collect();
                for &pattern in children.split_last().map_or(&[][..], |(_, patterns)| patterns) {
                    bind(pattern, pattern, inner);
                }
            }
            NodeKind::Declaration if tree.tokens.kind(tree.main_token(node)) == TokenKind::Let => {
                tree.slot(node, 0).into_iter().for_each(|name| bind(name, node, end));
            }
            NodeKind::LetOperand => tree.slot(node, 0).into_iter().for_each(|pattern| bind(pattern, node, end)),
            _ => {}
        }
        stack.extend(tree.children(node).map(|child| (child, inner)));
    }
    locals
}

/// The names a pattern may bind: its own, that of the whole value, and those of a variant's payload, `.some(value)`.
fn pattern_locals(tree: &SyntaxTree, pattern: NodeIndex) -> Vec<TokenIndex> {
    let mut locals = Vec::new();
    let mut open = vec![pattern];
    while let Some(node) = open.pop() {
        match tree.kind(node) {
            NodeKind::Identifier => locals.push(tree.main_token(node)),
            NodeKind::WholePattern => open.extend(tree.children(node)),
            NodeKind::Call => open.extend(tree.slot(node, 1).into_iter().flat_map(|payload| tree.children(payload))),
            _ => {}
        }
    }
    locals
}

/// The paths a constant writes in source order, each with whether it stands where a value does rather than a type: the
/// type its own name is a member of, and those of its type and its value. The body of a function is left out: it sees
/// no local of the body around it.
fn constant_paths(tree: &SyntaxTree, constant: NodeIndex) -> Vec<(NodeIndex, bool)> {
    let part = |node: NodeIndex, slot: usize, is_value: bool| tree.slot(node, slot).map(|part| (part, is_value));
    let mut paths = Vec::new();
    let owner = part(constant, 0, false).filter(|&(name, _)| tree.kind(name) == NodeKind::Member);
    let mut stack: Vec<(NodeIndex, bool)> =
        [part(constant, 2, true), part(constant, 1, false), owner].into_iter().flatten().collect();
    while let Some((node, is_value)) = stack.pop() {
        match tree.kind(node) {
            NodeKind::Identifier | NodeKind::Member => paths.push((node, is_value)),
            NodeKind::Block => {}
            // The name of a member or a parameter is none it looks up; a function type's may be its type alone.
            NodeKind::Field | NodeKind::Parameter if tree.slot(node, 1).is_some() => {
                stack.extend([part(node, 2, true), part(node, 1, false)].into_iter().flatten());
            }
            NodeKind::Field => stack.extend(part(node, 2, true)),
            NodeKind::Literal | NodeKind::Convert => {
                stack.extend([part(node, 1, true), part(node, 0, false)].into_iter().flatten());
            }
            kind => {
                let is_value = is_value && !matches!(kind, NodeKind::Function | NodeKind::Struct | NodeKind::Union);
                let first = stack.len();
                stack.extend(tree.children(node).map(|child| (child, is_value)));
                stack[first..].reverse();
            }
        }
    }
    paths
}

/// The main token of each operator chain of a tree that folds, in source order.
fn chain_tokens(tree: &SyntaxTree, source: &[u8]) -> Vec<u32> {
    let nodes = tree.kinds.iter().enumerate().filter(|&(_, &kind)| kind == NodeKind::Chain);
    let mut chains: Vec<NodeIndex> = nodes.map(|(index, _)| NodeIndex(index as u32)).collect();
    if chains.is_empty() {
        return Vec::new();
    }
    let clauses = RequiresClauses::of(tree);
    chains.retain(|&chain| clauses.chain_folds(tree, source, chain));
    let mut tokens: Vec<u32> = chains.into_iter().map(|chain| tree.main_token(chain).0).collect();
    tokens.sort_unstable();
    tokens
}

/// The tokens where a tree's syntax errors stand, in source order, none when nothing was lost: each `Error` node, each
/// token the lexer refused, the `let` a scope holds none of, R-210, and for a token that was not the expected one the
/// token before it, since the statement that ends too early holds the mistake, or the token itself where the statement
/// before it ended whole. A scope line's error and a missing `;`, whose fix inserts it, leave every declaration whole,
/// unless its statement went on: the skipped rest is an `Error` node, and the statement before it is in doubt too.
fn fault_tokens(tree: &SyntaxTree) -> Vec<u32> {
    let mut faults: Vec<u32> = Vec::new();
    if tree.diagnostics.is_empty() {
        return faults;
    }
    let errors = tree.kinds.iter().zip(&tree.main_token).filter(|&(&kind, _)| kind == NodeKind::Error);
    faults.extend(errors.map(|(_, &token)| token));
    let declarations = tree.children(SyntaxTree::ROOT).filter_map(|statement| declaration_node(tree, statement));
    let words = declarations.map(|declaration| tree.main_token(declaration));
    faults.extend(words.filter(|&word| tree.tokens.kind(word) == TokenKind::Let).map(|word| word.0));
    faults.sort_unstable();
    // A body left open ends at the file's last token, which may be the `;` of a statement in it.
    let ends_within = |statement: NodeIndex| {
        let value = tree.child_last(declaration_node(tree, statement).unwrap_or(statement));
        value.is_some_and(|value| tree.last_token(value) == tree.last_token(statement))
    };
    // The last tokens of the top level statements that ended whole, a declaration at its own `;` alone, a scope
    // line at its marks too.
    let whole: Vec<u32> = tree
        .children(SyntaxTree::ROOT)
        .filter(|&statement| match tree.tokens.kind(tree.last_token(statement)) {
            TokenKind::Semicolon => !ends_within(statement),
            TokenKind::BraceClose => declaration_node(tree, statement).is_none(),
            _ => tree.kind(statement) == NodeKind::ScopeLine,
        })
        .map(|statement| tree.last_token(statement).0)
        .collect();
    let mut reported: Vec<u32> = Vec::new();
    for diagnostic in &tree.diagnostics {
        let Some(at) = diagnostic.primary().map(|label| label.span.start) else { continue };
        let token = tree.tokens.starts.partition_point(|&start| start <= at).saturating_sub(1) as u32;
        let semicolon = matches!(diagnostic.edits.as_slice(), [edit] if edit.text == ";");
        match diagnostic.code {
            Code::MissingScopeLine | Code::DocCommentAboveScopeLine => {}
            // A malformed number keeps its node, and one ending in a bare `.` is an `Error` node, a fault already.
            Code::LiteralInvalid => {}
            Code::InvalidToken => reported.push(token),
            _ => {
                // A missing `;` is reported right after its statement, before the trivia the next token follows.
                let token = tree.tokens.significant(TokenIndex(token)).0;
                let before = (0..token).rev().find(|&index| !tree.tokens.kind(TokenIndex(index)).is_trivia());
                let before = before.unwrap_or(token);
                if semicolon {
                    // Nothing before the token is in doubt after a missing `;` with nothing skipped.
                    let skipped = faults.binary_search(&token).is_ok();
                    reported.extend(skipped.then_some(before));
                } else {
                    let follows_whole = whole.binary_search(&before).is_ok();
                    reported.push(if follows_whole { token } else { before });
                }
            }
        }
    }
    // Two ascending runs, which the stable sort merges.
    faults.append(&mut reported);
    faults.sort();
    faults
}

/// The tokens of a function's body, when it has one.
fn body_tokens(tree: &SyntaxTree, body: Option<NodeIndex>) -> Option<Range<u32>> {
    body.map(|body| tree.main_token(body).0..tree.last_token(body).0 + 1)
}

/// The part of the tokens `first..=last` a fault stands in, `body` the declaration's body in them.
fn fault_within(faults: &[u32], first: u32, last: u32, body: Option<Range<u32>>) -> SyntaxFault {
    let start = faults.partition_point(|&token| token < first);
    let within = faults[start..].iter().take_while(|&&token| token <= last);
    within
        .map(|token| match &body {
            Some(body) if body.contains(token) => SyntaxFault::Body,
            _ => SyntaxFault::Signature,
        })
        .max()
        .unwrap_or_default()
}

/// The names the top level statements holding a fault could have declared: every name one with a fault outside its body
/// spells, `_` too when it names an operator, whose hole may be what is missing, any name at all when its own is
/// missing, and of one with a fault in its body alone, whose own name was read and whose body may have run past its end
/// and swallowed the declarations below it, each name in the body between a `const` and its type or value. The same
/// names of each string over several lines, which one left open swallowed. A pattern's names over a value are among
/// them without a fault too: P6 binds them, R-212, and the checker refuses the pattern.
fn names_lost_build(tree: &SyntaxTree, source: &[u8], faults: &[u32]) -> NamesLost {
    let mut lost = NamesLost::default();
    for statement in tree.children(SyntaxTree::ROOT) {
        let (first, last) = (tree.main_token(statement).0, tree.last_token(statement).0);
        let declaration = declaration_node(tree, statement);
        let name = declaration.and_then(|declaration| tree.slot(declaration, 0));
        let pattern = name
            .filter(|&name| matches!(tree.kind(name), NodeKind::Literal | NodeKind::Tuple | NodeKind::WholePattern));
        let unbound = |declaration: NodeIndex| aliases_of(tree, source, declaration).is_empty();
        if let Some(pattern) = pattern.filter(|_| declaration.is_some_and(unbound)) {
            names_bound(tree, source, &mut vec![pattern], |name| {
                // `_` binds nothing, and is a lost operator's name here.
                if name != b"_" {
                    lost.name_push(name);
                }
            });
        }
        if faults.is_empty() {
            continue;
        }
        let body = body_tokens(tree, declaration.and_then(|declaration| declaration_shape(tree, declaration).1));
        let doubtful = match (fault_within(faults, first, last, body.clone()), body) {
            (SyntaxFault::None, _) => continue,
            (SyntaxFault::Body, Some(body)) => body,
            _ => first..last + 1,
        };
        let whole = doubtful.start == first;
        if whole && declaration.is_some() {
            match name.map(|name| tree.kind(name)) {
                // A pattern's names are the ones it spells.
                Some(NodeKind::Identifier | NodeKind::Literal | NodeKind::WholePattern) => {}
                Some(NodeKind::Tuple) if name.is_some_and(|name| tree.children(name).next().is_some()) => {}
                Some(
                    NodeKind::OperatorName
                    | NodeKind::MemberOperator
                    | NodeKind::Convert
                    | NodeKind::Member
                    | NodeKind::Call
                    | NodeKind::Index
                    | NodeKind::Chain
                    | NodeKind::Postfix,
                ) => lost.name_push(b"_"),
                _ => return NamesLost { every: true, ..NamesLost::default() },
            }
        }
        lost.tokens_push(&tree.tokens, source, doubtful, whole);
    }
    if !faults.is_empty() {
        names_swallowed_push(tree, source, &mut lost);
    }
    lost
}

/// Adds the names declared in the text of each string from the first that spans a line's end on: one left open takes
/// the lines up to the next quote, wherever that stands, and with them whole declarations, and the quotes after it may
/// open a string where the source closes one.
fn names_swallowed_push(tree: &SyntaxTree, source: &[u8], lost: &mut NamesLost) {
    let mut is_shifted = false;
    for (token, kind) in (0..).map(TokenIndex).zip(&tree.tokens.kinds) {
        let string = matches!(
            kind,
            TokenKind::String
                | TokenKind::StringUnterminated
                | TokenKind::PrefixedString
                | TokenKind::PrefixedStringUnterminated
        );
        if !string {
            continue;
        }
        let text = tree.tokens.text(token, source);
        is_shifted |= text.contains(&b'\n');
        if is_shifted {
            let opening = text.iter().position(|&byte| byte == b'"').map_or(0, |quote| quote + 1);
            let swallowed = &text[opening..];
            let tokens = tokens_scan(swallowed);
            lost.tokens_push(&tokens, swallowed, 0..tokens.count(), false);
        }
    }
}

/// The path of `file.embed("path")`, `None` for any other call.
fn embed_path(tree: &SyntaxTree, source: &[u8], call: NodeIndex) -> Option<String> {
    let callee = tree.slot(call, 0)?;
    let is_name = matches!(tree.kind(callee), NodeKind::Identifier | NodeKind::Member);
    if !is_name || tree.tokens.text(tree.last_token(callee), source) != EMBED_NAME {
        return None;
    }
    let mut arguments = tree.children(tree.slot(call, 1)?);
    let path = arguments.next().filter(|&path| tree.kind(path) == NodeKind::String)?;
    if arguments.next().is_some() {
        return None;
    }
    lang::string_text(tree.tokens.text(tree.main_token(path), source)).ok()
}

/// The mark of a scope that a program holds under one set of arguments alone, R-229.
const SINGLE_MARK: &[u8] = b"single";

/// The name of a scope line's clause, a reserved word, so that no name in the source finds it.
const CLAUSE_NAME: &str = "requires";

/// The name `std/file` declares `file.embed` by.
pub(crate) const EMBED_NAME: &[u8] = b"embed";

/// The summary of a file's tree, its declarations not yet interned; `by_name` for a file of `std/`.
pub(crate) fn summary_build(tree: &SyntaxTree, source: &[u8], by_name: bool) -> FileSummary {
    let read = EntrySource::read(tree, source, by_name);
    let mut summary = entries_read(&read);
    summary.entries_order();
    let mut imports: Vec<(u32, Import)> = Vec::new();
    for (index, kind) in tree.kinds.iter().enumerate() {
        let node = NodeIndex(index as u32);
        if *kind == NodeKind::Call {
            summary.embeds.extend(embed_path(tree, source, node));
        }
        if *kind != NodeKind::ScopeImport {
            continue;
        }
        summary.gives_arguments |= tree.slot(node, 1).is_some();
        let Some(path) = tree.slot(node, 0) else { continue };
        let token = tree.main_token(path);
        if tree.tokens.kind(token) != TokenKind::String {
            continue;
        }
        // A literal that does not decode names no path; its one error is the checker's, at the import's declaration.
        let Ok(text) = lang::string_text(tree.tokens.text(token, source)) else { continue };
        let bytes = tree.byte_range(path);
        let import = Import { path: text_push(&mut summary.text, &text), span: [bytes.start, bytes.end] };
        imports.push((bytes.start, import));
    }
    imports.sort_by_key(|(start, _)| *start);
    summary.imports = imports.into_iter().map(|(_, import)| import).collect();
    let mut diagnostics = tree.diagnostics.clone();
    diagnostics.extend(pattern_names_check(tree, source, FileId(0)));
    // What the parser reported of the line it does not report twice, R-380.
    if diagnostics.is_empty() {
        diagnostics.extend(scope_parameters_check(tree));
    }
    summary.diagnostics = Arc::new(diagnostics);
    summary.names_lost = Arc::new(names_lost_build(tree, source, &read.faults));
    summary
}

/// The scope line's name and an entry for each declaration; the rest of a summary is empty.
fn entries_read(read: &EntrySource<'_>) -> FileSummary {
    let tree = read.tree;
    let mut summary = FileSummary::default();
    let mut ordinals = Ordinals::new();
    scope_line_read(&mut summary, &mut ordinals, read);
    for statement in tree.children(SyntaxTree::ROOT).filter(|&node| tree.kind(node) != NodeKind::ScopeLine) {
        entry_push(&mut summary, &mut ordinals, read, statement);
    }
    summary
}

// ------------------------------------------------------------------------------------------------- declaration copy

/// A declaration copied out of its file, position-free, R-381: tokens and nodes indexed from the copy's start, byte
/// offsets from its first token, its declaration the root at node 0 and an `Eof` after its last token, so it is a
/// tree of its own, which `format::print` gives back as its text. Compared by value, so a copy equal to the last
/// revision's is backdated.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DeclarationSyntax {
    pub source: Vec<u8>,
    pub tree: SyntaxTree,
    /// Where a syntax error stands in it, whose diagnostic is the file's and which the checker reads no further.
    pub fault: SyntaxFault,
    /// Whether it is a function's copy that leaves the body out, `signature_of`.
    pub is_body_removed: bool,
}

/// The subtree at `root` without the subtree at `removed`, its tokens and bytes, as a tree of its own: the root at
/// node 0 and the other nodes in their stored order, children first, the root's children last in `extra`, where the
/// parser puts them, `statement_parse`. A kept node whose last token lies in the removed tokens ends at the token
/// before them.
pub(crate) fn subtree_copy(
    tree: &SyntaxTree,
    source: &[u8],
    root: NodeIndex,
    removed: Option<NodeIndex>,
) -> DeclarationSyntax {
    let first = tree.main_token(root).0;
    let last = tree.last_token(root).0;
    let skipped: Range<u32> = removed.map_or(0..0, |node| tree.main_token(node).0..tree.last_token(node).0 + 1);
    let kept_tokens = (last + 1 - first) as usize - skipped.len();
    let bytes_of = |run: &Range<u32>| {
        tree.tokens.range(TokenIndex(run.start)).start..tree.tokens.range(TokenIndex(run.end - 1)).end
    };
    // The kept tokens are one run, or the two around the removed ones, and a run's tokens tile its bytes.
    let runs = if skipped.is_empty() { [first..last + 1, 0..0] } else { [first..skipped.start, skipped.end..last + 1] };
    let runs = || runs.iter().filter(|run| !run.is_empty());
    let mut copy = DeclarationSyntax {
        source: Vec::with_capacity(runs().map(|run| bytes_of(run).len()).sum()),
        tree: SyntaxTree {
            tokens: Tokens {
                kinds: Vec::with_capacity(kept_tokens + 1),
                starts: Vec::with_capacity(kept_tokens + 1),
                ..Tokens::default()
            },
            ..SyntaxTree::default()
        },
        fault: SyntaxFault::None,
        is_body_removed: removed.is_some(),
    };
    for run in runs() {
        let bytes = bytes_of(run);
        let tokens = run.start as usize..run.end as usize;
        let moved = copy.source.len() as u32;
        copy.tree.tokens.kinds.extend_from_slice(tree.tokens.kinds.get(tokens.clone()).unwrap_or_default());
        let starts = tree.tokens.starts.get(tokens).unwrap_or_default();
        copy.tree.tokens.starts.extend(starts.iter().map(|start| start - bytes.start + moved));
        copy.source.extend_from_slice(source.get(bytes.start as usize..bytes.end as usize).unwrap_or_default());
    }
    copy.tree.tokens.kinds.push(TokenKind::Eof);
    copy.tree.tokens.starts.push(copy.source.len() as u32);
    if !tree.tokens.joined.is_empty() {
        copy.tree.tokens.names_join(&copy.source);
    }
    let token_map = |token: u32| -> u32 {
        if token >= skipped.end {
            token - first - skipped.len() as u32
        } else if token >= skipped.start {
            skipped.start - first - 1
        } else {
            token - first
        }
    };
    let kept_children = |node: NodeIndex| tree.children(node).filter(|&child| Some(child) != removed);
    // Every node adds its children behind the last found, so the list is its own queue.
    let mut nodes: Vec<u32> = Vec::with_capacity(kept_tokens);
    nodes.extend(kept_children(root).map(|child| child.0));
    let mut visited = 0;
    while let Some(&node) = nodes.get(visited) {
        nodes.extend(kept_children(NodeIndex(node)).map(|child| child.0));
        visited += 1;
    }
    // A subtree's nodes stand close together, so a table from the lowest to the highest puts them in their stored
    // order and gives each its place in the copy, 0 for a node that is not kept. A kept node holds 1 until the walk
    // over the table reaches it.
    let lowest = nodes.iter().copied().min().unwrap_or_default();
    let highest = nodes.iter().copied().max().unwrap_or_default();
    let mut places = vec![0_u32; (highest - lowest) as usize + 1];
    for node in nodes.drain(..) {
        if let Some(place) = places.get_mut((node - lowest) as usize) {
            *place = 1;
        }
    }
    for (node, place) in (lowest..).zip(&mut places) {
        if *place != 0 {
            nodes.push(node);
            *place = nodes.len() as u32;
        }
    }
    let node_map = |node: u32| -> u32 {
        let position = node.checked_sub(lowest).and_then(|position| places.get(position as usize));
        position.copied().unwrap_or_default()
    };
    let eof = copy.tree.tokens.count() - 1;
    let kept_nodes = || std::iter::once(root.0).chain(nodes.iter().copied());
    let is_range = |node: &NodeIndex| tree.kind(*node).shape() == Shape::Range;
    let range_slots = kept_nodes().map(NodeIndex).filter(is_range).map(|node| tree.slot_words(node).len());
    copy.tree.kinds = Vec::with_capacity(nodes.len() + 1);
    copy.tree.main_token = Vec::with_capacity(nodes.len() + 1);
    copy.tree.last_token = Vec::with_capacity(nodes.len() + 1);
    copy.tree.data = Vec::with_capacity(nodes.len() + 1);
    copy.tree.extra = Vec::with_capacity(range_slots.sum());
    let data_copy = |node: NodeIndex, extra: &mut Vec<u32>| -> [u32; 2] {
        let data = tree.data(node);
        match tree.kind(node).shape() {
            Shape::Leaf => data,
            Shape::Pair => data.map(|child| if child == 0 { 0 } else { node_map(child) }),
            Shape::Range => {
                let start = extra.len() as u32;
                let children = tree.extra.get(data[0] as usize..data[1] as usize).unwrap_or_default();
                extra.extend(children.iter().map(|&child| if child == 0 { 0 } else { node_map(child) }));
                [start, extra.len() as u32]
            }
        }
    };
    copy.tree.kinds.push(tree.kind(root));
    copy.tree.main_token.push(token_map(first));
    copy.tree.last_token.push(eof);
    copy.tree.data.push([0, 0]);
    for &node in &nodes {
        let node = NodeIndex(node);
        copy.tree.kinds.push(tree.kind(node));
        copy.tree.main_token.push(token_map(tree.main_token(node).0));
        copy.tree.last_token.push(token_map(tree.last_token(node).0));
        let data = data_copy(node, &mut copy.tree.extra);
        copy.tree.data.push(data);
    }
    copy.tree.data[0] = data_copy(root, &mut copy.tree.extra);
    copy
}

/// A declaration's copy with its function body removed, the copy itself where it has none: the one input of
/// `declaration_signature`, R-381.
pub(crate) fn signature_of(syntax: &Arc<DeclarationSyntax>) -> Arc<DeclarationSyntax> {
    let tree = &syntax.tree;
    let body = declaration_node(tree, SyntaxTree::ROOT).and_then(|declaration| declaration_shape(tree, declaration).1);
    let fault = if syntax.fault == SyntaxFault::Body { SyntaxFault::None } else { syntax.fault };
    match body {
        Some(_) => Arc::new(DeclarationSyntax { fault, ..subtree_copy(tree, &syntax.source, SyntaxTree::ROOT, body) }),
        None => Arc::clone(syntax),
    }
}

// -------------------------------------------------------------------------------------------------- declaration places

/// A declaration of a file or of a function's body in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlacedDeclaration {
    pub declaration: Declaration,
    /// Where its copy starts in the file.
    pub start: u32,
    /// Where it ends in an outlined file, whose text alone says so; 0 for any other.
    pub end: u32,
    pub kind: DeclarationKind,
    /// Whether it is an alias whose path starts from an import, `scope "std".io`; true for every name of an outlined
    /// file's scope pattern, whose path is not read.
    pub imports: bool,
    /// `DeclarationEntry::is_bodiless`, false for a function of an outlined file.
    pub is_bodiless: bool,
    /// `DeclarationEntry::holds_declarations`, true where the text of an outlined file's spells a `const`, a second `fn`
    /// or a tag.
    pub holds_declarations: bool,
    /// `DeclarationEntry::has_chains`, true in an outlined file.
    pub has_chains: bool,
}

const _: () = assert!(size_of::<PlacedDeclaration>() == 20);

impl PlacedDeclaration {
    /// The declaration at `index` of a summary whose copy starts at `base` of the file.
    pub(crate) fn of(summary: &FileSummary, index: usize, base: u32) -> Self {
        let entry = &summary.entries[index];
        Self {
            declaration: summary.declarations[index],
            start: base + entry.start,
            end: 0,
            kind: entry.kind,
            imports: summary.text_of(entry.target).starts_with('"'),
            is_bodiless: entry.is_bodiless,
            holds_declarations: entry.holds_declarations,
            has_chains: entry.has_chains,
        }
    }

    /// The declaration of an outline's entry, which is not parsed.
    pub(crate) fn outlined(db: &dyn salsa::Database, file: SourceFile, text: &str, entry: &OutlineEntry) -> Self {
        let [start, end] = entry.span;
        let written = text.get(start as usize..end as usize).unwrap_or_default();
        let behind_name = text.get(entry.name[1] as usize..end as usize).unwrap_or_default();
        Self {
            declaration: outline_declaration(db, file, entry),
            start,
            end,
            kind: entry.kind,
            imports: entry.kind == DeclarationKind::Import || entry.in_pattern,
            is_bodiless: false,
            holds_declarations: outlined_declares(entry.kind, behind_name) || written.contains('#'),
            has_chains: true,
        }
    }
}

/// Whether an outlined declaration may declare constants or hold function literals, by its text behind its name.
fn outlined_declares(kind: DeclarationKind, behind_name: &str) -> bool {
    let value = match kind {
        // The first `fn` of a function is its own, and its parameters begin behind it.
        DeclarationKind::Function => behind_name.split_once('(').map_or(behind_name, |(_, behind)| behind),
        DeclarationKind::Constant => behind_name,
        _ => return false,
    };
    value.contains("const") || value.contains("fn")
}

/// Every declaration of a file in source order, a function's before those of its body, R-050.
pub(crate) fn declarations_placed(db: &dyn salsa::Database, file: SourceFile) -> Vec<PlacedDeclaration> {
    declarations_within(db, file, [0, u32::MAX])
}

/// Those of the file's own declarations that reach into `range` of it, each before those of its body.
pub(crate) fn declarations_within(
    db: &dyn salsa::Database,
    file: SourceFile,
    range: [u32; 2],
) -> Vec<PlacedDeclaration> {
    let part = FilePart { file, range };
    let mut found = Vec::with_capacity(entries_within(db, part).len());
    declarations_visit(db, part, |placed| found.push(placed));
    found
}

/// The bytes of a file from the first of `range` to before the second.
#[derive(Clone, Copy)]
pub(crate) struct FilePart {
    pub(crate) file: SourceFile,
    pub(crate) range: [u32; 2],
}

const _: () = assert!(size_of::<FilePart>() == 16);

/// The numbers of those of a file's entries that reach into the part of it.
fn entries_within(db: &dyn salsa::Database, FilePart { file, range }: FilePart) -> Range<usize> {
    let [first, end] = match file_outline(db, file) {
        Some(outline) => [
            outline.entries.partition_point(|entry| entry.span[1] <= range[0]),
            outline.entries.partition_point(|entry| entry.span[0] < range[1]),
        ],
        None => {
            let summary = file_summary(db, file);
            let end = summary.entries.partition_point(|entry| entry.start < range[1]);
            [summary.declaration_at(range[0]).unwrap_or(0), end]
        }
    };
    first..end.max(first)
}

/// `declarations_within`, each given to `visit`: a file whose bodies declare nothing makes no call to the allocator.
pub(crate) fn declarations_visit<Visit>(db: &dyn salsa::Database, part: FilePart, mut visit: Visit)
where
    Visit: FnMut(PlacedDeclaration),
{
    let mut open: Vec<PlacedDeclaration> = Vec::new();
    let mut with_inner_visit = |of_scope: PlacedDeclaration| {
        let mut next = Some(of_scope);
        while let Some(placed) = next {
            visit(placed);
            if placed.holds_declarations {
                let body = body_summary(db, placed.declaration);
                let inner = (0..body.names.entries.len()).rev();
                open.extend(inner.map(|index| PlacedDeclaration::of(&body.names, index, placed.start)));
            }
            next = open.pop();
        }
    };
    let file = part.file;
    let entries = entries_within(db, part);
    match file_outline(db, file) {
        Some(outline) => {
            let text = file.text(db).text();
            for entry in &outline.entries[entries] {
                with_inner_visit(PlacedDeclaration::outlined(db, file, text, entry));
            }
        }
        None => {
            let summary = file_summary(db, file);
            for index in entries {
                with_inner_visit(PlacedDeclaration::of(&summary, index, 0));
            }
        }
    }
}

/// The file's declarations in source order, each followed by the constants and the function literals of its body.
pub(crate) fn declarations(db: &dyn salsa::Database, file: SourceFile) -> Vec<Declaration> {
    declarations_placed(db, file).into_iter().map(|placed| placed.declaration).collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::database::{Database, SourceInput, name_intern, shaders_refused};
    use crate::loader::{Layout, Library};

    #[test]
    fn a_table_finds_names_that_share_their_prefix_or_are_shorter_than_it() {
        let sorted =
            ["", "a", "ab", "abcdefg", "abcdefgh", "abcdefgh", "abcdefghi", "abcdefghij", "abcdefgi", "é", "éa"];
        let mut table = DeclarationTable::default();
        let layout =
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") };
        let database = Database::new(layout, 1, shaders_refused);
        let input =
            SourceInput::new(&database, PathBuf::from("/project/main.nl"), "main".into(), SourceText::read(Vec::new()));
        let file = SourceFile::new(&database, input, Vec::new());
        for (ordinal, name) in sorted.iter().enumerate() {
            let name_id = name_intern(&database, name);
            table.entries.push(NameEntry {
                name: text_push(&mut table.text, name),
                target: [0, 0],
                binding: 0,
                declaration: Declaration::new(&database, file, None, name_id, 0, ordinal as u32),
                kind: DeclarationKind::Constant,
                public: true,
                faulty: false,
                expands: Expands::No,
            });
        }
        table.order_set((0..sorted.len() as u32).collect());
        let absent = ["Z", "aa", "abcdefghh", "abcdefghijk", "abcdefh", "z", "ê"];
        for name in sorted.into_iter().chain(absent) {
            let start = sorted.partition_point(|&other| other < name);
            let end = sorted.partition_point(|&other| other <= name);
            assert_eq!(table.named(name), start..end, "{name}");
        }
    }
}
