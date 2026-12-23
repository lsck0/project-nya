//! The salsa database, COMPILER_SPEC, Salsa, with a fence around it: the inputs, `SourceFile` and the singleton
//! `Program`, and the queries, each a thin `#[salsa::tracked]` wrapper over `&dyn salsa::Database` whose first
//! statement is its probe, so a memo hit records nothing and the trace's query events count executions, R-381, over a
//! plain function below it. Every result keyed below the file is position-free. The rest of the compiler calls
//! `Database`'s methods, never salsa, and `Database::apply_edit` is the one write path. A method answered without a
//! query executing or waiting on its thread, as salsa's events report them, is a cache hit, and every tree
//! `file_parse` holds is counted from its parse to its eviction in the singleton `TreeLedger`, so the loader's trace
//! carries the cache hits and the peak of trees and of their bytes, R-378.
//!
//! A file's diagnostics name it `FileId(0)`, another file by `file_id`, and a cached result names a place in another
//! declaration by `declaration_file_id`, relative to that declaration, so the result stays position-free; it becomes
//! the bytes of its file when the diagnostic is printed.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use harness::intern::{NameId, NameInterner, TypePool};
use salsa::{Durability, Setter as _};
use serde_json::{Map, Value};

use crate::check::{self, CheckedBody, FunctionInput, LanguageItems, Operators, Signature, Type, TypeKey};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::layout::{self, FRAME_BYTES_MAX, TypeLayout};
use crate::loader::Layout;
use crate::precedence::{self, FilePrecedence, FoldedChains, PrecedenceTable};
use crate::query::{self, DeclarationNames};
use crate::syntax::{
    NodeIndex, NodeKind, Shape, SyntaxTree, TokenIndex, TokenKind, Tokens, parse, pattern_names_check,
};

// ----------------------------------------------------------------------------------------------------------- inputs

/// What reading a source file gave, R-380: its bytes, or the OS error the read failed with.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SourceText {
    Read(Arc<Vec<u8>>),
    Failed(String),
}

impl SourceText {
    /// The text of bytes read, held as read, without a copy.
    pub fn read(bytes: Vec<u8>) -> Self {
        Self::Read(Arc::new(bytes))
    }

    /// The bytes read, none for a failed read.
    pub fn bytes(&self) -> &[u8] {
        match self {
            Self::Read(bytes) => bytes,
            Self::Failed(_) => &[],
        }
    }
}

/// A source file, the input whose id is the table's `FileId`, keyed by its path, COMPILER_SPEC, Interned ids. salsa
/// 0.29's input takes no `id =`, so it holds salsa's 8-byte id, its generation always 0, since inputs are never
/// deleted.
#[salsa::input(debug)]
pub struct SourceFile {
    #[returns(ref)]
    pub path: PathBuf,
    #[returns(ref)]
    pub text: SourceText,
}

/// The program's file set, sorted by path, the one input whole-program queries read, and the layout its imports
/// resolve under, set once.
#[salsa::input(singleton, debug)]
pub struct Program {
    #[returns(ref)]
    pub files: Vec<SourceFile>,
    #[returns(ref)]
    pub layout: Layout,
}

/// A declaration's id: the index of its interned key. The interner never collects, so every generation stays 0 and
/// the index alone is the id, COMPILER_SPEC, Interned ids and arenas. It has no `Ord`, since ids differ between runs;
/// order is the stable key's, `Database::declaration_key`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct DeclarationId(u32);

impl salsa::plumbing::AsId for DeclarationId {
    fn as_id(&self) -> salsa::Id {
        salsa::Id::from_index(self.0)
    }
}

impl salsa::plumbing::FromId for DeclarationId {
    fn from_id(id: salsa::Id) -> Self {
        assert_eq!(id.generation(), 0, "an interner of `revisions = usize::MAX` reused a declaration's slot");
        Self(id.index())
    }
}

/// A declaration by its stable symbol, R-025: its file, its name, its signature syntax hash when it is a function, 0
/// otherwise, and its ordinal among the file's declarations of an equal key, R-186.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = DeclarationId, debug)]
pub struct Declaration {
    #[returns(copy)]
    pub file: SourceFile,
    #[returns(copy)]
    pub name: NameId,
    #[returns(copy)]
    pub signature: u128,
    #[returns(copy)]
    pub ordinal: u32,
}

/// The declaration's index in its interner: a key within one run, never an order, since ids differ between runs.
pub fn declaration_index(declaration: Declaration) -> u32 {
    salsa::plumbing::AsId::as_id(&declaration).index()
}

/// The bit that tells a declaration's `FileId` from a file's; salsa's indices stay below it.
const DECLARATION_FILE_BIT: u32 = 1 << 31;

/// The id by which a diagnostic names a file other than its own, whose id is `FileId(0)`.
pub fn file_id(file: SourceFile) -> FileId {
    let index = salsa::plumbing::AsId::as_id(&file).index();
    assert!(index < DECLARATION_FILE_BIT - 1, "a file's index leaves room for the declarations' bit");
    FileId(index + 1)
}

/// The id by which a cached diagnostic names bytes of another declaration's copy, position-free, R-381.
pub fn declaration_file_id(declaration: Declaration) -> FileId {
    let index = declaration_index(declaration);
    assert!(index < DECLARATION_FILE_BIT, "a declaration's index leaves room for its bit");
    FileId(DECLARATION_FILE_BIT | index)
}

const _: () = assert!(size_of::<SourceText>() == 24);
const _: () = assert!(size_of::<SourceFile>() == 8);
const _: () = assert!(size_of::<Declaration>() == 4);

/// The names every declaration's key holds, interned once per database, COMPILER_SPEC, Interned ids and arenas; set
/// once by `Database::new` and never written again, so no query reading it ever re-executes for it.
#[salsa::input(singleton)]
struct Names {
    #[returns(ref)]
    interner: Arc<NameInterner>,
}

/// The types of every query, interned once per database as its names are; set once and never written again.
#[salsa::input(singleton)]
struct Types {
    #[returns(ref)]
    pool: Arc<TypePool<TypeKey>>,
}

/// The database's type pool, which `check::Type`'s methods alone read.
pub(crate) fn type_pool(db: &dyn salsa::Database) -> &TypePool<TypeKey> {
    Types::get(db).pool(db)
}

/// What lowering a function tells the front end: the hash of its code, R-017, and the bytes of its stack slots.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FunctionCode {
    pub hash: u128,
    pub frame_bytes: u64,
}
const _: () = assert!(size_of::<FunctionCode>() == 32);

/// Lowers a function for its `FunctionCode`, which the driver installs, since the lowering is the back end's and the
/// front end names it only through this, COMPILER_SPEC, Salsa; set once and never written again.
pub type FunctionHash = fn(&FunctionInput) -> FunctionCode;

#[salsa::input(singleton)]
struct CodeHasher {
    hash: Option<FunctionHash>,
}

/// The id of `name` in the database's interner, for what a signature names: a parameter, a field, a C symbol.
pub fn name_intern(db: &dyn salsa::Database, name: &str) -> NameId {
    Names::get(db).interner(db).intern(name)
}

/// The spelling of an id `name_intern` returned.
pub fn name_text(db: &dyn salsa::Database, name: NameId) -> &str {
    Names::get(db).interner(db).name(name)
}

/// The declaration's name, as the database's interner spells it.
pub fn declaration_name(db: &dyn salsa::Database, declaration: Declaration) -> &str {
    name_text(db, declaration.name(db))
}

/// Where `file_parse` counts the trees it holds, set once by `Database::new` and never written again, so no query
/// reading it ever re-executes for it.
#[salsa::input(singleton)]
struct TreeLedger {
    #[returns(ref)]
    count: Arc<TreeCount>,
}

// ---------------------------------------------------------------------------------------------------------- queries

/// The file's tree; a file that did not read is an empty file without diagnostics, R-380. Kept under an LRU of one
/// file per thread, read only by `file_summary` and `declaration_syntax`, R-003.
#[salsa::tracked(returns(clone), lru = 1)]
pub(crate) fn file_parse(db: &dyn salsa::Database, file: SourceFile) -> Arc<HeldTree> {
    let _span = harness::probe!("file_parse");
    let count = TreeLedger::get(db).count(db).clone();
    Arc::new(HeldTree::new(tree_of(file.path(db), file.text(db)), count))
}

#[salsa::tracked(returns(clone))]
pub(crate) fn file_summary(db: &dyn salsa::Database, file: SourceFile) -> Arc<FileSummary> {
    let _span = harness::probe!("file_summary");
    let parsed = file_parse(db, file);
    let mut summary = summary_build(&parsed.tree, file.text(db).bytes());
    let names = Names::get(db).interner(db);
    summary.declarations = summary
        .entries
        .iter()
        .map(|entry| {
            let name = names.intern(summary.text_of(entry.name));
            Declaration::new(db, file, name, signature_join(entry.signature), entry.ordinal)
        })
        .collect();
    Arc::new(summary)
}

#[salsa::tracked(returns(clone))]
pub(crate) fn file_diagnostics(db: &dyn salsa::Database, file: SourceFile) -> Arc<Vec<Diagnostic>> {
    let _span = harness::probe!("file_diagnostics");
    match file.text(db) {
        SourceText::Failed(error) => {
            Arc::new(vec![Diagnostic::read_failed(FileId(0), &file.path(db).to_string_lossy(), error)])
        }
        SourceText::Read(_) => file_summary(db, file).diagnostics.clone(),
    }
}

#[salsa::tracked(returns(clone))]
pub(crate) fn declaration_syntax(db: &dyn salsa::Database, declaration: Declaration) -> Option<Arc<DeclarationSyntax>> {
    let _span = harness::probe!("declaration_syntax");
    let file = declaration.file(db);
    let summary = file_summary(db, file);
    let entry = summary.find(declaration_name(db, declaration), declaration.signature(db), declaration.ordinal(db))?;
    let parsed = file_parse(db, file);
    Some(Arc::new(subtree_copy(&parsed.tree, file.text(db).bytes(), entry.node, None)))
}

#[salsa::tracked(returns(clone))]
pub(crate) fn signature_syntax(db: &dyn salsa::Database, declaration: Declaration) -> Option<Arc<DeclarationSyntax>> {
    let _span = harness::probe!("signature_syntax");
    declaration_syntax(db, declaration).map(|syntax| Arc::new(signature_of(&syntax)))
}

/// The declaration table of a file's scope, a file being a scope, R-026: its declarations by name, position-free,
/// COMPILER_SPEC, Salsa. Every name lookup of the checker reads it in place of the summary, so an edit that moves
/// declarations without changing them leaves it equal and nothing below it executes, R-381.
#[salsa::tracked(returns(clone))]
pub(crate) fn scope_declarations(db: &dyn salsa::Database, file: SourceFile) -> Arc<DeclarationTable> {
    let _span = harness::probe!("scope_declarations");
    let summary = file_summary(db, file);
    let broken = !file_diagnostics(db, file).is_empty();
    let mut names = DeclarationTable { broken, ..DeclarationTable::default() };
    for (entry, &declaration) in summary.entries.iter().zip(&summary.declarations) {
        let name = text_push(&mut names.text, summary.text_of(entry.name));
        names.entries.push(NameEntry { name, declaration, kind: entry.kind, public: entry.public });
    }
    let mut order: Vec<u32> = (0..names.entries.len() as u32).collect();
    order.sort_by(|&left, &right| names.name_of(left).cmp(names.name_of(right)).then(left.cmp(&right)));
    names.order = order;
    Arc::new(names)
}

/// The prelude, `std/core.nl`, when the program holds it, R-258, found once per file set.
#[salsa::tracked(returns(copy))]
pub(crate) fn prelude(db: &dyn salsa::Database) -> Option<SourceFile> {
    let _span = harness::probe!("prelude");
    check::prelude_find(db)
}

/// The language items of `std`'s `@lang` marks, from syntax alone, R-401.
#[salsa::tracked(returns(clone))]
pub(crate) fn language_items(db: &dyn salsa::Database) -> Arc<LanguageItems> {
    let _span = harness::probe!("language_items");
    Arc::new(check::language_items_build(db))
}

/// Reads the declaration's `signature_syntax`, the `scope_declarations` of the scopes its names reach, the language
/// items and the signatures of the imports it names, nothing positioned, R-381.
#[salsa::tracked(returns(clone))]
pub(crate) fn declaration_signature(db: &dyn salsa::Database, declaration: Declaration) -> Arc<Signature> {
    let _span = harness::probe!("declaration_signature");
    Arc::new(check::signature_build(db, declaration))
}

/// The layout of a declared type, R-330, the memo of `layout::type_layout`, whose other types need none. A type that
/// holds itself by value has `LayoutKind::Cyclic`, wherever the cycle was entered, R-198.
#[salsa::tracked(returns(clone), cycle_result = declaration_layout_cyclic)]
pub(crate) fn declaration_layout(db: &dyn salsa::Database, declaration: Declaration) -> Arc<TypeLayout> {
    let _span = harness::probe!("declaration_layout");
    harness::counter!("check.layouts", 1);
    Arc::new(layout::declaration_layout_build(db, declaration))
}

fn declaration_layout_cyclic(_db: &dyn salsa::Database, _id: salsa::Id, _declaration: Declaration) -> Arc<TypeLayout> {
    Arc::new(TypeLayout::cyclic())
}

/// Every operator declaration of the program and its index, for the choice of operators and conversions.
#[salsa::tracked(returns(clone))]
pub(crate) fn operators(db: &dyn salsa::Database) -> Arc<Operators> {
    let _span = harness::probe!("operators");
    Arc::new(check::operators_build(db, Program::get(db).files(db)))
}

/// The operator declarations of one file and their index, for its duplicates, R-186, so they ask no signature of
/// another file.
#[salsa::tracked(returns(clone))]
pub(crate) fn file_operators(db: &dyn salsa::Database, file: SourceFile) -> Arc<Operators> {
    let _span = harness::probe!("file_operators");
    Arc::new(check::operators_build(db, &[file]))
}

/// The groups and operator heads a file declares, from its declarations' copies: the firewall that keeps an edit
/// changing neither from `precedence_table`, R-269.
#[salsa::tracked(returns(clone))]
pub(crate) fn file_precedence(db: &dyn salsa::Database, file: SourceFile) -> Arc<FilePrecedence> {
    let _span = harness::probe!("file_precedence");
    Arc::new(precedence::file_precedence_build(db, file))
}

/// The program's graph of precedence groups and each operator symbol's group, from syntax alone, R-269.
#[salsa::tracked(returns(clone))]
pub(crate) fn precedence_table(db: &dyn salsa::Database) -> Arc<PrecedenceTable> {
    let _span = harness::probe!("precedence_table");
    Arc::new(precedence::precedence_table_build(db))
}

/// The declaration's operator chains folded by the table, R-269; none once its file no longer declares it.
#[salsa::tracked(returns(clone))]
pub(crate) fn expression_fold(db: &dyn salsa::Database, declaration: Declaration) -> Arc<FoldedChains> {
    let _span = harness::probe!("expression_fold");
    let Some(syntax) = declaration_syntax(db, declaration) else { return Arc::default() };
    Arc::new(precedence::chains_fold(&syntax, &precedence_table(db)))
}

#[salsa::tracked(returns(clone))]
pub(crate) fn body_check(db: &dyn salsa::Database, declaration: Declaration) -> Arc<CheckedBody> {
    let _span = harness::probe!("body_check");
    let body = check::body_build(db, declaration);
    harness::counter!("check.expressions", body.expressions.len() as u64);
    Arc::new(body)
}

/// Every name a declaration writes with what the checker resolved it to, and every type it gave, R-340; asked by a query
/// or the language server alone, never by a check.
#[salsa::tracked(returns(clone))]
pub(crate) fn declaration_names(db: &dyn salsa::Database, declaration: Declaration) -> Arc<DeclarationNames> {
    let _span = harness::probe!("declaration_names");
    Arc::new(query::names_build(db, declaration))
}

/// Whether a declaration may lower: its file parsed and it duplicates none above it. A query of its own, so another
/// declaration's new name or signature executes no `function_code` but its dependants'.
#[salsa::tracked(returns(copy))]
pub(crate) fn declaration_lowers(db: &dyn salsa::Database, declaration: Declaration) -> bool {
    let _span = harness::probe!("declaration_lowers");
    !check::file_broken(db, declaration.file(db)) && check::function_duplicated(db, declaration).is_none()
}

/// The hash and the stack of the function's lowered code, `None` for a declaration that lowers to no function or when
/// no lowering is installed, as on the check-only path.
#[salsa::tracked(returns(copy))]
pub(crate) fn function_code(db: &dyn salsa::Database, declaration: Declaration) -> Option<FunctionCode> {
    let _span = harness::probe!("function_code");
    let hash = (*CodeHasher::get(db).hash(db))?;
    check::function_input_build(db, declaration).map(|input| hash(&input))
}

/// The trees `file_parse` holds across every handle of one database: how many and their bytes now, and the peak of
/// each since the database began.
#[derive(Debug, Default)]
struct TreeCount {
    held: AtomicU64,
    bytes: AtomicU64,
    held_peak: AtomicU64,
    bytes_peak: AtomicU64,
}

/// How many trees a database holds and their bytes, now or at the peak.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct TreesHeld {
    pub trees: u64,
    pub bytes: u64,
}

const _: () = assert!(size_of::<TreesHeld>() == 16);

impl TreeCount {
    fn hold(&self, bytes: u64) {
        let held = self.held.fetch_add(1, Ordering::Relaxed) + 1;
        let total = self.bytes.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.held_peak.fetch_max(held, Ordering::Relaxed);
        self.bytes_peak.fetch_max(total, Ordering::Relaxed);
    }

    fn release(&self, bytes: u64) {
        self.held.fetch_sub(1, Ordering::Relaxed);
        self.bytes.fetch_sub(bytes, Ordering::Relaxed);
    }

    fn now(&self) -> TreesHeld {
        TreesHeld { trees: self.held.load(Ordering::Relaxed), bytes: self.bytes.load(Ordering::Relaxed) }
    }

    fn peak(&self) -> TreesHeld {
        TreesHeld { trees: self.held_peak.load(Ordering::Relaxed), bytes: self.bytes_peak.load(Ordering::Relaxed) }
    }
}

/// A tree as `file_parse` holds it, counted in its database's `TreeCount` until salsa's LRU drops it. Compared by
/// its tree alone, the count being bookkeeping.
#[derive(Debug)]
struct HeldTree {
    tree: SyntaxTree,
    bytes: u64,
    count: Arc<TreeCount>,
}

impl HeldTree {
    fn new(tree: SyntaxTree, count: Arc<TreeCount>) -> Self {
        let bytes = tree_bytes(&tree);
        count.hold(bytes);
        Self { tree, bytes, count }
    }
}

impl Drop for HeldTree {
    fn drop(&mut self) {
        self.count.release(self.bytes);
    }
}

impl PartialEq for HeldTree {
    fn eq(&self, other: &Self) -> bool {
        self.tree == other.tree
    }
}

impl Eq for HeldTree {}

/// The bytes a tree's arrays own, its diagnostics' texts left out.
fn tree_bytes(tree: &SyntaxTree) -> u64 {
    fn owned<T>(items: &Vec<T>) -> usize {
        items.capacity() * size_of::<T>()
    }
    let bytes = owned(&tree.tokens.kinds)
        + owned(&tree.tokens.starts)
        + owned(&tree.kinds)
        + owned(&tree.main_token)
        + owned(&tree.last_token)
        + owned(&tree.data)
        + owned(&tree.extra)
        + owned(&tree.diagnostics)
        + owned(&tree.named_items);
    bytes as u64
}

// --------------------------------------------------------------------------------------------------------- database

/// The database: salsa's storage, the layout the loader found and the count of cache hits over every handle. A clone
/// is a reader's handle; a job holds one and drops it when it ends, since the writer waits for every clone.
#[salsa::db]
#[derive(Clone)]
pub struct Database {
    storage: salsa::Storage<Self>,
    cache_hits: Arc<AtomicU64>,
}

#[salsa::db]
impl salsa::Database for Database {}

thread_local! {
    /// The queries this thread executed or waited on another thread for, as salsa's events report them.
    static QUERY_WORK: Cell<u64> = const { Cell::new(0) };
}

/// salsa's event hook: counts on the event's own thread each query that executes or blocks on another thread's
/// execution, the work a cache hit has none of.
fn query_event(event: salsa::Event) {
    if let salsa::EventKind::WillExecute { .. } | salsa::EventKind::WillBlockOn { .. } = event.kind {
        QUERY_WORK.with(|work| work.set(work.get() + 1));
    }
}

/// What one edit changed: the files it added, in path order, and the declarations of the files it changed whose
/// syntax differs, in stable key order, removed and added ones included.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Edit {
    pub added: Vec<SourceFile>,
    pub changed: Vec<Declaration>,
}

/// A declaration's stable key, the order of every list of declarations, R-025.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct DeclarationKey<'database> {
    pub path: &'database Path,
    pub name: &'database str,
    pub signature: u128,
    pub ordinal: u32,
}

/// Whether a caught panic is only the echo of an earlier one: a query that recovers from cycles and panicked, a later
/// phase's not supported yet among the causes, gives each later asker of the revision this in place of its own panic.
pub fn panic_is_echo(payload: &(dyn std::any::Any + Send)) -> bool {
    matches!(payload.downcast_ref::<salsa::Cancelled>(), Some(salsa::Cancelled::PropagatedPanic))
}

impl Database {
    /// An empty program over `layout`; `file_parse` keeps the trees of `threads` files, one per thread.
    pub fn new(layout: Layout, threads: usize) -> Self {
        let mut database =
            Self { storage: salsa::Storage::new(Some(Box::new(query_event))), cache_hits: Arc::default() };
        let _program = Program::builder(Vec::new(), layout).layout_durability(Durability::HIGH).new(&database);
        let _names = Names::builder(Arc::default()).durability(Durability::HIGH).new(&database);
        let _types = Types::builder(Arc::new(check::type_pool_new())).durability(Durability::HIGH).new(&database);
        let _ledger = TreeLedger::builder(Arc::default()).durability(Durability::HIGH).new(&database);
        let _hasher = CodeHasher::builder(None).durability(Durability::HIGH).new(&database);
        file_parse::set_lru_capacity(&mut database, threads.max(1));
        database
    }

    pub fn layout(&self) -> &Layout {
        Program::get(self).layout(self)
    }

    /// Installs the lowering whose hash `function_code` answers, once, before any query asks it.
    pub fn code_hasher_install(&mut self, hash: FunctionHash) {
        CodeHasher::get(self).set_hash(self).with_durability(Durability::HIGH).to(Some(hash));
    }

    pub fn language_items(&self) -> Arc<LanguageItems> {
        self.asked(|database| language_items(database))
    }

    pub fn declaration_signature(&self, declaration: Declaration) -> Arc<Signature> {
        self.asked(|database| declaration_signature(database, declaration))
    }

    pub fn precedence_table(&self) -> Arc<PrecedenceTable> {
        self.asked(|database| precedence_table(database))
    }

    /// The declaration's operator chains as trees, beside its `declaration_syntax`: what the checker and the
    /// expansion read of the precedence stage.
    pub fn expression_fold(&self, declaration: Declaration) -> Arc<FoldedChains> {
        self.asked(|database| expression_fold(database, declaration))
    }

    /// The precedence stage's diagnostics of a file, its groups' and operator heads' and its chains', in position
    /// order; none for a file that did not read or parse, R-380.
    pub fn file_fold_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        if check::file_broken(self, file) {
            return Vec::new();
        }
        let mut diagnostics: Vec<Diagnostic> = Vec::new();
        for problem in self.precedence_table().problems() {
            if problem.place.declaration.file(self) == file {
                diagnostics.push(self.precedence_diagnostic(problem));
            }
        }
        for &declaration in &self.file_summary(file).declarations {
            let folded = self.expression_fold(declaration);
            let start = self.declaration_start(declaration).unwrap_or(0);
            diagnostics.extend(folded.diagnostics.iter().map(|diagnostic| self.diagnostic_moved(diagnostic, start)));
        }
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        diagnostics
    }

    /// A problem of the precedence table in its declaration's file; another file's place is named in a note, since a
    /// file's diagnostics render over that file alone.
    fn precedence_diagnostic(&self, problem: &precedence::Problem) -> Diagnostic {
        let span_of = |place: precedence::Place| {
            let start = self.declaration_start(place.declaration).unwrap_or(0);
            Span::new(FileId(0), start + place.span[0], start + place.span[1])
        };
        let diagnostic = Diagnostic::error(Code::PrecedenceInvalid, problem.message.clone())
            .with_primary(span_of(problem.place), problem.label);
        match problem.other {
            None => diagnostic,
            Some(other) if other.declaration.file(self) == problem.place.declaration.file(self) => {
                diagnostic.with_secondary(span_of(other), "the other one")
            }
            Some(other) => {
                let file = other.declaration.file(self);
                let before = file.text(self).bytes().iter().take(span_of(other).start as usize);
                let line = before.filter(|&&byte| byte == b'\n').count() + 1;
                diagnostic.with_note(format!("the other one is at `{}`, line {line}", file.path(self).display()))
            }
        }
    }

    pub fn body_check(&self, declaration: Declaration) -> Arc<CheckedBody> {
        self.asked(|database| body_check(database, declaration))
    }

    pub fn declaration_names(&self, declaration: Declaration) -> Arc<DeclarationNames> {
        self.asked(|database| declaration_names(database, declaration))
    }

    /// The fields and the line of the declaration's `-compiler_dump check` event, R-378, without its file.
    pub fn declaration_item(&self, declaration: Declaration) -> (Map<String, Value>, String) {
        self.asked(|database| check::declaration_item(database, declaration))
    }

    pub fn type_layout(&self, written: Type) -> Arc<TypeLayout> {
        self.asked(|database| layout::type_layout(database, written))
    }

    /// The hash of the function's lowered code.
    pub fn function_code(&self, declaration: Declaration) -> Option<u128> {
        self.asked(|database| function_code(database, declaration)).map(|code| code.hash)
    }

    /// Asks every declaration's `function_code`, which lowers each function of a program that checked to nya IR and
    /// hashes it, PROJECT_SPEC, Week 4; returns how many lowered.
    pub fn functions_lower(&self) -> u64 {
        let _span = harness::probe!("functions_lower");
        let mut lowered = 0;
        for &file in self.files() {
            for &declaration in &self.file_summary(file).declarations {
                lowered += u64::from(self.function_code(declaration).is_some());
            }
        }
        harness::counter!("check.functions_lowered", lowered);
        lowered
    }

    /// The phase the first body holding a value this one cannot check waits for, in load order; the driver refuses the
    /// program with it once nothing else is wrong.
    pub fn phase_awaited(&self) -> Option<&'static str> {
        self.files().iter().find_map(|&file| {
            self.file_summary(file).declarations.iter().find_map(|&declaration| self.body_check(declaration).waits_for)
        })
    }

    /// Counts what a check read, the declarations of every file and the cache hits so far; returns the declarations.
    pub fn check_count(&self) -> u64 {
        let declarations: u64 =
            self.files().iter().map(|&file| self.file_summary(file).declarations.len() as u64).sum();
        harness::counter!("check.declarations", declarations);
        harness::counter!("check.cache_hits", self.cache_hits());
        declarations
    }

    /// What the lowering reads for a function whose body checked clean, outside salsa, for the driver's module jobs,
    /// which lower again what `function_code` hashed, COMPILER_SPEC, Salsa.
    pub fn function_input(&self, declaration: Declaration) -> Option<FunctionInput> {
        check::function_input_build(self, declaration)
    }

    /// The declaration's diagnostics from its signature and its body, moved from its copy into its file.
    pub fn declaration_diagnostics(&self, declaration: Declaration) -> Vec<Diagnostic> {
        let Some(start) = self.declaration_start(declaration) else { return Vec::new() };
        let signature = self.declaration_signature(declaration);
        let body = self.body_check(declaration);
        signature.diagnostics.iter().chain(&body.diagnostics).map(|found| self.diagnostic_moved(found, start)).collect()
    }

    /// A cached diagnostic with its places in their files: its own copy's moved by `start`, another declaration's by
    /// where that one starts.
    fn diagnostic_moved(&self, diagnostic: &Diagnostic, start: u32) -> Diagnostic {
        let mut diagnostic = diagnostic.clone();
        diagnostic.spans_map(|span| match span.file {
            FileId(0) => Span::new(span.file, span.start + start, span.end + start),
            FileId(id) if id & DECLARATION_FILE_BIT != 0 => {
                let named: Declaration =
                    salsa::plumbing::FromId::from_id(salsa::Id::from_index(id & !DECLARATION_FILE_BIT));
                let start = self.declaration_start(named).expect("a checked result names a standing declaration");
                Span::new(file_id(named.file(self)), span.start + start, span.end + start)
            }
            _ => span,
        });
        diagnostic
    }

    /// The errors of a file's lowered functions: each whose stack slots pass `layout::FRAME_BYTES_MAX`, R-330.
    pub fn file_code_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for &declaration in &self.file_summary(file).declarations {
            let code = self.asked(|database| function_code(database, declaration));
            let Some(code) = code.filter(|code| code.frame_bytes > FRAME_BYTES_MAX) else { continue };
            let error = check::frame_diagnostic(self, declaration, code.frame_bytes);
            let start = self.declaration_start(declaration);
            diagnostics.extend(error.zip(start).map(|(error, start)| self.diagnostic_moved(&error, start)));
        }
        diagnostics
    }

    /// The checker's diagnostics of a file, in position order; none for a file that did not read or parse, whose own
    /// diagnostics are its one report, R-380.
    pub fn file_check_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        if check::file_broken(self, file) {
            return Vec::new();
        }
        self.asked(|database| check::names_unique_check(database, file));
        let summary = self.file_summary(file);
        let mut diagnostics: Vec<Diagnostic> =
            summary.declarations.iter().flat_map(|&declaration| self.declaration_diagnostics(declaration)).collect();
        diagnostics
            .extend(summary.declarations.iter().filter_map(|&declaration| self.duplicate_diagnostic(declaration)));
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        diagnostics
    }

    /// The error of a declaration that duplicates one above it, R-186, at the later name and naming the earlier. It is
    /// the file's, not the declaration's: it holds the place of another, which no position-free query may.
    pub fn duplicate_diagnostic(&self, declaration: Declaration) -> Option<Diagnostic> {
        let earlier = check::function_duplicated(self, declaration)?;
        let own = check::declaration_name_span(self, declaration)?;
        let own = Span::new(FileId(0), own.start, own.end);
        let message = "a second function of one name in one scope, whose parameter and result types tell no use of it \
                       from the first";
        let diagnostic = Diagnostic::error(Code::NameTaken, message.to_owned());
        let diagnostic = diagnostic
            .with_primary(own, "again here")
            .with_secondary(check::declaration_name_span(self, earlier)?, "first here");
        Some(self.diagnostic_moved(&diagnostic, self.declaration_start(declaration)?))
    }

    /// Where the declaration's copy starts in its file.
    pub fn declaration_start(&self, declaration: Declaration) -> Option<u32> {
        let summary = self.file_summary(declaration.file(self));
        summary
            .find(declaration_name(self, declaration), declaration.signature(self), declaration.ordinal(self))
            .map(|entry| entry.start)
    }

    /// The scope path of a file, R-025.
    pub fn scope_path(&self, file: SourceFile) -> String {
        check::scope_path(self, file)
    }

    /// The function's stable symbol, R-025.
    pub fn function_symbol(&self, declaration: Declaration) -> String {
        check::function_symbol(self, declaration)
    }

    /// The file `id` names in a diagnostic of `own`, its positions absolute.
    pub fn diagnostic_file(&self, own: SourceFile, id: FileId) -> SourceFile {
        assert!(id.0 & DECLARATION_FILE_BIT == 0, "a declaration's place is moved into its file before it is shown");
        match id.0.checked_sub(1) {
            Some(index) => salsa::plumbing::FromId::from_id(salsa::Id::from_index(index)),
            None => own,
        }
    }

    /// The program's files, sorted by path.
    pub fn files(&self) -> &[SourceFile] {
        Program::get(self).files(self)
    }

    /// The file at `path`, when the program holds it.
    pub fn file(&self, path: &Path) -> Option<SourceFile> {
        let files = self.files();
        files.binary_search_by(|file| file.path(self).as_path().cmp(path)).ok().map(|index| files[index])
    }

    pub fn path(&self, file: SourceFile) -> &Path {
        file.path(self)
    }

    pub fn text(&self, file: SourceFile) -> &SourceText {
        file.text(self)
    }

    /// Runs `read` over the file's tree, `file_parse`'s memo, which a dump reads and nothing else outside the queries.
    pub fn syntax_tree<Answer>(&self, file: SourceFile, read: impl FnOnce(&SyntaxTree) -> Answer) -> Answer {
        read(&self.asked(|database| file_parse(database, file)).tree)
    }

    pub fn file_summary(&self, file: SourceFile) -> Arc<FileSummary> {
        self.asked(|database| file_summary(database, file))
    }

    /// The file's diagnostics, positions absolute in it: its read failure, or its parse diagnostics.
    pub fn file_diagnostics(&self, file: SourceFile) -> Arc<Vec<Diagnostic>> {
        self.asked(|database| file_diagnostics(database, file))
    }

    /// The declaration's copy, position-free; `None` once its file no longer declares it.
    pub fn declaration_syntax(&self, declaration: Declaration) -> Option<Arc<DeclarationSyntax>> {
        self.asked(|database| declaration_syntax(database, declaration))
    }

    /// The declaration's copy with its body removed, which a body edit leaves equal.
    pub fn signature_syntax(&self, declaration: Declaration) -> Option<Arc<DeclarationSyntax>> {
        self.asked(|database| signature_syntax(database, declaration))
    }

    /// A query's answer, counting a cache hit when no query executed or waited on this thread to give it: exact at
    /// any thread count, though which of two handles asking one query at once finds the memo is the schedule's.
    fn asked<Answer>(&self, query: impl FnOnce(&Self) -> Answer) -> Answer {
        let before = QUERY_WORK.with(Cell::get);
        let answer = query(self);
        if QUERY_WORK.with(Cell::get) == before {
            self.cache_hits.fetch_add(1, Ordering::Relaxed);
        }
        answer
    }

    /// The answers `Database`'s query methods gave without executing a query, over every handle.
    pub fn cache_hits(&self) -> u64 {
        self.cache_hits.load(Ordering::Relaxed)
    }

    /// The trees `file_parse` holds now, across every handle.
    pub fn trees_held(&self) -> TreesHeld {
        TreeLedger::get(self).count(self).now()
    }

    /// The most trees `file_parse` held at once since the database began, and the most bytes.
    pub fn trees_peak(&self) -> TreesHeld {
        TreeLedger::get(self).count(self).peak()
    }

    /// Drops the trees past `file_parse`'s LRU, which salsa does only at a write: the loader calls it after each batch
    /// of jobs, so a load never holds more than the LRU's trees and one batch's. It waits for every other handle.
    pub fn trees_evict(&mut self) {
        salsa::Database::trigger_lru_eviction(self);
    }

    pub fn declaration_key(&self, declaration: Declaration) -> DeclarationKey<'_> {
        DeclarationKey {
            path: declaration.file(self).path(self),
            name: declaration_name(self, declaration),
            signature: declaration.signature(self),
            ordinal: declaration.ordinal(self),
        }
    }

    /// The one write path, for the driver, the language server and hot reload alike: sets each path's text, adding
    /// the paths the program does not hold, the last text winning for a path given twice. A text equal to the held
    /// one writes nothing. Durability is high for the toolchain's `std/`, medium for `vendor/` and low for the
    /// project, so a query over `std` alone verifies in O(1) after a project edit.
    pub fn apply_edit(&mut self, paths: &[PathBuf], texts: Vec<SourceText>) -> Edit {
        let _span = harness::probe!("apply_edit", paths.len() as u64);
        assert_eq!(paths.len(), texts.len(), "apply_edit takes one text per path");
        let edits: BTreeMap<&PathBuf, SourceText> = paths.iter().zip(texts).collect();
        let mut changed_files: Vec<(SourceFile, SourceText, Vec<Copied>)> = Vec::new();
        let mut added_paths: Vec<(&PathBuf, SourceText)> = Vec::new();
        for (path, text) in edits {
            match self.file(path) {
                Some(file) if *file.text(self) == text => {}
                Some(file) => {
                    let before = self.declarations_with_syntax(file);
                    changed_files.push((file, text, before));
                }
                None => added_paths.push((path, text)),
            }
        }
        for (file, text, _) in &changed_files {
            let durability = self.durability(file.path(self));
            file.set_text(self).with_durability(durability).to(text.clone());
        }
        let added: Vec<SourceFile> = added_paths
            .into_iter()
            .map(|(path, text)| {
                let durability = self.durability(path);
                SourceFile::builder(path.clone(), text).text_durability(durability).new(self)
            })
            .collect();
        if !added.is_empty() {
            let mut files = self.files().to_vec();
            files.extend_from_slice(&added);
            files.sort_by(|left, right| left.path(self).cmp(right.path(self)));
            Program::get(self).set_files(self).with_durability(Durability::LOW).to(files);
        }
        let mut changed = Vec::new();
        for (file, _, before) in changed_files {
            changed.extend(declarations_changed(self, before, self.declarations_with_syntax(file)));
        }
        Edit { added, changed }
    }

    /// The file's declarations with their copies, in stable key order.
    fn declarations_with_syntax(&self, file: SourceFile) -> Vec<Copied> {
        let mut declarations: Vec<Copied> = self
            .file_summary(file)
            .declarations
            .iter()
            .map(|&declaration| (declaration, self.declaration_syntax(declaration)))
            .collect();
        declarations.sort_by(|left, right| self.declaration_key(left.0).cmp(&self.declaration_key(right.0)));
        declarations
    }

    fn durability(&self, path: &Path) -> Durability {
        let layout = self.layout();
        if path.starts_with(&layout.std) {
            Durability::HIGH
        } else if path.starts_with(layout.project.join(crate::loader::VENDOR_DIRECTORY)) {
            Durability::MEDIUM
        } else {
            Durability::LOW
        }
    }
}

/// A declaration with its copy, as an edit compares them.
type Copied = (Declaration, Option<Arc<DeclarationSyntax>>);

/// The declarations whose copy differs between two lists of one file, each in stable key order: merged by key, a
/// declaration on one side only is changed too.
fn declarations_changed(database: &Database, before: Vec<Copied>, after: Vec<Copied>) -> Vec<Declaration> {
    let mut changed = Vec::new();
    let mut before = before.into_iter().peekable();
    let mut after = after.into_iter().peekable();
    loop {
        let order = match (before.peek(), after.peek()) {
            (None, None) => break,
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (Some(old), Some(new)) => database.declaration_key(old.0).cmp(&database.declaration_key(new.0)),
        };
        match order {
            std::cmp::Ordering::Less => changed.extend(before.next().map(|(declaration, _)| declaration)),
            std::cmp::Ordering::Greater => changed.extend(after.next().map(|(declaration, _)| declaration)),
            std::cmp::Ordering::Equal => {
                if let (Some((_, old)), Some((declaration, new))) = (before.next(), after.next())
                    && old != new
                {
                    changed.push(declaration);
                }
            }
        }
    }
    changed
}

// ---------------------------------------------------------------------------------------------------------- summary

/// What a declaration is, from syntax alone, which name and type resolution read instead of its signature.
#[repr(u8)]
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum DeclarationKind {
    Constant,
    Function,
    Type,
    Import,
}

impl DeclarationKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Function => "function",
            Self::Type => "type",
            Self::Import => "import",
        }
    }
}

/// A top level declaration of a file's summary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DeclarationEntry {
    /// Its node in the file's tree, the `Annotated` node when it carries marks.
    pub node: NodeIndex,
    /// Its name in `FileSummary::text`, empty for a pattern, whose names R-212 binds at P6.
    pub name: [u32; 2],
    pub ordinal: u32,
    /// Its signature syntax hash when it is a function, else 0, held as two words.
    pub signature: [u64; 2],
    /// Where its copy starts in the file, its first token's byte.
    pub start: u32,
    pub kind: DeclarationKind,
    /// Whether it is `pub`, which an import's member names need, R-021.
    pub public: bool,
}

/// A declaration of a scope's `DeclarationTable`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct NameEntry {
    /// Its name in `DeclarationTable::text`.
    pub name: [u32; 2],
    pub declaration: Declaration,
    pub kind: DeclarationKind,
    pub public: bool,
}

/// A file scope's declarations in source order with their names, kinds and visibility, sorted by name so an overload
/// set is a range, and whether the file did not read or parse: the summary without positions.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct DeclarationTable {
    pub entries: Vec<NameEntry>,
    /// The entries' indices sorted by name, then source order, for `named`.
    pub order: Vec<u32>,
    pub text: String,
    pub broken: bool,
}

impl DeclarationTable {
    fn name_of(&self, index: u32) -> &str {
        let range = self.entries[index as usize].name;
        self.text.get(range[0] as usize..range[1] as usize).unwrap_or_default()
    }

    /// The indices into `order` of the declarations named `name`, by binary search, source order within.
    pub fn named(&self, name: &str) -> std::ops::Range<usize> {
        let start = self.order.partition_point(|&index| self.name_of(index) < name);
        let end = start + self.order[start..].partition_point(|&index| self.name_of(index) == name);
        start..end
    }

    /// The entry at a position of `order`.
    pub fn ordered(&self, position: usize) -> &NameEntry {
        &self.entries[self.order[position] as usize]
    }
}

/// A `scope "path"` of a file, anywhere in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Import {
    /// The path in `FileSummary::text`, without its quotes.
    pub path: [u32; 2],
    /// The bytes of the path literal in its file, quotes included, where a diagnostic of a path that does not load
    /// points, R-143.
    pub span: [u32; 2],
}

const _: () = assert!(size_of::<DeclarationEntry>() == 40);
const _: () = assert!(size_of::<NameEntry>() == 16);
const _: () = assert!(size_of::<Import>() == 16);
const _: () = assert!(size_of::<DeclarationKind>() == 1);

/// A file's summary, COMPILER_SPEC, Pipeline: its scope line's name, its top level declarations in source order with
/// their names, kinds and signature hashes, its imports in source order, names and paths in one text, and its parse
/// diagnostics. It is keyed by the file, so it may hold positions; an edit that changes only positions changes it and
/// nothing below it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileSummary {
    /// The scope line's stated name in `text`, empty when the file has none.
    pub scope_name: [u32; 2],
    pub declarations: Vec<Declaration>,
    /// One per declaration, in the same order.
    pub entries: Vec<DeclarationEntry>,
    /// The entries' indices sorted by stable key, name, signature and ordinal, for `find`.
    pub order: Vec<u32>,
    pub imports: Vec<Import>,
    pub text: String,
    pub diagnostics: Arc<Vec<Diagnostic>>,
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

    /// The entry of a stable key, by binary search over `order`.
    pub fn find(&self, name: &str, signature: u128, ordinal: u32) -> Option<&DeclarationEntry> {
        let index = self
            .order
            .binary_search_by(|&index| self.key(&self.entries[index as usize]).cmp(&(name, signature, ordinal)))
            .ok()?;
        self.entries.get(self.order[index] as usize)
    }
}

fn signature_split(signature: u128) -> [u64; 2] {
    [(signature >> 64) as u64, signature as u64]
}

fn signature_join(signature: [u64; 2]) -> u128 {
    (u128::from(signature[0]) << 64) | u128::from(signature[1])
}

/// The tree of a file's text; a file that did not read is an empty file without diagnostics, R-380.
fn tree_of(path: &Path, text: &SourceText) -> SyntaxTree {
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default();
    let mut tree = parse(text.bytes(), FileId(0), &stem);
    if let SourceText::Failed(_) = text {
        tree.diagnostics.clear();
    }
    tree
}

/// The declaration under a top level statement, `Annotated` unwrapped.
fn declaration_node(tree: &SyntaxTree, statement: NodeIndex) -> Option<NodeIndex> {
    match tree.kind(statement) {
        NodeKind::Declaration => Some(statement),
        NodeKind::Annotated => tree.slot(statement, 1).filter(|&item| tree.kind(item) == NodeKind::Declaration),
        _ => None,
    }
}

/// A declaration's kind and, for a function with one, its body.
fn declaration_shape(tree: &SyntaxTree, declaration: NodeIndex) -> (DeclarationKind, Option<NodeIndex>) {
    let declared_type = tree.slot(declaration, 1);
    match tree.slot(declaration, 2).map(|value| (value, tree.kind(value))) {
        Some((value, NodeKind::Function)) => (DeclarationKind::Function, tree.slot(value, 5)),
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

/// The xxh3-128 of a function's significant tokens, kinds and texts, its body's left out, so neither whitespace,
/// comments, positions nor a body edit change it.
fn signature_hash(tree: &SyntaxTree, source: &[u8], statement: NodeIndex, body: Option<NodeIndex>) -> u128 {
    let skipped = body.map_or(0..0, |body| tree.main_token(body).0..tree.last_token(body).0 + 1);
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    for index in tree.main_token(statement).0..=tree.last_token(statement).0 {
        let kind = tree.tokens.kind(TokenIndex(index));
        if skipped.contains(&index) || kind.is_trivia() {
            continue;
        }
        let text = tree.tokens.text(TokenIndex(index), source);
        hasher.update(&[kind as u8]);
        hasher.update(&(text.len() as u32).to_le_bytes());
        hasher.update(text);
    }
    hasher.digest128()
}

fn text_push(text: &mut String, pushed: &str) -> [u32; 2] {
    let start = text.len() as u32;
    text.push_str(pushed);
    [start, text.len() as u32]
}

/// The summary of a file's tree, its declarations not yet interned. Ordinals count over the names as the summary
/// holds them, borrowed from the source when it is valid UTF-8, so no declaration allocates its name here.
fn summary_build(tree: &SyntaxTree, source: &[u8]) -> FileSummary {
    let mut summary = FileSummary::default();
    let mut ordinals: BTreeMap<(Cow<'_, str>, u128), u32> = BTreeMap::new();
    for statement in tree.children(SyntaxTree::ROOT) {
        if tree.kind(statement) == NodeKind::ScopeLine {
            if let Some(name) = tree.slot(statement, 0) {
                let scope_name = String::from_utf8_lossy(tree.tokens.text(tree.main_token(name), source));
                summary.scope_name = text_push(&mut summary.text, &scope_name);
            }
            continue;
        }
        let Some(declaration) = declaration_node(tree, statement) else { continue };
        let (kind, body) = declaration_shape(tree, declaration);
        let name_bytes: &[u8] = match tree.slot(declaration, 0) {
            Some(name) if tree.kind(name) == NodeKind::Identifier => tree.tokens.text(tree.main_token(name), source),
            _ => b"",
        };
        let name_text = String::from_utf8_lossy(name_bytes);
        let name = text_push(&mut summary.text, &name_text);
        let signature =
            if kind == DeclarationKind::Function { signature_hash(tree, source, statement, body) } else { 0 };
        let ordinal = ordinals.entry((name_text, signature)).or_insert(0);
        let public = tree.tokens.kind(tree.main_token(declaration)) == TokenKind::Pub;
        summary.entries.push(DeclarationEntry {
            node: statement,
            name,
            ordinal: *ordinal,
            signature: signature_split(signature),
            start: tree.byte_range(statement).start,
            kind,
            public,
        });
        *ordinal += 1;
    }
    let mut order: Vec<u32> = (0..summary.entries.len() as u32).collect();
    order.sort_by(|&left, &right| {
        summary.key(&summary.entries[left as usize]).cmp(&summary.key(&summary.entries[right as usize]))
    });
    summary.order = order;
    let mut imports: Vec<(u32, Import)> = Vec::new();
    for (index, kind) in tree.kinds.iter().enumerate() {
        if *kind != NodeKind::ScopeImport {
            continue;
        }
        let node = NodeIndex(index as u32);
        let Some(path) = tree.slot(node, 0) else { continue };
        let token = tree.main_token(path);
        if tree.tokens.kind(token) != TokenKind::String {
            continue;
        }
        let quoted = tree.tokens.text(token, source);
        let unquoted = quoted.get(1..quoted.len().saturating_sub(1)).unwrap_or_default();
        let bytes = tree.tokens.range(token);
        imports.push((
            bytes.start,
            Import {
                path: text_push(&mut summary.text, &String::from_utf8_lossy(unquoted)),
                span: [bytes.start, bytes.end],
            },
        ));
    }
    imports.sort_by_key(|(start, _)| *start);
    summary.imports = imports.into_iter().map(|(_, import)| import).collect();
    let mut diagnostics = tree.diagnostics.clone();
    diagnostics.extend(pattern_names_check(tree, source, FileId(0)));
    summary.diagnostics = Arc::new(diagnostics);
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
}

/// The subtree at `root` without the subtree at `removed`, its tokens and bytes, as a tree of its own: the root at
/// node 0 and the other nodes in their stored order, children first. A kept node whose last token lies in the removed
/// tokens ends at the token before them.
fn subtree_copy(tree: &SyntaxTree, source: &[u8], root: NodeIndex, removed: Option<NodeIndex>) -> DeclarationSyntax {
    let first = tree.main_token(root).0;
    let last = tree.last_token(root).0;
    let skipped: Range<u32> = removed.map_or(0..0, |node| tree.main_token(node).0..tree.last_token(node).0 + 1);
    let kept_tokens = (last + 1 - first) as usize - skipped.len();
    let mut copy = DeclarationSyntax {
        source: Vec::new(),
        tree: SyntaxTree {
            tokens: Tokens { kinds: Vec::with_capacity(kept_tokens + 1), starts: Vec::with_capacity(kept_tokens + 1) },
            ..SyntaxTree::default()
        },
    };
    for index in (first..=last).filter(|index| !skipped.contains(index)) {
        let range = tree.tokens.range(TokenIndex(index));
        copy.tree.tokens.kinds.push(tree.tokens.kind(TokenIndex(index)));
        copy.tree.tokens.starts.push(copy.source.len() as u32);
        copy.source.extend_from_slice(source.get(range.start as usize..range.end as usize).unwrap_or_default());
    }
    copy.tree.tokens.kinds.push(TokenKind::Eof);
    copy.tree.tokens.starts.push(copy.source.len() as u32);
    let token_map = |token: u32| -> u32 {
        if token >= skipped.end {
            token - first - skipped.len() as u32
        } else if token >= skipped.start {
            skipped.start - first - 1
        } else {
            token - first
        }
    };
    let mut nodes: Vec<u32> = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        nodes.push(node.0);
        stack.extend(tree.children(node).filter(|&child| Some(child) != removed));
    }
    nodes.sort_unstable();
    nodes.retain(|&node| node != root.0);
    let node_map = |node: u32| -> u32 {
        match nodes.binary_search(&node) {
            Ok(index) => index as u32 + 1,
            Err(_) => 0,
        }
    };
    let eof = copy.tree.tokens.count() - 1;
    for old in std::iter::once(root.0).chain(nodes.iter().copied()) {
        let node = NodeIndex(old);
        let kind = tree.kind(node);
        copy.tree.kinds.push(kind);
        copy.tree.main_token.push(token_map(tree.main_token(node).0));
        copy.tree.last_token.push(if old == root.0 { eof } else { token_map(tree.last_token(node).0) });
        let data = tree.data(node);
        let data = match kind.shape() {
            Shape::Leaf => data,
            Shape::Pair => data.map(|child| if child == 0 { 0 } else { node_map(child) }),
            Shape::Range => {
                let start = copy.tree.extra.len() as u32;
                let children = tree.extra.get(data[0] as usize..data[1] as usize).unwrap_or_default();
                copy.tree.extra.extend(children.iter().map(|&child| if child == 0 { 0 } else { node_map(child) }));
                [start, copy.tree.extra.len() as u32]
            }
        };
        copy.tree.data.push(data);
    }
    copy
}

/// A declaration's copy with its function body removed: the one input of `declaration_signature`, R-381.
fn signature_of(syntax: &DeclarationSyntax) -> DeclarationSyntax {
    let tree = &syntax.tree;
    let body = declaration_node(tree, SyntaxTree::ROOT).and_then(|declaration| declaration_shape(tree, declaration).1);
    match body {
        Some(_) => subtree_copy(tree, &syntax.source, SyntaxTree::ROOT, body),
        None => syntax.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::print;

    fn database() -> Database {
        Database::new(Layout { std: PathBuf::from("/std"), project: PathBuf::from("/project") }, 1)
    }

    fn read(text: &str) -> SourceText {
        SourceText::read(text.as_bytes().to_vec())
    }

    const MAIN: &str = "/project/main.nl";
    const SOURCE: &str = "scope main;\n\nconst io := scope \"std/io\";\n\n@c_import(.{ library = \"c\" })\n\
        const write: fn(descriptor: s32) -> s64;\n\nconst add := fn(a: u32, b: u32) -> u32 {\n    return a + b;\n};\n\n\
        const Pair := struct { a: u32; };\nconst add := fn(a: u8) -> u8 { return a; };\n";

    const CORE: &str = "scope core;\n@lang(.void) pub const void := struct {};\n";

    /// The codes of the file's check beside a prelude that declares `void`, each with its line.
    fn check_codes(text: &str) -> Vec<(Code, usize)> {
        file_codes([CORE, text], MAIN)
    }

    /// The codes of the check of `path`, the prelude or the main file of those two texts, each with its line.
    fn file_codes(texts: [&str; 2], path: &str) -> Vec<(Code, usize)> {
        let mut database = database();
        let paths = ["/std/core.nl", MAIN];
        let edit = database.apply_edit(&paths.map(PathBuf::from), texts.map(read).into());
        let file = edit.added.into_iter().find(|&file| database.path(file) == Path::new(path)).expect("it is added");
        let text = texts[usize::from(path == MAIN)];
        assert!(database.file_diagnostics(file).is_empty(), "{text}");
        let line = |diagnostic: &Diagnostic| {
            let start = diagnostic.primary().map_or(0, |label| label.span.start as usize);
            text[..start].matches('\n').count() + 1
        };
        database.file_check_diagnostics(file).iter().map(|diagnostic| (diagnostic.code, line(diagnostic))).collect()
    }

    #[test]
    fn a_duplicate_is_reported_once_and_a_forward_declaration_is_none() {
        let twice = "scope main;\nconst f := fn() {};\nconst f := fn() {};\nconst f := fn(x: u8) {};\n";
        assert_eq!(check_codes(twice), [(Code::NameTaken, 3)]);
        for forward in [
            "scope main;\nconst g: fn(x: u8) -> u8;\nconst g := fn(x: u8) -> u8 { return x; };\n",
            "scope main;\nconst main: fn();\nconst main := fn() {};\n",
        ] {
            assert_eq!(check_codes(forward), [(Code::BodyMissing, 2)], "the definition duplicates nothing: {forward}");
        }
        let refused = "scope main;\n@inlined const f := fn() {};\nconst f := fn() {};\n";
        assert_eq!(check_codes(refused), [(Code::MarkInvalid, 2)], "a declaration in error duplicates nothing");
        let unresolved = "scope main;\nconst io := scope \"missing\";\nconst f := fn(x: io.A) {};\n\
            const f := fn(x: io.B) {};\nconst P := struct {};\nconst P.(_) := fn(x: io.A) -> P { return x; };\n\
            const P.(_) := fn(x: io.B) -> P { return x; };\n";
        assert_eq!(check_codes(unresolved), [], "a type an import without a file gives is an error, the import's");
    }

    #[test]
    fn a_duplicate_conversion_or_operator_is_an_error_at_the_second() {
        let conversion = |parameter: &str| format!("const u32.(_) := fn(a: {parameter}) -> u32 {{ return a.x; }};\n");
        let types = "scope main;\nconst P := struct { x: u32; };\nconst Q := struct { x: u32; };\n";
        let text = format!("{types}{}{}", conversion("P"), conversion("Q"));
        assert_eq!(check_codes(&text), [], "another source is another conversion");
        assert_eq!(check_codes(&format!("{text}{}", conversion("Q"))), [(Code::NameTaken, 6)]);
        let operator = |scalar: &str, symbol: &str, name: &str| {
            format!(
                "@intrinsic(\"{scalar}.{name}\") pub const {scalar}.(_ {symbol} _): fn(a: {scalar}, b: {scalar}) -> {scalar};\n"
            )
        };
        let core = format!(
            "{CORE}{}{}{}",
            operator("u8", "+", "add"),
            operator("u8", "-", "subtract"),
            operator("u16", "+", "add")
        );
        let codes = |core: &str| file_codes([core, "scope main;\n"], "/std/core.nl");
        assert_eq!(codes(&core), []);
        assert_eq!(codes(&format!("{core}{}", operator("u8", "+", "add"))), [(Code::NameTaken, 6)]);
    }

    #[test]
    fn an_operator_of_a_later_phase_in_a_broken_file_stops_no_other_files_duplicates() {
        let operator = |symbol: &str, name: &str| {
            format!("@intrinsic(\"u8.{name}\") pub const u8.(_ {symbol} _): fn(a: u8, b: u8) -> u8;\n")
        };
        let core = format!("{CORE}{}{}", operator("+", "add"), operator("-", "subtract"));
        let broken = "scope main;\nconst f := fn(a: u32) -> u32 {\n    return a in;\n};\n\
            const (_ in _) := fn(value: $T, other: $T) -> T { return value; };\n";
        let (database, main) = loaded(broken);
        let codes: Vec<Code> = database.file_diagnostics(main).iter().map(|diagnostic| diagnostic.code).collect();
        assert_eq!(codes, [Code::UnexpectedToken], "the main file has its one error");
        assert_eq!(file_codes([&core, broken], "/std/core.nl"), [], "the prelude asks no signature of the main file");
    }

    #[test]
    fn a_use_of_a_duplicate_takes_the_first_and_is_no_second_error() {
        let calls = "scope main;\nconst f := fn(x: u8) {};\nconst f := fn(x: u8) {};\n\
            const g := fn(x: u8) { f(x); f(3); };\n";
        assert_eq!(check_codes(calls), [(Code::NameTaken, 3)]);
        let conversion = "const u32.(_) := fn(a: P) -> u32 { return a.x; };\n";
        let uses = format!(
            "scope main;\nconst P := struct {{ x: u32; }};\n{conversion}{conversion}\
             const g := fn(p: P) -> u32 {{ return u32.(p); }};\n"
        );
        assert_eq!(check_codes(&uses), [(Code::NameTaken, 4)]);
        let operator = "@intrinsic(\"u8.add\") pub const u8.(_ + _): fn(a: u8, b: u8) -> u8;\n";
        let core = format!("{CORE}{operator}{operator}const add := fn(a: u8, b: u8) -> u8 {{ return a + b; }};\n");
        assert_eq!(file_codes([&core, "scope main;\n"], "/std/core.nl"), [(Code::NameTaken, 4)]);
    }

    #[test]
    fn a_const_underscore_without_a_tag_is_an_error_at_it() {
        for value in ["fn() {}", "3", "struct {}", "scope \"main\""] {
            let text = format!("scope main;\nconst _ := {value};\nconst _ := {value};\n");
            assert_eq!(check_codes(&text), [(Code::TagMissing, 2), (Code::TagMissing, 3)], "{value}");
        }
    }

    #[test]
    fn a_c_import_names_a_symbol() {
        for symbol in ["", "\\0", "ab\\0s", "a b", "é", "gone)", ".text", "main.f() -> void", "llvm.trap", "main"] {
            let text = format!("scope main;\n@c_import(.{{ symbol = \"{symbol}\" }})\nconst abs: fn(x: s32) -> s32;\n");
            assert_eq!(check_codes(&text), [(Code::MarkInvalid, 2)], "{text}");
        }
    }

    fn loaded(text: &str) -> (Database, SourceFile) {
        let mut database = database();
        let edit = database.apply_edit(&[PathBuf::from(MAIN)], vec![read(text)]);
        (database, edit.added[0])
    }

    #[test]
    fn copies_print_their_declaration_and_signatures_drop_the_body() {
        let (database, file) = loaded(SOURCE);
        let summary = database.file_summary(file);
        let add = summary.declarations[2];
        let syntax = database.declaration_syntax(add).expect("add is declared");
        let printed = print(&syntax.tree, &syntax.source).expect("the copy prints");
        assert_eq!(printed, b"const add := fn(a: u32, b: u32) -> u32 {\n    return a + b;\n};");
        let signature = database.signature_syntax(add).expect("add is declared");
        let printed = print(&signature.tree, &signature.source).expect("the signature prints");
        assert_eq!(printed, b"const add := fn(a: u32, b: u32) -> u32 ;");
        let write = database.signature_syntax(summary.declarations[1]).expect("write is declared");
        let printed = print(&write.tree, &write.source).expect("the signature prints");
        assert!(printed.starts_with(b"@c_import(.{ library = \"c\" })\nconst write"), "{printed:?}");
    }

    #[test]
    fn edits_keep_files_sorted_and_skip_equal_texts() {
        let mut database = database();
        let paths = [PathBuf::from("/project/b.nl"), PathBuf::from("/project/a.nl"), PathBuf::from("/std/io.nl")];
        let texts = vec![read("scope b;\n"), read("scope a;\n"), read("scope io;\n")];
        let edit = database.apply_edit(&paths, texts);
        let sorted: Vec<&Path> = database.files().iter().map(|&file| database.path(file)).collect();
        assert_eq!(sorted, [Path::new("/project/a.nl"), Path::new("/project/b.nl"), Path::new("/std/io.nl")]);
        assert_eq!(edit.added.len(), 3);
        let again = database.apply_edit(&paths[..1], vec![read("scope b;\n")]);
        assert_eq!(again, Edit::default());
        assert_eq!(database.durability(Path::new("/std/io.nl")), Durability::HIGH);
        assert_eq!(database.durability(Path::new("/project/vendor/x.org/y/z.nl")), Durability::MEDIUM);
        assert_eq!(database.durability(Path::new("/project/a.nl")), Durability::LOW);
    }
}
