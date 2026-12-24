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
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use harness::NotSupported;
use harness::intern::{NameId, NameInterner, TypePool};
use harness::log::Level;
use salsa::{Durability, Setter as _};
use serde_json::{Map, Value};

use crate::check::{
    self, Attached, Attachments, CheckedBody, Cycles, Found, FunctionInput, LanguageItems, MacroNames, Needs,
    Operators, Signature, SignatureKind, Type, TypeKey, TypeParameters,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::expand::{
    self, Expanded, Expansion, Fault, Template, TemplateCopy, TemplateCycle, TemplateCycles, TemplateNeeds,
    TemplateTable,
};
use crate::interpret::{self, Bytecode, Evaluation, Functions, Limits};
use crate::lang::{self, Scalar, name_prefix};
use crate::layout::{self, FRAME_BYTES_MAX, TypeLayout};
use crate::loader::Layout;
use crate::outline::{self, Outline, OutlineEntry};
use crate::precedence::{self, FilePrecedence, FoldedChains, GROUPS_FUNCTION, PrecedenceTable, RequiresClauses};
use crate::query::{self, DeclarationNames};
use crate::syntax::{
    NodeIndex, NodeKind, Shape, SyntaxTree, TokenIndex, TokenKind, Tokens, names_bound, parse, pattern_names_check,
    statement_parse, tokens_scan,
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
/// deleted. The path is of `HIGH` durability whatever the text's, since it is never written again and `std`'s queries
/// read every path of the program to find `std`'s files.
#[salsa::input(debug)]
pub struct SourceFile {
    #[returns(ref)]
    pub path: PathBuf,
    #[returns(ref)]
    pub text: SourceText,
}

/// A directory an import names or one inside it, which stands as a scope of its files, R-021.
#[salsa::input(debug)]
pub struct SourceDirectory {
    #[returns(ref)]
    pub path: PathBuf,
    /// The files and directories its scope is made of, in path order, as its listing gave them: what else of it the
    /// program loads, by a path of its own, is no part of its scope. Its `index.nl` alone where it has one.
    #[returns(ref)]
    pub held: Vec<ScopeTarget>,
}

/// What an import names, R-021: a file's scope, or a directory's, which holds its files' and directories' scopes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScopeTarget {
    File(SourceFile),
    Directory(SourceDirectory),
}

const _: () = assert!(size_of::<SourceDirectory>() == 8);
const _: () = assert!(size_of::<ScopeTarget>() == 12);

/// The program's file set and the directories its imports read, each sorted by path, the one input whole-program
/// queries read, and the layout its imports resolve under, set once. All of it is of `HIGH` durability: every lookup in
/// the prelude reads it, and an edit of a file's text never writes it.
#[salsa::input(singleton, debug)]
pub struct Program {
    #[returns(ref)]
    pub files: Vec<SourceFile>,
    #[returns(ref)]
    pub directories: Vec<SourceDirectory>,
    #[returns(ref)]
    pub layout: Layout,
    /// The files a command names, read whole though they stand in `std/`.
    #[returns(ref)]
    pub roots: Vec<PathBuf>,
}

/// An id of an interner that never collects, so every generation stays 0 and the index alone is the id,
/// COMPILER_SPEC, Interned ids and arenas. It has no `Ord`, since ids differ between runs; order is the stable key's,
/// `Database::declaration_key`.
macro_rules! immortal_id {
    ($(#[$meta:meta])* $name:ident) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
        pub struct $name(u32);

        impl salsa::plumbing::AsId for $name {
            fn as_id(&self) -> salsa::Id {
                salsa::Id::from_index(self.0)
            }
        }

        impl salsa::plumbing::FromId for $name {
            fn from_id(id: salsa::Id) -> Self {
                assert_eq!(id.generation(), 0, "an interner of `revisions = usize::MAX` reused a slot");
                Self(id.index())
            }
        }
    };
}

immortal_id! {
    /// A declaration's id: the index of its interned key.
    DeclarationId
}

immortal_id! {
    /// An instance's id: the index of its interned key.
    InstanceId
}

/// A declaration by its stable symbol, R-025: its file, the function whose body declares it, `None` for one of the file's
/// scope, its name, its signature syntax hash when it is a function, 0 otherwise, and its ordinal among the
/// declarations of an equal key, R-186. One of `std/` has `outline::name_key` of its name in the hash's place, so that
/// its key is known before its signature is read.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = DeclarationId, debug)]
pub struct Declaration {
    #[returns(copy)]
    pub file: SourceFile,
    #[returns(copy)]
    pub owner: Option<Declaration>,
    #[returns(copy)]
    pub name: NameId,
    #[returns(copy)]
    pub signature: u128,
    #[returns(copy)]
    pub ordinal: u32,
}

/// A template copy's id, the index of its interned key, as `DeclarationId` is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct TemplateCopyIndex(u32);

impl salsa::plumbing::AsId for TemplateCopyIndex {
    fn as_id(&self) -> salsa::Id {
        salsa::Id::from_index(self.0)
    }
}

impl salsa::plumbing::FromId for TemplateCopyIndex {
    fn from_id(id: salsa::Id) -> Self {
        assert_eq!(id.generation(), 0, "an interner of `revisions = usize::MAX` reused a template copy's slot");
        Self(id.index())
    }
}

/// A template for operands of one shape, 2 bits per parameter, R-271: the uses of an equal key share one copy.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = TemplateCopyIndex, debug)]
pub struct TemplateCopyId {
    #[returns(copy)]
    pub template: Declaration,
    #[returns(copy)]
    pub shape: u32,
}

/// The declaration's index in its interner: a key within one run, never an order anything shows, since ids differ
/// between runs.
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

/// A declaration with its compile time arguments, one for each of its parameters, R-051; none for one that is not
/// generic, which is its own one instance.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = InstanceId, debug)]
pub struct Instance {
    #[returns(copy)]
    pub declaration: Declaration,
    #[returns(ref)]
    pub arguments: Vec<Type>,
}

impl Instance {
    /// The one instance of a declaration without parameters.
    pub fn of(db: &dyn salsa::Database, declaration: Declaration) -> Self {
        Self::new(db, declaration, Vec::new())
    }
}

/// The instance's index in its interner, as `declaration_index`.
pub fn instance_index(instance: Instance) -> u32 {
    salsa::plumbing::AsId::as_id(&instance).index()
}

const _: () = assert!(size_of::<SourceText>() == 24);
const _: () = assert!(size_of::<SourceFile>() == 8);
const _: () = assert!(size_of::<Declaration>() == 4);
const _: () = assert!(size_of::<TemplateCopyId>() == 4);
const _: () = assert!(size_of::<Instance>() == 4);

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

/// The C libraries the toolchain ships for the target, R-403, which the driver installs, since they lie on disk and a
/// query reads no file; set once and never written again.
#[salsa::input(singleton)]
struct ShippedLibraries {
    #[returns(ref)]
    names: BTreeSet<String>,
}

/// The names of the shipped C libraries, for `@c_import`.
pub(crate) fn libraries_shipped(db: &dyn salsa::Database) -> &BTreeSet<String> {
    ShippedLibraries::get(db).names(db)
}

/// The id of `name` in the database's interner, for what a signature names: a parameter, a field, a C symbol.
pub fn name_intern(db: &dyn salsa::Database, name: &str) -> NameId {
    Names::get(db).interner(db).intern(name)
}

/// The spelling of an id `name_intern` returned.
pub fn name_text(db: &dyn salsa::Database, name: NameId) -> &str {
    Names::get(db).interner(db).name(name)
}

/// The `file_precedence` of the program's files, held once `Database::precedence_hold` has run and `None` before it.
/// After that an edit writes it only where it changed what a file declares, `program_set` takes out the files that left,
/// and the next hold adds the new ones. So `precedence_table`, which every body's chains read, asks no query of a file on
/// the edit path and keeps the `HIGH` durability `std`'s bodies are verified by.
#[salsa::input(singleton)]
struct PrecedenceHeld {
    #[returns(ref)]
    held: Option<HeldPrecedence>,
}

/// Files of the program in path order, each with what it declares of precedence.
#[derive(Clone, PartialEq, Eq)]
struct HeldPrecedence {
    files: Vec<SourceFile>,
    declared: Vec<Arc<FilePrecedence>>,
}

const _: () = assert!(size_of::<HeldPrecedence>() == 48);

/// Every file's groups and operator heads in the order of `Program::files`: the held ones, and from its query that of a
/// file not held, as each is while a load adds files.
pub(crate) fn program_precedence(db: &dyn salsa::Database) -> Vec<Arc<FilePrecedence>> {
    let files = Program::get(db).files(db);
    let Some(held) = PrecedenceHeld::get(db).held(db) else {
        return files.iter().map(|&file| file_precedence(db, file)).collect();
    };
    // Both are in path order, and every held file is one of the program's.
    let mut entries = held.files.iter().zip(&held.declared).peekable();
    let mut declared = Vec::with_capacity(files.len());
    for &file in files {
        let entry = entries.next_if(|&(&known, _)| known == file);
        declared.push(entry.map_or_else(|| file_precedence(db, file), |(_, declared)| declared.clone()));
    }
    declared
}

/// The declaration's name, as the database's interner spells it.
pub fn declaration_name(db: &dyn salsa::Database, declaration: Declaration) -> &str {
    name_text(db, declaration.name(db))
}

/// The names of outlined files looked up and found so far, by file and key: bookkeeping, as the count of trees is, and
/// never read inside a query. It holds every name the program reads and may hold more, one an edit has since removed or
/// a dump asked for, so `Database::outline_diagnostics` reports none of it unchecked. Salsa's accumulators would say it
/// exactly, but none may stand below a `cycle_result`, R-198.
#[derive(Debug, Default)]
struct NamesFound {
    keys: Mutex<BTreeSet<(u32, u64)>>,
}

#[salsa::input(singleton)]
struct NameLedger {
    #[returns(ref)]
    found: Arc<NamesFound>,
}

/// Notes that a query read what an outlined file declares under a name.
pub(crate) fn name_note(db: &dyn salsa::Database, file: SourceFile, key: u64) {
    let file = salsa::plumbing::AsId::as_id(&file).index();
    let found = NameLedger::get(db).found(db);
    found.keys.lock().unwrap_or_else(PoisonError::into_inner).insert((file, key));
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
    let mut summary = summary_build(&parsed.tree, file.text(db).bytes(), check::file_is_std(db, file));
    if let SourceText::Failed(_) = file.text(db) {
        summary.names_lost = Arc::new(NamesLost { every: true, ..NamesLost::default() });
    }
    summary.declarations_intern(db, file, None);
    Arc::new(summary)
}

/// The outline of a file of `std/`, whose declarations are read one by one where the program uses them; `None` for a
/// project's file, for the one a command names and for one the outline's pass does not know, which are read whole.
#[salsa::tracked(returns(clone))]
pub(crate) fn file_outline(db: &dyn salsa::Database, file: SourceFile) -> Option<Arc<Outline>> {
    let is_root = || Program::get(db).roots(db).contains(file.path(db));
    if !check::file_is_std(db, file) || is_root() {
        return None;
    }
    let _span = harness::probe!("file_outline");
    let SourceText::Read(source) = file.text(db) else { return None };
    let outline = outline::outline_read(source)?;
    harness::log!(Level::Debug, "outline.file", outline.entries.len() as u64, source.len() as u64);
    harness::counter!("outline.declarations", outline.entries.len() as u64);
    Some(Arc::new(outline))
}

/// Whether the file has an outline, which no edit inside its declarations changes.
#[salsa::tracked(returns(copy))]
pub(crate) fn is_outlined(db: &dyn salsa::Database, file: SourceFile) -> bool {
    file_outline(db, file).is_some()
}

/// The keys of an outlined file's names, sorted, each once, which no edit inside its declarations changes; `None` for a
/// file that is read whole. A name it lacks is answered here and makes no `outline_named` of its own.
#[salsa::tracked(returns(as_deref))]
pub(crate) fn outline_keys(db: &dyn salsa::Database, file: SourceFile) -> Option<Vec<u64>> {
    let _span = harness::probe!("outline_keys");
    let mut keys: Vec<u64> = file_outline(db, file)?.entries.iter().map(|entry| entry.key).collect();
    keys.sort_unstable();
    keys.dedup();
    Some(keys)
}

/// The declarations of one name of an outlined file, by its `outline::name_key`: the part of `scope_declarations` a
/// lookup needs, position-free as that is.
#[salsa::tracked(returns(clone))]
pub(crate) fn outline_named(db: &dyn salsa::Database, file: SourceFile, key: u64) -> Arc<DeclarationTable> {
    let _span = harness::probe!("outline_named");
    let Some(outline) = file_outline(db, file) else { return Arc::default() };
    let mut table = DeclarationTable::default();
    for entry in outline.named(key) {
        let declaration = outline_declaration(db, file, entry);
        let name = text_push(&mut table.text, declaration_name(db, declaration));
        // The paths of aliases are read with their declarations.
        let alias = || {
            let syntax = declaration_syntax(db, declaration)?;
            let node = declaration_node(&syntax.tree, SyntaxTree::ROOT)?;
            aliases_of(&syntax.tree, &syntax.source, node).into_iter().next()
        };
        let target = if entry.kind == DeclarationKind::Alias { alias() } else { None };
        let expands = || {
            let syntax = declaration_syntax(db, declaration)?;
            let node = declaration_node(&syntax.tree, SyntaxTree::ROOT)?;
            Some(declaration_expands(&syntax.tree, &syntax.source, node))
        };
        let expands = match entry.kind {
            DeclarationKind::Function if entry.is_free_operator() => Expands::Operator,
            DeclarationKind::Function if !entry.operator => expands().unwrap_or(Expands::No),
            _ => Expands::No,
        };
        table.entries.push(NameEntry {
            declaration,
            name,
            target: text_push(&mut table.text, &target.map_or(String::new(), |alias| alias.target)),
            binding: 0,
            kind: entry.kind,
            public: entry.public,
            // One that does not parse is reported where the program reads it.
            faulty: false,
            expands,
        });
    }
    // Of one name, so in source order.
    table.order_set((0..table.entries.len() as u32).collect());
    if !table.entries.is_empty() {
        name_note(db, file, key);
    }
    Arc::new(table)
}

/// The declaration an outline's entry stands for.
pub(crate) fn outline_declaration(db: &dyn salsa::Database, file: SourceFile, entry: &OutlineEntry) -> Declaration {
    let name = match entry.operator {
        true => String::new(),
        false => outline_text(db, file, entry.name).split_whitespace().collect(),
    };
    Declaration::new(db, file, None, name_intern(db, &name), u128::from(entry.key), entry.ordinal)
}

/// The text of a range of an outline.
pub(crate) fn outline_text(db: &dyn salsa::Database, file: SourceFile, range: [u32; 2]) -> &str {
    let bytes = file.text(db).bytes().get(range[0] as usize..range[1] as usize).unwrap_or_default();
    std::str::from_utf8(bytes).unwrap_or_default()
}

/// The table in which a name of a file's scope is looked up: the whole scope's, or an outlined file's of the name alone.
pub(crate) fn names_of(db: &dyn salsa::Database, file: SourceFile, name: &str) -> Arc<DeclarationTable> {
    let Some(keys) = outline_keys(db, file) else { return scope_declarations(db, file) };
    let key = outline::name_key([name.as_bytes()]);
    match keys.binary_search(&key) {
        Ok(_) => outline_named(db, file, key),
        Err(_) => Arc::default(),
    }
}

/// The declarations of a file that import a scope under a name, in source order.
pub(crate) fn import_declarations(db: &dyn salsa::Database, file: SourceFile) -> Vec<Declaration> {
    match file_outline(db, file) {
        Some(outline) => {
            let imports = outline.entries.iter().filter(|entry| entry.kind == DeclarationKind::Import);
            imports.map(|entry| outline_declaration(db, file, entry)).collect()
        }
        None => {
            let names = scope_declarations(db, file);
            let imports = names.entries.iter().filter(|entry| entry.kind == DeclarationKind::Import);
            imports.map(|entry| entry.declaration).collect()
        }
    }
}

/// A top level declaration by what its file's text says of it, its copy not read.
pub(crate) struct ScopeEntry<'database> {
    pub declaration: Declaration,
    /// Empty for an operator or a pattern without a name.
    pub name: &'database str,
    pub kind: DeclarationKind,
    pub is_public: bool,
}

/// The top level declarations of a file in source order, off its outline where it has one.
pub(crate) fn scope_entries(db: &dyn salsa::Database, file: SourceFile) -> Vec<ScopeEntry<'_>> {
    let entry_of = |declaration: Declaration, kind: DeclarationKind, is_public: bool| ScopeEntry {
        declaration,
        name: declaration_name(db, declaration),
        kind,
        is_public,
    };
    if let Some(outline) = file_outline(db, file) {
        let outlined = outline.entries.iter();
        return outlined
            .map(|entry| entry_of(outline_declaration(db, file, entry), entry.kind, entry.public))
            .collect();
    }
    let summary = file_summary(db, file);
    let declared = summary.entries.iter().zip(&summary.declarations);
    declared.map(|(entry, &declaration)| entry_of(declaration, entry.kind, entry.public)).collect()
}

/// What a file says of itself without its declarations: its stated name, empty without one, where it stands, and its
/// imports, each a path without its quotes and the bytes of its string.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileHead {
    pub scope_name: String,
    pub scope_name_span: [u32; 2],
    pub imports: Vec<(String, [u32; 2])>,
}

pub(crate) fn file_head(db: &dyn salsa::Database, file: SourceFile) -> FileHead {
    if let Some(outline) = file_outline(db, file) {
        let path = |&[start, end]: &[u32; 2]| (outline_text(db, file, [start + 1, end - 1]).to_owned(), [start, end]);
        return FileHead {
            scope_name: outline_text(db, file, outline.scope_name).to_owned(),
            scope_name_span: outline.scope_name,
            imports: outline.imports.iter().map(path).collect(),
        };
    }
    let summary = file_summary(db, file);
    FileHead {
        scope_name: summary.scope_name().to_owned(),
        scope_name_span: summary.scope_name_span,
        imports: summary.imports.iter().map(|import| (summary.import_path(import).to_owned(), import.span)).collect(),
    }
}

/// The constants a function's body declares, R-050, R-210, with their positions in the function's copy: `file_summary`'s
/// twin one scope further in. Asked only of a function whose `DeclarationEntry::has_constants` says it has any.
#[salsa::tracked(returns(clone))]
pub(crate) fn body_summary(db: &dyn salsa::Database, function: Declaration) -> Arc<BodySummary> {
    let _span = harness::probe!("body_summary");
    let Some(syntax) = declaration_syntax(db, function) else { return Arc::default() };
    let mut summary = body_summary_build(&syntax);
    summary.names.declarations_intern(db, function.file(db), Some(function));
    Arc::new(summary)
}

/// The declaration table of a function's body, `scope_declarations`' twin: its constants by name with their blocks,
/// position-free, so an edit that only moves them leaves what reads their names unexecuted.
#[salsa::tracked(returns(clone))]
pub(crate) fn body_declarations(db: &dyn salsa::Database, function: Declaration) -> Arc<BodyTable> {
    let _span = harness::probe!("body_declarations");
    Arc::new(BodyTable::new(&body_summary(db, function)))
}

#[salsa::tracked(returns(clone))]
pub(crate) fn file_diagnostics(db: &dyn salsa::Database, file: SourceFile) -> Arc<Vec<Diagnostic>> {
    let _span = harness::probe!("file_diagnostics");
    match file.text(db) {
        SourceText::Failed(error) => {
            Arc::new(vec![Diagnostic::read_failed(FileId(0), &file.path(db).to_string_lossy(), error)])
        }
        // A declaration that does not parse is reported where the program reads it.
        SourceText::Read(_) if is_outlined(db, file) => Arc::default(),
        SourceText::Read(_) => file_summary(db, file).diagnostics.clone(),
    }
}

#[salsa::tracked(returns(clone))]
pub(crate) fn declaration_syntax(db: &dyn salsa::Database, declaration: Declaration) -> Option<Arc<DeclarationSyntax>> {
    let _span = harness::probe!("declaration_syntax");
    if let Some(owner) = declaration.owner(db) {
        let summary = body_summary(db, owner);
        let entry = summary.names.declared(declaration)?;
        let syntax = declaration_syntax(db, owner)?;
        return Some(Arc::new(subtree_copy(&syntax.tree, &syntax.source, entry.node, None)));
    }
    let file = declaration.file(db);
    if let Some(outline) = file_outline(db, file) {
        let [start, end] = outline.find(declaration.signature(db) as u64, declaration.ordinal(db))?.span;
        let source = file.text(db).bytes().get(start as usize..end as usize)?;
        let tree = statement_parse(source)?;
        return Some(Arc::new(DeclarationSyntax { source: source.to_vec(), tree, fault: SyntaxFault::None }));
    }
    let summary = file_summary(db, file);
    let entry = summary.declared(declaration)?;
    let parsed = file_parse(db, file);
    let copy = subtree_copy(&parsed.tree, file.text(db).bytes(), entry.node, None);
    Some(Arc::new(DeclarationSyntax { fault: entry.fault, ..copy }))
}

#[salsa::tracked(returns(clone))]
pub(crate) fn signature_syntax(db: &dyn salsa::Database, declaration: Declaration) -> Option<Arc<DeclarationSyntax>> {
    let _span = harness::probe!("signature_syntax");
    declaration_syntax(db, declaration).map(|syntax| signature_of(&syntax))
}

/// The declaration table of a file's scope, a file being a scope, R-026: its declarations by name, position-free,
/// COMPILER_SPEC, Salsa. Every name lookup of the checker reads it in place of the summary, so an edit that moves
/// declarations without changing them leaves it equal and nothing below it executes, R-381.
#[salsa::tracked(returns(clone))]
pub(crate) fn scope_declarations(db: &dyn salsa::Database, file: SourceFile) -> Arc<DeclarationTable> {
    let _span = harness::probe!("scope_declarations");
    Arc::new(DeclarationTable::new(&file_summary(db, file)))
}

/// What an alias names once every alias on the way is followed, R-198; the error's silent nothing for one on a cycle or
/// past `check::NEEDS_MAX`. It follows them itself, asking no other alias's.
#[salsa::tracked(returns(clone))]
pub(crate) fn alias_target(db: &dyn salsa::Database, declaration: Declaration) -> Found {
    let _span = harness::probe!("alias_target");
    check::alias_target_build(db, declaration)
}

/// The declarations a constant's value or a type's layout needs, in source order, each once, R-198.
#[salsa::tracked(returns(clone))]
pub(crate) fn declaration_needs(db: &dyn salsa::Database, declaration: Declaration) -> Arc<Vec<Declaration>> {
    let _span = harness::probe!("declaration_needs");
    Arc::new(check::declaration_needs_build(db, declaration))
}

/// The constants, aliases and types that more than `check::NEEDS_MAX` needs follow, or needs without end, found by one
/// pass over the program on no stack of its queries, so it costs what the declarations are, however wide and deep they
/// stand; asked only for a declaration whose needs pass what is followed for it alone.
#[salsa::tracked(returns(clone))]
pub(crate) fn needs_past(db: &dyn salsa::Database, program: Program, needs: Needs) -> Arc<BTreeSet<u32>> {
    let _span = harness::probe!("needs_past");
    Arc::new(check::needs_past_build(db, program, needs))
}

/// Whether the declaration needs itself, needs one that does or needs more than `check::NEEDS_MAX` in a row, so that
/// nothing may compute it. A query that asks another declaration's twin asks this first, and so never nests deeper.
#[salsa::tracked(returns(copy))]
pub(crate) fn needs_too_long(db: &dyn salsa::Database, declaration: Declaration) -> bool {
    let _span = harness::probe!("needs_too_long");
    check::needs_too_long_build(db, declaration)
}

/// The cycles of the constants, aliases and types of the files read whole, R-198, found by one search over all of them;
/// asked only once a declaration cannot be computed.
#[salsa::tracked(returns(clone))]
pub(crate) fn cycles(db: &dyn salsa::Database) -> Arc<Cycles> {
    let _span = harness::probe!("cycles");
    Arc::new(check::cycles_build(db))
}

/// `cycles` among what a declaration of an outlined file needs, the only ones it can be on, asked once it cannot be
/// computed.
#[salsa::tracked(returns(clone))]
pub(crate) fn outlined_cycles(db: &dyn salsa::Database, declaration: Declaration) -> Arc<Cycles> {
    let _span = harness::probe!("outlined_cycles");
    Arc::new(check::outlined_cycles_build(db, declaration))
}

/// The program's files by scope path, R-025, the first by path of several with one.
#[salsa::tracked(returns(clone))]
pub(crate) fn scope_paths(db: &dyn salsa::Database) -> Arc<BTreeMap<String, SourceFile>> {
    let _span = harness::probe!("scope_paths");
    Arc::new(check::scope_paths_build(db))
}

/// The scope an import's path names, R-021, a query of its own per path, so a file added to the program or taken from
/// it executes nothing past this for an import that names what it named before.
#[salsa::tracked(returns(copy))]
pub(crate) fn import_scope(db: &dyn salsa::Database, _program: Program, path: String) -> Option<ScopeTarget> {
    let _span = harness::probe!("import_scope");
    check::import_scope_find(db, &path)
}

/// The scopes a directory's scope holds, R-021, from the stated names of its files and its directories' own names.
#[salsa::tracked(returns(clone))]
pub(crate) fn directory_scopes(db: &dyn salsa::Database, directory: SourceDirectory) -> Arc<DirectoryTable> {
    let _span = harness::probe!("directory_scopes");
    Arc::new(check::directory_scopes_build(db, directory))
}

/// The names a file's scope binds twice or takes from the prelude, R-210, position-free: each diagnostic names its
/// declarations by `declaration_file_id`.
#[salsa::tracked(returns(clone))]
pub(crate) fn scope_diagnostics(db: &dyn salsa::Database, file: SourceFile) -> Arc<Vec<Diagnostic>> {
    let _span = harness::probe!("scope_diagnostics");
    Arc::new(check::scope_diagnostics_build(db, file))
}

/// The names the file's syntax errors could have lost, R-380, and those its patterns bind, which wait for a later phase.
/// It stands apart from `scope_declarations` and is read only by a lookup that found nothing, so what an edit breaks in
/// one declaration re-checks no body that finds its names.
#[salsa::tracked(returns(clone))]
pub(crate) fn names_lost(db: &dyn salsa::Database, file: SourceFile) -> Arc<NamesLost> {
    let _span = harness::probe!("names_lost");
    // A declaration of an outlined file that does not parse keeps its name.
    if is_outlined(db, file) {
        return Arc::default();
    }
    file_summary(db, file).names_lost.clone()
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
/// items and the signatures of the imports and constants it names, nothing positioned, R-381. A constant on a cycle
/// has the error's signature, wherever the cycle was entered, and its `body_check` says so, R-198.
#[salsa::tracked(returns(clone), cycle_result = declaration_signature_cyclic)]
pub(crate) fn declaration_signature(db: &dyn salsa::Database, declaration: Declaration) -> Arc<Signature> {
    let _span = harness::probe!("declaration_signature");
    let template = template(db, declaration);
    code_macro_refuse(template.as_deref());
    match template.as_deref() {
        None | Some(Template { fault: Some(Fault::Later(_)), .. }) => {}
        // A template has no code of its own: a use's copy is what the checker types, R-268.
        Some(_) => {
            let diagnostics = expand::template_diagnostics(db, declaration);
            return Arc::new(Signature { kind: SignatureKind::Skipped, diagnostics, ..Signature::error() });
        }
    }
    Arc::new(check::signature_build(db, declaration))
}

fn declaration_signature_cyclic(
    _db: &dyn salsa::Database,
    _id: salsa::Id,
    _declaration: Declaration,
) -> Arc<Signature> {
    Arc::new(Signature::error())
}

/// The compile time parameters of a struct or union and what they require, R-051, from its syntax alone, so a type may
/// name itself over its own parameters.
#[salsa::tracked(returns(clone))]
pub(crate) fn type_parameters(db: &dyn salsa::Database, declaration: Declaration) -> Arc<TypeParameters> {
    let _span = harness::probe!("type_parameters");
    Arc::new(check::type_parameters_build(db, declaration))
}

/// The attached functions and free operators of one file read whole by their names, from syntax alone, R-185; the edit
/// path asks for no other file's than `file_operators` does.
#[salsa::tracked(returns(clone))]
pub(crate) fn file_attachments(db: &dyn salsa::Database, file: SourceFile) -> Arc<Attachments> {
    let _span = harness::probe!("file_attachments");
    Arc::new(check::attachments_build(db, file))
}

/// The functions the outlined files attach under one name, by `outline::name_key` of the whole of it, in file and source
/// order; `file_attachments` for the files that are read name by name.
#[salsa::tracked(returns(clone))]
pub(crate) fn outlined_attached(db: &dyn salsa::Database, program: Program, key: u64) -> Arc<Vec<Attached>> {
    let _span = harness::probe!("outlined_attached", program.files(db).len() as u64);
    Arc::new(check::outlined_attached_build(db, key))
}

/// The functions the file of a shape attaches to it, what it requires of a type among them, R-223, by name.
#[salsa::tracked(returns(clone))]
pub(crate) fn shape_functions(db: &dyn salsa::Database, shape: Declaration) -> Arc<Vec<(Declaration, String)>> {
    let _span = harness::probe!("shape_functions");
    Arc::new(check::shape_functions_build(db, shape))
}

/// The layout of a declared type, R-330, the memo of `layout::type_layout`, whose other types need none. A type that
/// holds itself by value has `LayoutKind::Cyclic`, wherever the cycle was entered, R-198.
#[salsa::tracked(returns(clone), cycle_result = declaration_layout_cyclic)]
pub(crate) fn declaration_layout(db: &dyn salsa::Database, instance: Instance) -> Arc<TypeLayout> {
    let _span = harness::probe!("declaration_layout");
    harness::counter!("check.layouts", 1);
    Arc::new(layout::declaration_layout_build(db, instance))
}

fn declaration_layout_cyclic(_db: &dyn salsa::Database, _id: salsa::Id, _instance: Instance) -> Arc<TypeLayout> {
    Arc::new(TypeLayout::cyclic())
}

/// The indices of a union's variants in the order of their names, for `check::variant_find`.
#[salsa::tracked(returns(clone))]
pub(crate) fn variant_order(db: &dyn salsa::Database, declaration: Declaration) -> Arc<[u32]> {
    let _span = harness::probe!("variant_order");
    check::variant_order_build(db, declaration)
}

/// The macros a file calls by a name of its own or of a scope it binds, R-255, which most files have none of: what an
/// expansion asks of its calls, so that no other declaration of the file or of its imports expands it again.
#[salsa::tracked(returns(clone))]
pub(crate) fn macro_names(db: &dyn salsa::Database, file: SourceFile) -> Arc<MacroNames> {
    let _span = harness::probe!("macro_names");
    Arc::new(check::macro_names_build(db, file))
}

/// The macro a file calls by a path that `macro_names` does not hold: a longer one, `std.io.println`, and one into an
/// outlined file, whose declarations are read by name.
#[salsa::tracked(returns(copy))]
pub(crate) fn macro_at(db: &dyn salsa::Database, file: SourceFile, path: String) -> Option<Declaration> {
    let _span = harness::probe!("macro_at");
    check::macro_at_build(db, file, &path)
}

/// The declaration as a template, R-268, `None` for any but a free operator's function and one returning `meta.Code`.
/// What reads it found its name.
#[salsa::tracked(returns(clone))]
pub(crate) fn template(db: &dyn salsa::Database, declaration: Declaration) -> Option<Arc<Template>> {
    let _span = harness::probe!("template");
    let file = declaration.file(db);
    if is_outlined(db, file) {
        name_note(db, file, declaration.signature(db) as u64);
    }
    expand::template_read(db, declaration).map(Arc::new)
}

/// Whether the declaration is a macro called by its name, R-255.
pub(crate) fn is_macro(db: &dyn salsa::Database, declaration: Declaration) -> bool {
    template(db, declaration).is_some_and(|template| template.skeleton.is_empty())
}

/// Ends the run as not supported yet at a macro that runs code, R-255, before its body is read as a function's.
pub(crate) fn code_macro_refuse(template: Option<&Template>) {
    if let Some(Template { fault: Some(Fault::Later(phase)), skeleton, .. }) = template
        && skeleton.is_empty()
    {
        harness::not_supported(phase);
    }
}

/// Whether the declaration is a template, or was to be one.
pub(crate) fn is_template(db: &dyn salsa::Database, declaration: Declaration) -> bool {
    template(db, declaration).is_some_and(|template| !matches!(template.fault, Some(Fault::Later(_))))
}

/// The templates a template's own quote expands through and what is wrong with its forms.
#[salsa::tracked(returns(clone))]
pub(crate) fn template_needs(db: &dyn salsa::Database, declaration: Declaration) -> Arc<TemplateNeeds> {
    let _span = harness::probe!("template_needs");
    Arc::new(expand::template_needs_build(db, declaration))
}

/// The templates of the program's files read whole that need themselves, R-198, or one that does.
#[salsa::tracked(returns(clone))]
pub(crate) fn template_cycles(db: &dyn salsa::Database) -> Arc<TemplateCycles> {
    let _span = harness::probe!("template_cycles");
    Arc::new(expand::template_cycles_build(db))
}

/// Whether a template needs itself, apart from every other, so that an edit of one spares the uses of the rest.
#[salsa::tracked(returns(clone))]
pub(crate) fn template_cycle(db: &dyn salsa::Database, declaration: Declaration) -> Arc<TemplateCycle> {
    let _span = harness::probe!("template_cycle");
    Arc::new(match is_outlined(db, declaration.file(db)) {
        true => expand::outlined_cycle_build(db, declaration),
        false => template_cycles(db).of(declaration),
    })
}

/// The names the patterns of a file's declarations declare, sorted.
#[salsa::tracked(returns(ref))]
pub(crate) fn destructured_names(db: &dyn salsa::Database, file: SourceFile) -> Vec<Vec<u8>> {
    let _span = harness::probe!("destructured_names");
    expand::destructured_names_build(db, file)
}

/// The free operators of `std/core`, which every file sees.
#[salsa::tracked(returns(clone))]
pub(crate) fn prelude_templates(db: &dyn salsa::Database) -> Arc<TemplateTable> {
    let _span = harness::probe!("prelude_templates");
    Arc::new(expand::prelude_templates_build(db))
}

/// The free operators a file sees, R-192.
#[salsa::tracked(returns(clone))]
pub(crate) fn template_table(db: &dyn salsa::Database, file: SourceFile) -> Arc<TemplateTable> {
    let _span = harness::probe!("template_table");
    expand::template_table_build(db, file)
}

pub(crate) fn template_copy_id(db: &dyn salsa::Database, template: Declaration, shape: u32) -> TemplateCopyId {
    TemplateCopyId::new(db, template, shape)
}

thread_local! {
    /// The template copies this thread made, so `expansion` tells the copies it made from the ones it shared.
    static COPIES_MADE: Cell<u64> = const { Cell::new(0) };
}

/// The template's copy for one operand shape, made at its first use and shared by the others.
#[salsa::tracked(returns(clone))]
pub(crate) fn template_copy(db: &dyn salsa::Database, copy: TemplateCopyId) -> Arc<TemplateCopy> {
    let _span = harness::probe!("template_copy");
    COPIES_MADE.with(|made| made.set(made.get() + 1));
    let Some(template) = template(db, copy.template(db)) else {
        panic!("a template copy is interned for a declaration that is a template");
    };
    let declaration = copy.template(db);
    let needs = template.holds_uses.then(|| template_needs(db, declaration));
    let patterns = needs.as_ref().map_or(&[][..], |needs| &needs.patterns);
    Arc::new(expand::template_copy_build(declaration, &template, patterns, copy.shape(db)))
}

/// The uses of templates in a declaration and their diagnostics, COMPILER_SPEC, Expansion: what an expansion keeps,
/// the core tree being written again for each reader by `expand::expanded_build`.
#[salsa::tracked(returns(clone))]
pub(crate) fn expansion(db: &dyn salsa::Database, declaration: Declaration) -> Option<Arc<Expansion>> {
    let _span = harness::probe!("expansion");
    let built = expand::expansion_build(db, declaration)?;
    let before = COPIES_MADE.with(Cell::get);
    for found in &built.uses {
        template_copy(db, found.copy);
    }
    let copies = COPIES_MADE.with(Cell::get) - before;
    let uses = built.uses.len() as u64;
    harness::counter!("expand.expansions", uses);
    harness::counter!("expand.copies", copies);
    harness::counter!("expand.copy_hits", uses - copies);
    Some(Arc::new(built))
}

/// The operator declarations of one file and their index: a use reads those of `std/core` and of the scopes declaring
/// its operands' types, never the program's, so the edit path asks no whole-program query, COMPILER_SPEC, Incremental
/// model and queries.
#[salsa::tracked(returns(clone))]
pub(crate) fn file_operators(db: &dyn salsa::Database, file: SourceFile) -> Arc<Operators> {
    let _span = harness::probe!("file_operators");
    Arc::new(check::operators_build(db, file))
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
pub(crate) fn body_check(db: &dyn salsa::Database, instance: Instance) -> Arc<CheckedBody> {
    let _span = harness::probe!("body_check");
    let body = check::body_build(db, instance);
    harness::counter!("check.expressions", body.expressions.len() as u64);
    harness::counter!("check.blocks", body.blocks.len() as u64);
    harness::counter!("check.arms", body.arms.len() as u64);
    harness::counter!("check.patterns", body.patterns.len() as u64);
    harness::counter!("check.guards", body.guards.len() as u64);
    harness::counter!("check.targets", body.targets.len() as u64);
    Arc::new(body)
}

/// Every name a declaration writes with what the checker resolved it to, and every type it gave, R-340; asked by a
/// query or the language server alone, never by a check.
#[salsa::tracked(returns(clone))]
pub(crate) fn declaration_names(db: &dyn salsa::Database, declaration: Declaration) -> Arc<DeclarationNames> {
    let _span = harness::probe!("declaration_names");
    Arc::new(query::names_build(db, declaration))
}

/// Whether a declaration of a file that parsed may lower: it duplicates none above it. A query of its own, so another
/// declaration's new name or signature executes no `function_code` but its dependants'.
#[salsa::tracked(returns(copy))]
pub(crate) fn declaration_lowers(db: &dyn salsa::Database, declaration: Declaration) -> bool {
    let _span = harness::probe!("declaration_lowers");
    check::function_duplicated(db, declaration).is_none()
}

/// An invocation's id, its index in its interner as a declaration's is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct InvocationId(u32);

impl salsa::plumbing::AsId for InvocationId {
    fn as_id(&self) -> salsa::Id {
        salsa::Id::from_index(self.0)
    }
}

impl salsa::plumbing::FromId for InvocationId {
    fn from_id(id: salsa::Id) -> Self {
        assert_eq!(id.generation(), 0, "an interner of `revisions = usize::MAX` reused an invocation's slot");
        Self(id.index())
    }
}

/// A call an evaluation begins with, its function and the value of its arguments, R-080.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = InvocationId, debug)]
pub struct Invocation {
    #[returns(copy)]
    pub declaration: Declaration,
    #[returns(ref)]
    pub arguments: interpret::Value,
}

/// What a declaration is to the interpreter: the bytecode of its body, position-free as the body is.
#[salsa::tracked(returns(clone))]
pub(crate) fn function_bytecode(db: &dyn salsa::Database, declaration: Declaration) -> interpret::Code {
    let _span = harness::probe!("function_bytecode");
    let signature = declaration_signature(db, declaration);
    match signature.function().map(|function| &function.implementation) {
        Some(check::Implementation::CImport { .. }) => interpret::Code::Foreign,
        Some(check::Implementation::Intrinsic(intrinsic)) => {
            interpret::Code::Bytecode(Arc::new(Bytecode::of_intrinsic(*intrinsic)))
        }
        _ => {
            let Some(input) = check::function_input_build(db, Instance::of(db, declaration)) else {
                let waits_for = body_check(db, Instance::of(db, declaration)).waits_for;
                return waits_for.map_or(interpret::Code::Broken, interpret::Code::Awaits);
            };
            if let Some(phase) = interpret::phase_awaited(db, &input) {
                return interpret::Code::Awaits(phase);
            }
            let bytecode = interpret::bytecode_build(db, declaration, &input);
            harness::counter!("interpret.instructions", bytecode.instructions.len() as u64);
            interpret::Code::Bytecode(Arc::new(bytecode))
        }
    }
}

/// What a top level evaluation gave under the build's budgets, R-080. A cancelled one unwinds and is never held,
/// R-081.
#[salsa::tracked(returns(clone))]
pub(crate) fn evaluation(db: &dyn salsa::Database, invocation: Invocation) -> Arc<Evaluation> {
    let _span = harness::probe!("evaluation");
    let (declaration, arguments) = (invocation.declaration(db), invocation.arguments(db));
    Arc::new(interpret::evaluate(db, &QueriedFunctions(db), declaration, arguments, Limits::BUILD))
}

/// The program's functions, each through its query.
struct QueriedFunctions<'database>(&'database dyn salsa::Database);

impl Functions for QueriedFunctions<'_> {
    fn code(&self, declaration: Declaration) -> interpret::Code {
        function_bytecode(self.0, declaration)
    }
}

/// A declaration of a file or of a function's body in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PlacedDeclaration {
    pub declaration: Declaration,
    /// Where its copy starts in the file.
    pub start: u32,
    /// Where it ends in an outlined file, whose text alone says so; 0 for any other.
    pub end: u32,
    pub kind: DeclarationKind,
    /// Whether it is an alias whose path starts from an import, `scope "std".io`.
    pub imports: bool,
    /// `DeclarationEntry::is_bodiless`, false for a function of an outlined file.
    pub is_bodiless: bool,
    /// `DeclarationEntry::has_constants`, true where the text of an outlined file's spells a `const`.
    pub has_constants: bool,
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
            has_constants: entry.has_constants,
            has_chains: entry.has_chains,
        }
    }

    /// The declaration of an outline's entry, which is not parsed.
    pub(crate) fn outlined(db: &dyn salsa::Database, file: SourceFile, entry: &OutlineEntry) -> Self {
        let [start, end] = entry.span;
        let behind_name = file.text(db).bytes().get(entry.name[1] as usize..end as usize).unwrap_or_default();
        Self {
            declaration: outline_declaration(db, file, entry),
            start,
            end,
            kind: entry.kind,
            imports: entry.kind == DeclarationKind::Import,
            is_bodiless: false,
            has_constants: entry.kind == DeclarationKind::Function
                && behind_name.windows(b"const".len()).any(|word| word == b"const"),
            has_chains: true,
        }
    }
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
    let of_file: Vec<PlacedDeclaration> = match file_outline(db, file) {
        Some(outline) => {
            let first = outline.entries.partition_point(|entry| entry.span[1] <= range[0]);
            let end = outline.entries.partition_point(|entry| entry.span[0] < range[1]).max(first);
            outline.entries[first..end].iter().map(|entry| PlacedDeclaration::outlined(db, file, entry)).collect()
        }
        None => {
            let summary = file_summary(db, file);
            let first = summary.declaration_at(range[0]).unwrap_or(0);
            let end = summary.entries.partition_point(|entry| entry.start < range[1]).max(first);
            (first..end).map(|index| PlacedDeclaration::of(&summary, index, 0)).collect()
        }
    };
    let mut found = Vec::with_capacity(of_file.len());
    let mut open: Vec<PlacedDeclaration> = Vec::new();
    for of_scope in of_file {
        open.push(of_scope);
        while let Some(placed) = open.pop() {
            found.push(placed);
            if placed.has_constants {
                let body = body_summary(db, placed.declaration);
                let inner = (0..body.names.entries.len()).rev();
                open.extend(inner.map(|index| PlacedDeclaration::of(&body.names, index, placed.start)));
            }
        }
    }
    found
}

/// The file's declarations in source order, each followed by the constants of its body.
pub(crate) fn declarations(db: &dyn salsa::Database, file: SourceFile) -> Vec<Declaration> {
    declarations_placed(db, file).into_iter().map(|placed| placed.declaration).collect()
}

/// Asks all a check of the program reads: the files read whole, what the language items name and the functions reached.
#[salsa::tracked]
fn program_read(db: &dyn salsa::Database, program: Program) {
    precedence_table(db);
    for &file in program.files(db) {
        if let Some(outline) = file_outline(db, file) {
            for &index in &outline.marked {
                outline_named(db, file, outline.entries[index as usize].key);
            }
            continue;
        }
        scope_diagnostics(db, file);
        for placed in declarations_placed(db, file) {
            declaration_signature(db, placed.declaration);
            if !placed.is_bodiless {
                body_check(db, Instance::of(db, placed.declaration));
            }
        }
    }
    for &(_, instance) in program_instances(db).iter() {
        body_check(db, instance);
    }
}

/// The instances with arguments that the program's functions reach, each with the file of the function that reaches it
/// first, in path and source order, COMPILER_SPEC, Code generation.
#[salsa::tracked(returns(clone))]
pub(crate) fn program_instances(db: &dyn salsa::Database) -> Arc<Vec<(SourceFile, Instance)>> {
    let _span = harness::probe!("program_instances");
    let found = check::program_instances_build(db, |instance, depth| Some(reached_body(db, instance, depth)));
    harness::counter!("check.instances", found.len() as u64);
    Arc::new(found)
}

/// The body of an instance the program reaches `depth` calls deep; one past the depth is R-311's error.
fn reached_body(db: &dyn salsa::Database, instance: Instance, depth: usize) -> Arc<CheckedBody> {
    if depth > check::INSTANCE_DEPTH_MAX {
        harness::not_supported("P5");
    }
    body_check(db, instance)
}

/// The hash and the stack of the function's lowered code, `None` for an instance that lowers to no function or when
/// no lowering is installed, as on the check-only path.
#[salsa::tracked(returns(copy))]
pub(crate) fn function_code(db: &dyn salsa::Database, instance: Instance) -> Option<FunctionCode> {
    let _span = harness::probe!("function_code");
    let hash = (*CodeHasher::get(db).hash(db))?;
    check::function_input_build(db, instance).map(|input| hash(&input))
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

/// The database: salsa's storage, the layout the loader found, the count of cache hits over every handle and what the
/// program reads of outlined files. A clone is a reader's handle; a job holds one and drops it when it ends, since the
/// writer waits for every clone.
#[salsa::db]
#[derive(Clone)]
pub struct Database {
    storage: salsa::Storage<Self>,
    cache_hits: Arc<AtomicU64>,
    /// The files that left the program, by path: an input is never freed, so a file that comes back takes its own.
    files_left: Arc<BTreeMap<PathBuf, SourceFile>>,
    outlined: Arc<Mutex<Option<(salsa::Revision, OutlinedReads)>>>,
}

/// What the program reads of its outlined files, found once a revision, since each file's check asks it.
#[derive(Clone, Default)]
struct OutlinedReads {
    /// The names found, by file and key.
    names: Option<Arc<BTreeSet<(u32, u64)>>>,
    /// Those a database that nothing else was asked finds, by the file's path: `names` may hold one the program no
    /// longer reads.
    names_read: Option<Arc<BTreeMap<PathBuf, BTreeSet<u64>>>>,
    instances: Option<Arc<Vec<(SourceFile, Instance)>>>,
    /// The first form of a later phase met while the rest was found, which no later asker is told again.
    form_dropped: Option<Arc<Option<NotSupported>>>,
    /// The first form the program reaches, for who has only an echo of it.
    form_echoed: Option<Arc<Option<NotSupported>>>,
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

/// Why a reader's queries stopped before they answered, COMPILER_SPEC, LSP and the tool surface.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReadStop {
    /// The handle's own `ReadToken` was cancelled.
    Cancelled,
    /// A write is waiting: the reader's revision is over.
    Edited,
    /// Another handle's execution of a query this one waited for panicked, or an earlier one of this revision did in a
    /// query that recovers from cycles, `panic_is_echo`, which no later ask runs again.
    Crashed,
}

/// What one step of a file's check found: its diagnostics, moved into their files, and the phase its declaration's body
/// waits for, `CheckedBody::waits_for`.
#[derive(Default)]
pub struct StepFound {
    pub diagnostics: Vec<Diagnostic>,
    pub waits_for: Option<&'static str>,
}

impl FromIterator<Diagnostic> for StepFound {
    fn from_iter<Found: IntoIterator<Item = Diagnostic>>(diagnostics: Found) -> Self {
        Self { diagnostics: diagnostics.into_iter().collect(), waits_for: None }
    }
}

/// What runs the steps of a file's check, `Database::file_check_by`.
pub type CheckRun<'run, Stop> =
    &'run mut dyn FnMut(u32, &mut dyn FnMut(&Database) -> StepFound) -> Result<Option<StepFound>, Stop>;

/// Cancels the queries of the handle that gave it.
pub struct ReadToken(salsa::CancellationToken);

impl ReadToken {
    pub fn cancel(&self) {
        self.0.cancel();
    }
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

/// Runs `work` to its end or to the form of a later phase it holds, `None` for the echo of one an earlier asker met;
/// any other panic goes on.
pub fn supported<Answer>(work: impl FnOnce() -> Answer) -> Result<Answer, Option<NotSupported>> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|payload| match payload.downcast::<NotSupported>() {
        Ok(form) => Some(*form),
        Err(payload) if panic_is_echo(payload.as_ref()) => None,
        Err(payload) => resume_unwind(payload),
    })
}

impl Database {
    /// An empty program over `layout`; `file_parse` keeps the trees of `threads` files, one per thread.
    pub fn new(layout: Layout, threads: usize) -> Self {
        Self::with_events(layout, threads, Box::new(query_event))
    }

    /// `new` over `events` as salsa's event hook.
    fn with_events(layout: Layout, threads: usize, events: Box<dyn Fn(salsa::Event) + Send + Sync>) -> Self {
        let storage = salsa::Storage::new(Some(events));
        let mut database =
            Self { storage, cache_hits: Arc::default(), files_left: Arc::default(), outlined: Arc::default() };
        let _program =
            Program::builder(Vec::new(), Vec::new(), layout, Vec::new()).durability(Durability::HIGH).new(&database);
        let _names = Names::builder(Arc::default()).durability(Durability::HIGH).new(&database);
        let _types = Types::builder(Arc::new(check::type_pool_new())).durability(Durability::HIGH).new(&database);
        let _ledger = TreeLedger::builder(Arc::default()).durability(Durability::HIGH).new(&database);
        let _found = NameLedger::builder(Arc::default()).durability(Durability::HIGH).new(&database);
        let _hasher = CodeHasher::builder(None).durability(Durability::HIGH).new(&database);
        let _precedence = PrecedenceHeld::builder(None).durability(Durability::HIGH).new(&database);
        let _libraries = ShippedLibraries::builder(BTreeSet::new()).durability(Durability::HIGH).new(&database);
        file_parse::set_lru_capacity(&mut database, threads.max(1));
        database
    }

    pub fn layout(&self) -> &Layout {
        Program::get(self).layout(self)
    }

    /// Names the file a command reads, before any query asks for it: one of `std/` is then checked whole.
    pub fn roots_set(&mut self, roots: Vec<PathBuf>) {
        Program::get(self).set_roots(self).with_durability(Durability::HIGH).to(roots);
    }

    /// Installs the lowering whose hash `function_code` answers, once, before any query asks it.
    pub fn code_hasher_install(&mut self, hash: FunctionHash) {
        CodeHasher::get(self).set_hash(self).with_durability(Durability::HIGH).to(Some(hash));
    }

    /// Installs the names of the C libraries the toolchain ships for the target, once, before any query asks them.
    pub fn libraries_install(&mut self, names: BTreeSet<String>) {
        ShippedLibraries::get(self).set_names(self).with_durability(Durability::HIGH).to(names);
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
    /// order; none for a file that did not read or parse, R-380. The chains of an outlined file are reported with the
    /// functions the program reaches, by `file_check_diagnostics`.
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
        for declaration in self.functions_reached(file, |placed| placed.has_chains) {
            let folded = self.expression_fold(declaration);
            diagnostics.extend(self.diagnostics_move(declaration, folded.diagnostics.iter()));
        }
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        diagnostics
    }

    /// A problem of the precedence table in its declaration's file, the other place labelled in the file it stands in.
    fn precedence_diagnostic(&self, problem: &precedence::Problem) -> Diagnostic {
        let span_of = |file: FileId, place: precedence::Place| Span::new(file, place.span[0], place.span[1]);
        let mut diagnostic = Diagnostic::error(Code::PrecedenceInvalid, problem.message.clone())
            .with_primary(span_of(FileId(0), problem.place), problem.label);
        if let Some(other) = problem.other {
            let file = declaration_file_id(other.declaration);
            diagnostic = diagnostic.with_secondary(span_of(file, other), "the other one");
        }
        self.diagnostic_moved(&diagnostic, self.declaration_start(problem.place.declaration).unwrap_or(0))
    }

    pub fn body_check(&self, declaration: Declaration) -> Arc<CheckedBody> {
        self.instance_check(Instance::of(self, declaration))
    }

    pub fn declaration_names(&self, declaration: Declaration) -> Arc<DeclarationNames> {
        self.asked(|database| declaration_names(database, declaration))
    }

    /// The fields and the line of the declaration's `-compiler_dump check` event, R-378, without its file.
    pub fn declaration_item(&self, declaration: Declaration) -> (Map<String, Value>, String) {
        self.asked(|database| check::declaration_item(database, declaration))
    }

    pub fn function_bytecode(&self, declaration: Declaration) -> interpret::Code {
        self.asked(|database| function_bytecode(database, declaration))
    }

    /// Calls a function while compiling, R-077, on arguments `interpret::arguments_join` laid out.
    pub fn evaluation(&self, declaration: Declaration, arguments: interpret::Value) -> Arc<Evaluation> {
        self.asked(|database| evaluation(database, Invocation::new(database, declaration, arguments)))
    }

    /// `evaluation` under other budgets than the build's, outside salsa, for the executors of the differential tests.
    pub fn evaluation_within(
        &self,
        declaration: Declaration,
        arguments: &interpret::Value,
        limits: Limits,
    ) -> Evaluation {
        interpret::evaluate(self, &QueriedFunctions(self), declaration, arguments, limits)
    }

    pub fn type_layout(&self, written: Type) -> Arc<TypeLayout> {
        self.asked(|database| layout::type_layout(database, written))
    }

    /// The declaration's uses of templates and what is wrong with them.
    pub fn expansion(&self, declaration: Declaration) -> Option<Arc<Expansion>> {
        self.asked(|database| expansion(database, declaration))
    }

    /// The declaration in core forms, written anew for the caller.
    pub fn expanded(&self, declaration: Declaration) -> Option<Expanded> {
        expand::expanded_build(self, declaration)
    }

    pub fn instance_check(&self, instance: Instance) -> Arc<CheckedBody> {
        self.asked(|database| body_check(database, instance))
    }

    /// The instances with arguments that the program's functions reach, each with the file that reaches it first.
    pub fn program_instances(&self) -> Arc<Vec<(SourceFile, Instance)>> {
        self.asked(|database| program_instances(database))
    }

    /// The hash of the function's lowered code.
    pub fn function_code(&self, declaration: Declaration) -> Option<u128> {
        self.instance_code(Instance::of(self, declaration))
    }

    pub fn instance_code(&self, instance: Instance) -> Option<u128> {
        self.asked(|database| function_code(database, instance)).map(|code| code.hash)
    }

    /// The bodies the program reads: those of the declarations of every file read whole, in load order, then of the
    /// instances reached. All that follows the check of the files, the lowering first, starts here, so a form of a later
    /// phase that the check met and no file named ends the run here with its phase: a query that met one gives every
    /// later asker an echo alone.
    fn instances_read(&self) -> Vec<Instance> {
        let whole = self.files().iter().filter(|&&file| !is_outlined(self, file));
        let declared = whole.flat_map(|&file| self.declarations(file));
        let mut instances: Vec<Instance> = declared.map(|declaration| Instance::of(self, declaration)).collect();
        let reached = self.part_ask(|| self.program_instances());
        if let Some(NotSupported(phase)) = self.form_unnamed() {
            harness::not_supported(phase);
        }
        let reached = reached.expect("the instances of a program that reaches no form of a later phase");
        instances.extend(reached.iter().map(|&(_, instance)| instance));
        instances
    }

    /// Panics when a program no diagnostic reports holds a body that did not check, which a declaration in error
    /// elsewhere or a value that waits for a later phase would explain and nothing here does.
    pub fn bodies_clean_assert(&self) {
        for instance in self.instances_read() {
            let body = self.instance_check(instance);
            assert!(
                body.is_clean() || body.waits_for.is_some(),
                "the body of `{}` is in error and none is reported",
                self.declaration_key(instance.declaration(self)).name
            );
        }
    }

    /// Asks the `function_code` of every declaration and every instance reached, which lowers each function of a
    /// program that checked to nya IR and hashes it, PROJECT_SPEC, Week 4; returns how many lowered.
    pub fn functions_lower(&self) -> u64 {
        let _span = harness::probe!("functions_lower");
        if cfg!(debug_assertions) {
            self.bodies_clean_assert();
        }
        let read = self.instances_read().into_iter();
        let lowered = read.filter(|&instance| self.instance_code(instance).is_some()).count() as u64;
        harness::counter!("check.functions_lowered", lowered);
        lowered
    }

    /// The phase the first body holding a value this one cannot check waits for, in load order; the driver refuses the
    /// program with it once nothing else is wrong.
    pub fn phase_awaited(&self) -> Option<&'static str> {
        self.instances_read().into_iter().find_map(|instance| self.instance_check(instance).waits_for)
    }

    /// Counts what a check read, the declarations of every file, of an outlined one those whose names were looked up, and
    /// the cache hits so far; returns the declarations.
    pub fn check_count(&self) -> u64 {
        let read = |file: SourceFile| match file_outline(self, file) {
            Some(outline) => self.names_found(file).into_iter().map(|key| outline.named(key).count()).sum::<usize>(),
            None => self.declarations(file).len(),
        };
        let declarations: u64 = self.files().iter().map(|&file| read(file) as u64).sum();
        harness::counter!("check.declarations", declarations);
        harness::counter!("check.cache_hits", self.cache_hits());
        declarations
    }

    /// Asks all a check of the program reads. A form of a later phase stops the one query that asks it all, and each
    /// part is then asked alone, so that such a form in one body hides no mistake of `std/` that another reads.
    fn program_ask(&self) {
        let whole = self.part_ask(|| {
            self.asked(|database| {
                program_read(database, Program::get(database));
            });
        });
        if whole.is_some() {
            return;
        }
        for &file in self.files() {
            if let Some(outline) = self.file_outline(file) {
                for &index in &outline.marked {
                    outline_named(self, file, outline.entries[index as usize].key);
                }
                continue;
            }
            self.part_ask(|| scope_diagnostics(self, file).len());
            for declaration in self.declarations(file) {
                self.part_ask(|| self.declaration_signature(declaration));
                self.part_ask(|| self.body_check(declaration));
            }
        }
        self.instances_found();
    }

    /// Asks one part of what the program reads; `None` where a form of a later phase stops it. The first form is held,
    /// `form_dropped`, since a query that met one gives every later asker an echo alone; so is an echo that came first.
    fn part_ask<Part>(&self, ask: impl FnOnce() -> Part) -> Option<Part> {
        match supported(ask) {
            Ok(part) => Some(part),
            Err(form) => {
                self.outlined_held(|reads| &mut reads.form_dropped, || form);
                None
            }
        }
    }

    /// One part of what the program reads of its outlined files, held for the revision once `find` found it. Two threads
    /// may both find it, and find the same.
    fn outlined_held<Part>(
        &self,
        part: impl Fn(&mut OutlinedReads) -> &mut Option<Arc<Part>>,
        find: impl FnOnce() -> Part,
    ) -> Arc<Part> {
        let revision = salsa::plumbing::current_revision(self);
        let held = |found: Option<Arc<Part>>| {
            let mut outlined = self.outlined.lock().unwrap_or_else(PoisonError::into_inner);
            if outlined.as_ref().is_none_or(|(of, _)| *of != revision) {
                *outlined = Some((revision, OutlinedReads::default()));
            }
            let (_, reads) = outlined.as_mut()?;
            let slot = part(reads);
            if slot.is_none() {
                *slot = found;
            }
            slot.clone()
        };
        if let Some(found) = held(None) {
            return found;
        }
        let found = Arc::new(find());
        held(Some(found.clone())).unwrap_or(found)
    }

    /// `program_instances`, past the bodies that hold a form of a later phase and past the depth.
    fn instances_found(&self) -> Arc<Vec<(SourceFile, Instance)>> {
        self.part_ask(|| self.program_instances()).unwrap_or_else(|| {
            self.outlined_held(
                |reads| &mut reads.instances,
                || {
                    let body_of = |instance, depth| self.part_ask(|| reached_body(self, instance, depth));
                    check::program_instances_build(self, body_of)
                },
            )
        })
    }

    /// The keys of the names found in an outlined file.
    fn names_found(&self, file: SourceFile) -> BTreeSet<u64> {
        let found = self.outlined_held(|reads| &mut reads.names, || self.names_find());
        let file = salsa::plumbing::AsId::as_id(&file).index();
        found.range((file, 0)..=(file, u64::MAX)).map(|&(_, key)| key).collect()
    }

    /// The names a database of the same files finds in an outlined file when nothing else was asked of it.
    fn names_read(&self, file: SourceFile) -> BTreeSet<u64> {
        let read = self.outlined_held(
            |reads| &mut reads.names_read,
            || {
                let rebuilt = self.rebuilt();
                let outlined = rebuilt.files().iter().filter(|&&file| is_outlined(&rebuilt, file));
                outlined.map(|&file| (file.path(&rebuilt).clone(), rebuilt.names_found(file))).collect()
            },
        );
        read.get(file.path(self)).cloned().unwrap_or_default()
    }

    /// The names found in every outlined file, by file and key, once all the program reads has been asked for: what its
    /// queries looked up and what the signatures of that name in turn.
    fn names_find(&self) -> BTreeSet<(u32, u64)> {
        self.program_ask();
        let mut known: BTreeSet<(u32, u64)> = BTreeSet::new();
        loop {
            let found = NameLedger::get(self).found(self).keys.lock().unwrap_or_else(PoisonError::into_inner).clone();
            if found.len() == known.len() {
                return known;
            }
            for &(id, key) in found.difference(&known) {
                let named: SourceFile = salsa::plumbing::FromId::from_id(salsa::Id::from_index(id));
                let outline = self.file_outline(named);
                for entry in outline.iter().flat_map(|outline| outline.named(key)) {
                    self.part_ask(|| self.declaration_signature(outline_declaration(self, named, entry)));
                }
            }
            known = found;
        }
    }

    /// A database of the same files that nothing was asked yet.
    fn rebuilt(&self) -> Self {
        let mut database = Self::new(self.layout().clone(), 1);
        database.roots_set(Program::get(self).roots(self).clone());
        let (paths, texts): (Vec<PathBuf>, Vec<SourceText>) =
            self.files().iter().map(|&file| (file.path(self).clone(), file.text(self).clone())).unzip();
        database.apply_edit(&paths, texts);
        let path_of = |held: &ScopeTarget| match held {
            ScopeTarget::File(file) => file.path(self).clone(),
            ScopeTarget::Directory(directory) => directory.path(self).clone(),
        };
        let directories = self.directories().iter();
        let listed = directories
            .map(|directory| (directory.path(self).clone(), directory.held(self).iter().map(path_of).collect()))
            .collect();
        let files = paths.iter().filter_map(|path| database.file(path)).collect();
        database.program_set(files, listed);
        database
    }

    /// The diagnostics of the names the program looks up in an outlined file, of their signatures and what those name in
    /// turn, and of the language items, which the compiler itself names, R-401; the file's own report where a name of it
    /// does not parse.
    fn outline_diagnostics(&self, file: SourceFile, outline: &Outline) -> Vec<Diagnostic> {
        let mut names = self.names_found(file);
        // Every program reads the language items; another name found may be one the program no longer reads.
        let items: BTreeSet<u64> = outline.marked.iter().map(|&index| outline.entries[index as usize].key).collect();
        let others: BTreeSet<u64> = names.difference(&items).copied().collect();
        if !self.names_diagnostics(file, outline, &others).is_empty() {
            let read = self.names_read(file);
            names.retain(|key| items.contains(key) || read.contains(key));
        }
        self.names_diagnostics(file, outline, &names)
    }

    /// The functions of an outlined file that the program reaches and whose mistakes are theirs: one in an instance
    /// with arguments is the compiler's own, since its `requires` let the call in.
    fn outlined_functions(&self, file: SourceFile) -> Vec<Instance> {
        let reached = self.instances_found();
        let reached = reached.iter().map(|&(_, instance)| instance);
        reached
            .filter(|instance| instance.declaration(self).file(self) == file && instance.arguments(self).is_empty())
            .collect()
    }

    /// The diagnostics of an outlined file's names and their signatures, the file's own report where one does not parse.
    /// A form of a later phase stops the one part that holds it, and hides no mistake of another name.
    fn names_diagnostics(&self, file: SourceFile, outline: &Outline, names: &BTreeSet<u64>) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        for &key in names {
            for entry in outline.named(key) {
                let declaration = outline_declaration(self, file, entry);
                if self.declaration_syntax(declaration).is_none() {
                    return file_parse(self, file).tree.diagnostics.clone();
                }
                if let Some(signature) = self.part_ask(|| self.declaration_signature(declaration)) {
                    diagnostics.extend(self.diagnostics_move(declaration, signature.diagnostics.iter()));
                }
                if !entry.operator {
                    diagnostics.extend(self.part_ask(|| self.duplicate_diagnostic(declaration)).flatten());
                }
            }
            let bound = self.part_ask(|| {
                self.asked(|database| check::name_diagnostics(database, file, &outline_named(database, file, key)))
            });
            let bound = bound.iter().flatten();
            diagnostics.extend(bound.map(|diagnostic| self.diagnostic_moved(diagnostic, 0)));
        }
        diagnostics
    }

    /// What the lowering reads for a function whose body checked clean, outside salsa, for the driver's module jobs,
    /// which lower again what `function_code` hashed, COMPILER_SPEC, Salsa.
    pub fn function_input(&self, declaration: Declaration) -> Option<FunctionInput> {
        self.instance_input(Instance::of(self, declaration))
    }

    pub fn instance_input(&self, instance: Instance) -> Option<FunctionInput> {
        check::function_input_build(self, instance)
    }

    /// One error, N0045, per `@c_import` the program calls that gives a C function another signature than the first
    /// called one does, for a target whose objects type each import, each with its files, which its spans index.
    pub fn c_imports_check(&self) -> Vec<(Diagnostic, Vec<SourceFile>)> {
        let _span = harness::probe!("c_imports_check", self.files().len() as u64);
        let clashing = check::c_imports_clashing(self, &self.instances_read());
        clashing
            .into_iter()
            .map(|(first, second)| {
                let mut files = vec![second.file(self)];
                let mut span = |declaration: Declaration| {
                    let file = declaration.file(self);
                    let index = files.iter().position(|held| *held == file).unwrap_or_else(|| {
                        files.push(file);
                        files.len() - 1
                    });
                    let start = self.declaration_start(declaration).unwrap_or(0);
                    let length = self.declaration_syntax(declaration).map_or(0, |syntax| syntax.source.len() as u32);
                    Span::new(FileId(index as u32), start, start + length)
                };
                let message = format!(
                    "the C function `{}` is called by two signatures, and an import of this target has one",
                    self.function_symbol(second)
                );
                let diagnostic = Diagnostic::error(Code::ImportSignatures, message)
                    .with_primary(span(second), "declared here with another signature")
                    .with_secondary(span(first), "declared here first")
                    .with_help("declare the function once, with the signature C gives it, and call that declaration");
                (diagnostic, files)
            })
            .collect()
    }

    /// The declaration's diagnostics from its signature and its body, moved from its copy into its file.
    pub fn declaration_diagnostics(&self, declaration: Declaration) -> Vec<Diagnostic> {
        let signature = self.declaration_signature(declaration);
        let body = self.body_check(declaration);
        self.diagnostics_move(declaration, signature.diagnostics.iter().chain(&body.diagnostics))
    }

    /// The error of an import declaration's path literal that does not decode, R-106, a pattern's import among them.
    pub fn import_error(&self, declaration: Declaration) -> Option<Diagnostic> {
        let error = check::import_literal_error(self, declaration)?;
        Some(self.diagnostic_moved(&error, self.declaration_start(declaration)?))
    }

    /// Diagnostics positioned in a declaration's copy, moved into its file.
    fn diagnostics_move<'moved>(
        &self,
        declaration: Declaration,
        diagnostics: impl Iterator<Item = &'moved Diagnostic>,
    ) -> Vec<Diagnostic> {
        let Some(start) = self.declaration_start(declaration) else { return Vec::new() };
        diagnostics.map(|found| self.diagnostic_moved(found, start)).collect()
    }

    /// The errors of a file's lowered functions, a generic one's in its instances: each whose stack slots pass
    /// `layout::FRAME_BYTES_MAX`, R-330.
    pub fn file_code_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();
        let instances = self.program_instances();
        for declaration in self.functions_reached(file, |placed| !placed.is_bodiless) {
            let of_declaration =
                instances.iter().map(|&(_, instance)| instance).filter(|given| given.declaration(self) == declaration);
            let frame_bytes = [Instance::of(self, declaration)]
                .into_iter()
                .chain(of_declaration)
                .filter_map(|instance| self.asked(|database| function_code(database, instance)))
                .map(|code| code.frame_bytes)
                .max();
            let Some(frame_bytes) = frame_bytes.filter(|&bytes| bytes > FRAME_BYTES_MAX) else { continue };
            let error = check::frame_diagnostic(self, declaration, frame_bytes);
            diagnostics.extend(self.diagnostics_move(declaration, error.iter()));
        }
        diagnostics
    }

    /// The declarations of a file that `wanted` takes, of an outlined file the functions the program reaches.
    fn functions_reached(&self, file: SourceFile, wanted: impl Fn(&PlacedDeclaration) -> bool) -> Vec<Declaration> {
        if !is_outlined(self, file) {
            let declared = self.declarations_placed(file).into_iter().filter(wanted);
            return declared.map(|placed| placed.declaration).collect();
        }
        let instances = self.instances_found();
        let mut reached: Vec<Declaration> = Vec::new();
        for declaration in instances.iter().map(|&(_, instance)| instance.declaration(self)) {
            if declaration.file(self) == file && !reached.contains(&declaration) {
                reached.push(declaration);
            }
        }
        reached
    }

    /// The diagnostics of the instances the program reaches of the file's generic functions, each once however many
    /// instances give it. A mistake in a `std` instance is the compiler's own: its `requires` let the call in.
    fn instance_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        let is_generic = |&declaration: &Declaration| {
            let signature = self.part_ask(|| self.declaration_signature(declaration));
            signature.is_some_and(|signature| signature.function().is_some() && !signature.parameters.is_empty())
        };
        if check::file_is_std(self, file) || !self.declarations(file).iter().any(is_generic) {
            return Vec::new();
        }
        let mut diagnostics: Vec<Diagnostic> = Vec::new();
        for &(_, instance) in self.instances_found().iter() {
            let declaration = instance.declaration(self);
            if declaration.file(self) != file {
                continue;
            }
            let Some(body) = self.part_ask(|| self.instance_check(instance)) else { continue };
            for diagnostic in self.diagnostics_move(declaration, body.diagnostics.iter()) {
                let known = diagnostics.iter().any(|known| {
                    known.code == diagnostic.code
                        && known.primary().map(|label| label.span) == diagnostic.primary().map(|label| label.span)
                });
                if !known {
                    diagnostics.push(diagnostic);
                }
            }
        }
        diagnostics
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

    /// The checker's diagnostics of a file, in position order, R-142: a declaration with a syntax error gives none for
    /// the part it stands in, whose one report is the file's own, and every other declaration gives its own. Of an
    /// outlined file those of what the program reads of it.
    pub fn file_check_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        match self.file_check(file) {
            (diagnostics, None) => diagnostics,
            (_, Some(NotSupported(phase))) => harness::not_supported(phase),
        }
    }

    /// `file_check_diagnostics` past the forms a later phase brings: a signature or body holding one gives no
    /// diagnostics, every other one gives its own, and the first form met comes beside them. A form that the check of
    /// another file met first gives this one an echo alone, `panic_is_echo`, and is then read from a database of the
    /// same files that nothing else asked. An outlined file, whose check reads what the whole program does, answers with
    /// the program's.
    pub fn file_check(&self, file: SourceFile) -> (Vec<Diagnostic>, Option<NotSupported>) {
        let (diagnostics, form) = self.file_check_echoing(file);
        if is_outlined(self, file) {
            return (diagnostics, self.form_unnamed().or(form.flatten()));
        }
        let form = form.unwrap_or_else(|| {
            let rebuilt = self.rebuilt();
            let form = rebuilt.file(file.path(self)).and_then(|file| rebuilt.file_check_echoing(file).1);
            form.unwrap_or_else(|| rebuilt.form_dropped().flatten())
        });
        (diagnostics, form)
    }

    /// `file_check` as this database answers it, the form `None` where every one met is an echo.
    fn file_check_echoing(&self, file: SourceFile) -> (Vec<Diagnostic>, Option<Option<NotSupported>>) {
        let mut unsupported = None;
        let mut is_echoed = false;
        let Ok(diagnostics) = self.file_check_by(file, &mut |_, step| match supported(|| step(self)) {
            Ok(found) => Ok::<_, Infallible>(Some(found)),
            Err(form) => {
                is_echoed |= form.is_none();
                unsupported = unsupported.or(form);
                Ok(None)
            }
        });
        let form = if is_echoed && unsupported.is_none() { None } else { Some(unsupported) };
        (diagnostics, form)
    }

    /// The first form of a later phase that the program reaches, one for all who have only an echo of it, read from a
    /// database of the same files that nothing else asked, so that the order of the checks chooses none.
    fn form_echoed(&self) -> Option<NotSupported> {
        let find = || {
            let rebuilt = self.rebuilt();
            rebuilt.names_find();
            let of_names = rebuilt.form_dropped().flatten();
            let of_a_file = || rebuilt.files().iter().find_map(|&file| rebuilt.file_check_echoing(file).1.flatten());
            of_names.or_else(of_a_file).or_else(|| rebuilt.form_dropped().flatten())
        };
        *self.outlined_held(|reads| &mut reads.form_echoed, find)
    }

    /// The form that refuses the program where a part of its check passed over one, `None` where none did or an edit took
    /// the last use of the name that holds it, which the names found keep.
    fn form_unnamed(&self) -> Option<NotSupported> {
        self.form_dropped().and_then(|_| self.form_echoed())
    }

    /// The first form that `part_ask` passed over in this revision, `Some(None)` where an echo came first.
    fn form_dropped(&self) -> Option<Option<NotSupported>> {
        let revision = salsa::plumbing::current_revision(self);
        let outlined = self.outlined.lock().unwrap_or_else(PoisonError::into_inner);
        let (_, reads) = outlined.as_ref().filter(|(held, _)| *held == revision)?;
        reads.form_dropped.as_deref().copied()
    }

    /// `file_check` in steps, for a caller that goes on past one that fails: `run` gets the byte a step's failure
    /// belongs to and the step, and answers what it found, `None` when it failed, or why to stop.
    pub fn file_check_by<Stop>(&self, file: SourceFile, run: CheckRun<'_, Stop>) -> Result<Vec<Diagnostic>, Stop> {
        let mut outline = None;
        let mut declarations: Vec<PlacedDeclaration> = Vec::new();
        run(0, &mut |database| {
            outline = file_outline(database, file);
            if outline.is_none() {
                declarations = database.declarations_placed(file);
            }
            StepFound::default()
        })?;
        let mut diagnostics: Vec<Diagnostic> = Vec::new();
        let mut step_run = |at: u32, step: &mut dyn FnMut(&Self) -> StepFound| {
            diagnostics.extend(run(at, step)?.unwrap_or_default().diagnostics);
            Ok(())
        };
        if let Some(outline) = &outline {
            step_run(0, &mut |database| database.outline_diagnostics(file, outline).into_iter().collect())?;
            let mut instances: Vec<Instance> = Vec::new();
            step_run(0, &mut |database| {
                instances = database.outlined_functions(file);
                StepFound::default()
            })?;
            for instance in instances {
                step_run(0, &mut |database| {
                    let body = database.instance_check(instance);
                    let found = database.diagnostics_move(instance.declaration(database), body.diagnostics.iter());
                    StepFound { diagnostics: found, waits_for: body.waits_for }
                })?;
            }
        }
        for &PlacedDeclaration { declaration, start, is_bodiless, .. } in &declarations {
            step_run(start, &mut |database| {
                let signature = database.declaration_signature(declaration);
                signature.diagnostics.iter().map(|found| database.diagnostic_moved(found, start)).collect()
            })?;
            if is_bodiless {
                continue;
            }
            step_run(start, &mut |database| {
                let body = database.body_check(declaration);
                let found = body.diagnostics.iter().map(|found| database.diagnostic_moved(found, start)).collect();
                StepFound { diagnostics: found, waits_for: body.waits_for }
            })?;
        }
        if outline.is_none() {
            step_run(0, &mut |database| {
                let found = database.asked(|database| scope_diagnostics(database, file));
                found.iter().map(|found| database.diagnostic_moved(found, 0)).collect()
            })?;
            step_run(0, &mut |database| database.instance_diagnostics(file).into_iter().collect())?;
        }
        // It reads the signatures of every function of the name, so its failure is the file's and not the declaration's.
        for &PlacedDeclaration { declaration, .. } in &declarations {
            step_run(0, &mut |database| database.duplicate_diagnostic(declaration).into_iter().collect())?;
        }
        step_run(0, &mut |database| database.file_fold_diagnostics(file).into_iter().collect())?;
        step_run(0, &mut |database| check::directory_diagnostics(database, file).into_iter().collect())?;
        step_run(0, &mut |database| check::scope_path_diagnostics(database, file).into_iter().collect())?;
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        // Each name a scope pattern binds reads the statement's own parts, and the chains of a function in a body stand in
        // its own copy and in that of the function around it: one mistake is one error, R-142.
        let mut distinct: Vec<Diagnostic> = Vec::with_capacity(diagnostics.len());
        for diagnostic in diagnostics {
            let start = diagnostic.primary().map(|label| label.span.start);
            let mut beside =
                distinct.iter().rev().take_while(|other| other.primary().map(|label| label.span.start) == start);
            if !beside.any(|other| *other == diagnostic) {
                distinct.push(diagnostic);
            }
        }
        Ok(distinct)
    }

    /// The file's declarations in source order, each followed by the constants of its body.
    pub fn declarations(&self, file: SourceFile) -> Vec<Declaration> {
        declarations(self, file)
    }

    /// `declarations`, each with where its copy starts in the file.
    pub fn declarations_placed(&self, file: SourceFile) -> Vec<PlacedDeclaration> {
        declarations_placed(self, file)
    }

    /// The error of a declaration that duplicates one above it, R-186, at the later name and naming the earlier. It is
    /// the file's, not the declaration's, whose own result says nothing of its neighbours.
    pub fn duplicate_diagnostic(&self, declaration: Declaration) -> Option<Diagnostic> {
        let earlier = check::function_duplicated(self, declaration)?;
        let own = check::declaration_name_span(self, declaration)?;
        let own = Span::new(FileId(0), own.start, own.end);
        let message = if is_macro(self, declaration) || is_macro(self, earlier) {
            "a macro is never overloaded, since what it returns is known only once it expands"
        } else {
            "a second function of one name in one scope, whose parameter and result types tell no use of it from the \
             first"
        };
        let diagnostic = Diagnostic::error(Code::NameTaken, message.to_owned());
        let diagnostic = diagnostic
            .with_primary(own, "again here")
            .with_secondary(check::declaration_name_span(self, earlier)?, "first here");
        Some(self.diagnostic_moved(&diagnostic, self.declaration_start(declaration)?))
    }

    /// Where the declaration's copy starts in its file.
    pub fn declaration_start(&self, declaration: Declaration) -> Option<u32> {
        match declaration.owner(self) {
            Some(owner) => {
                let start = body_summary(self, owner).names.declared(declaration)?.start;
                Some(self.declaration_start(owner)? + start)
            }
            None => {
                let file = declaration.file(self);
                match file_outline(self, file) {
                    Some(outline) => outline
                        .find(declaration.signature(self) as u64, declaration.ordinal(self))
                        .map(|entry| entry.span[0]),
                    None => self.file_summary(file).declared(declaration).map(|entry| entry.start),
                }
            }
        }
    }

    /// The scope path of a file, R-025.
    pub fn scope_path(&self, file: SourceFile) -> String {
        check::scope_path(self, file)
    }

    /// The function's stable symbol, R-025.
    pub fn instance_symbol(&self, instance: Instance) -> String {
        check::instance_symbol(self, instance)
    }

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

    /// The directories the program reads as scopes, sorted by path, R-021.
    pub fn directories(&self) -> &[SourceDirectory] {
        Program::get(self).directories(self)
    }

    /// Each directory whose scope the program names, in path order, with the names that scope holds, R-021.
    pub fn directory_names(&self) -> Vec<(PathBuf, Vec<String>)> {
        let names = |directory: &SourceDirectory| {
            let table = self.asked(|database| directory_scopes(database, *directory));
            table.entries.iter().map(|entry| table.name_of(entry).to_owned()).collect()
        };
        self.directories().iter().map(|directory| (directory.path(self).clone(), names(directory))).collect()
    }

    /// Sets the program to what the loader reached: `files`, those of the program its imports lead to, and the
    /// directories it listed, each with the paths its listing gave. What is as it was writes nothing, so a query that
    /// reads a directory executes again only when what that one holds changed.
    pub fn program_set(&mut self, mut files: Vec<SourceFile>, listed: BTreeMap<PathBuf, Vec<PathBuf>>) {
        files.sort_by(|left, right| left.path(self).cmp(right.path(self)));
        if files != self.files() {
            let mut left = self.files().to_vec();
            left.retain(|file| !files.contains(file));
            for file in left {
                let path = file.path(self).clone();
                Arc::make_mut(&mut self.files_left).insert(path, file);
            }
            Program::get(self).set_files(self).with_durability(Durability::HIGH).to(files);
            self.precedence_trim();
        }
        let known: BTreeMap<PathBuf, SourceDirectory> =
            self.directories().iter().map(|&directory| (directory.path(self).clone(), directory)).collect();
        let directories: BTreeMap<&PathBuf, SourceDirectory> = listed
            .keys()
            .map(|path| {
                let added =
                    || SourceDirectory::builder(path.clone(), Vec::new()).durability(Durability::HIGH).new(self);
                (path, known.get(path).copied().unwrap_or_else(added))
            })
            .collect();
        for (path, held) in &listed {
            let target = |path: &PathBuf| {
                let directory = directories.get(path).copied().map(ScopeTarget::Directory);
                directory.or_else(|| self.file(path).map(ScopeTarget::File))
            };
            let held: Vec<ScopeTarget> = held.iter().filter_map(target).collect();
            let directory = directories[path];
            if *directory.held(self) != held {
                directory.set_held(self).with_durability(Durability::HIGH).to(held);
            }
        }
        let directories: Vec<SourceDirectory> = directories.into_values().collect();
        if directories != self.directories() {
            Program::get(self).set_directories(self).with_durability(Durability::HIGH).to(directories);
        }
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

    /// Whether the program reads the file declaration by declaration, as it uses them.
    pub fn is_outlined(&self, file: SourceFile) -> bool {
        is_outlined(self, file)
    }

    /// The file's stated name and its imports, without its declarations, read off its outline or its summary.
    pub fn file_head(&self, file: SourceFile) -> FileHead {
        file_head(self, file)
    }

    /// The outline of a file of `std/` that is not read whole.
    pub fn file_outline(&self, file: SourceFile) -> Option<Arc<Outline>> {
        self.asked(|database| file_outline(database, file))
    }

    /// The file's whole summary, read from its tree though the file may have an outline.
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

    /// Runs `read` over this handle, giving why its queries stopped when they unwound instead of answering, so a
    /// caller outside this file needs no salsa. A panic that is no stop goes on unwinding.
    pub fn read_catch<Answer>(&self, read: impl FnOnce(&Self) -> Answer) -> Result<Answer, ReadStop> {
        salsa::Cancelled::catch(std::panic::AssertUnwindSafe(|| read(self))).map_err(|cancelled| match cancelled {
            salsa::Cancelled::Local => ReadStop::Cancelled,
            salsa::Cancelled::PropagatedPanic => ReadStop::Crashed,
            _ => ReadStop::Edited,
        })
    }

    /// What stops this handle's queries from another thread, and no other handle's.
    pub fn read_token(&self) -> ReadToken {
        ReadToken(salsa::Database::cancellation_token(self))
    }

    /// Begins a revision without a change, so a query that panicked in this one, `panic_is_echo`, runs again and names its
    /// cause; it stops every other handle's queries as a write does. The memos of what stands are verified and kept.
    pub fn revision_begin(&mut self) {
        salsa::Database::synthetic_write(self, Durability::LOW);
    }

    /// Stops every other handle's queries and waits until those handles are dropped, as a write does.
    pub fn readers_cancel(&mut self) {
        salsa::Database::trigger_cancellation(self);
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
    /// one writes nothing. A text's durability is high for the toolchain's `std/`, medium for `vendor/` and low for
    /// the project, every path's and the file set's high, so a query over `std` alone verifies in O(1) after a
    /// project edit.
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
                if let Some(file) = Arc::make_mut(&mut self.files_left).remove(path) {
                    if *file.text(self) != text {
                        file.set_text(self).with_durability(durability).to(text);
                    }
                    return file;
                }
                SourceFile::builder(path.clone(), text)
                    .path_durability(Durability::HIGH)
                    .text_durability(durability)
                    .new(self)
            })
            .collect();
        if !added.is_empty() {
            let mut files = self.files().to_vec();
            files.extend_from_slice(&added);
            files.sort_by(|left, right| left.path(self).cmp(right.path(self)));
            Program::get(self).set_files(self).with_durability(Durability::HIGH).to(files);
        }
        let written: Vec<SourceFile> = changed_files.iter().map(|&(file, ..)| file).collect();
        self.precedence_refresh(&written);
        let mut changed = Vec::new();
        for (file, _, before) in changed_files {
            changed.extend(declarations_changed(self, before, self.declarations_with_syntax(file)));
        }
        Edit { added, changed }
    }

    /// Holds what each file declares of precedence as an input from here on, for a program that will be edited: called
    /// between each load and the check after it, since a file not held yet is read here, from the copies the load's jobs
    /// made and no tree. A program that is checked once and never edited needs none of it.
    pub fn precedence_hold(&mut self) {
        let _span = harness::probe!("precedence_hold");
        let files = self.files().to_vec();
        if PrecedenceHeld::get(self).held(self).as_ref().is_some_and(|held| held.files == files) {
            return;
        }
        let declared = program_precedence(self);
        let held = HeldPrecedence { files, declared };
        PrecedenceHeld::get(self).set_held(self).with_durability(Durability::HIGH).to(Some(held));
    }

    /// Brings the held entries of `written`, files whose texts an edit wrote, to what they declare now: writes nothing
    /// unless one declares other groups or operators. A file the entries do not hold yet stays out until the next hold.
    fn precedence_refresh(&mut self, written: &[SourceFile]) {
        let Some(held) = PrecedenceHeld::get(self).held(self) else { return };
        let mut now = held.clone();
        for &file in written {
            let path = file.path(self);
            if let Ok(at) = held.files.binary_search_by(|known| known.path(self).cmp(path)) {
                now.declared[at] = file_precedence(self, file);
            }
        }
        if now != *held {
            PrecedenceHeld::get(self).set_held(self).with_durability(Durability::HIGH).to(Some(now));
        }
    }

    /// Takes the held entries of the files that left the program. A file that comes back with another text would find
    /// its old one.
    fn precedence_trim(&mut self) {
        let Some(held) = PrecedenceHeld::get(self).held(self) else { return };
        let stands = |file: SourceFile| self.file(file.path(self)) == Some(file);
        let entries = held.files.iter().zip(&held.declared).filter(|&(&file, _)| stands(file));
        let (files, declared): (Vec<SourceFile>, Vec<Arc<FilePrecedence>>) =
            entries.map(|(&file, declared)| (file, declared.clone())).unzip();
        if files.len() < held.files.len() {
            let trimmed = HeldPrecedence { files, declared };
            PrecedenceHeld::get(self).set_held(self).with_durability(Durability::HIGH).to(Some(trimmed));
        }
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
    /// Another name of what a name finds, without a type of its own: `const area := geometry.area;`, or a name of a
    /// scope pattern, `const .{ area } := geometry;`, R-021.
    Alias,
}

impl DeclarationKind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Constant => "constant",
            Self::Function => "function",
            Self::Type => "type",
            Self::Import => "import",
            Self::Alias => "alias",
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
    names: Vec<u8>,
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
    /// Whether it is a function whose body declares constants, which `body_summary` then holds, and holds no syntax
    /// error, which skips the body with them.
    pub has_constants: bool,
    /// Whether an operator chain stands in it, which `expression_fold` folds.
    pub has_chains: bool,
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
    pub text: String,
}

impl DeclarationTable {
    fn new(summary: &FileSummary) -> Self {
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
        names
    }

    fn order_set(&mut self, order: Vec<u32>) {
        self.prefixes = order.iter().map(|&index| name_prefix(self.name_of(index))).collect();
        self.order = order;
        let is_member = |position: &u32| self.name_of(self.order[*position as usize]).contains('.');
        let mut members: Vec<u32> = (0..self.order.len() as u32).filter(is_member).collect();
        let key = |position: u32| (self.member_of(position), self.order[position as usize]);
        members.sort_by(|&left, &right| key(left).cmp(&key(right)));
        self.members = members;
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

    /// The entry at a position of `order`.
    pub fn ordered(&self, position: usize) -> &NameEntry {
        &self.entries[self.order[position] as usize]
    }
}

/// The parent of a body's outermost block.
pub const BLOCK_NONE: u32 = u32::MAX;

/// A block of a function's body that declares constants, by its node in the function's copy, and the nearest such block
/// around it, `BLOCK_NONE` without one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ConstantBlock {
    pub node: NodeIndex,
    pub parent: u32,
}

/// The constants of a function's body, those of a function inside it left to its own summary: a summary whose nodes and
/// positions are the function's copy's, and the block each stands in.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct BodySummary {
    pub names: FileSummary,
    /// The index in `blocks` of each entry's block.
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
    fn new(summary: &BodySummary) -> Self {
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
    pub declarations: Vec<Declaration>,
    /// One per declaration, in the same order.
    pub entries: Vec<DeclarationEntry>,
    /// The entries' indices sorted by stable key, name, signature and ordinal, for `find`.
    pub order: Vec<u32>,
    /// The entries' indices sorted by `declaration_index`, for `declared` alone: the order differs between runs, so
    /// nothing else reads it.
    by_declaration: Vec<u32>,
    pub imports: Vec<Import>,
    pub text: String,
    pub diagnostics: Arc<Vec<Diagnostic>>,
    pub names_lost: Arc<NamesLost>,
}

impl FileSummary {
    /// Each declaration and whether its body declares constants.
    pub fn declared_constants(&self) -> impl Iterator<Item = (Declaration, bool)> {
        self.declarations.iter().zip(&self.entries).map(|(&declaration, entry)| (declaration, entry.has_constants))
    }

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
    fn declarations_intern(&mut self, db: &dyn salsa::Database, file: SourceFile, owner: Option<Declaration>) {
        let names = Names::get(db).interner(db);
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
    fn declared(&self, declaration: Declaration) -> Option<&DeclarationEntry> {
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
    let constants = (entry.has_constants && is_as_held).then(|| Arc::new(constants));
    Some(EditedDeclaration { declaration, start: entry.start, syntax, constants })
}

/// The summary of a text the database does not hold, its declarations not interned.
pub(crate) fn text_summary(path: &Path, text: Vec<u8>) -> FileSummary {
    let text = SourceText::read(text);
    summary_build(&tree_of(path, &text), text.bytes(), false)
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

/// A name a scope pattern binds and the names from the pattern's scope down to what it binds, R-021.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct PatternBinding {
    pub name: NodeIndex,
    pub path: Vec<NodeIndex>,
}

const _: () = assert!(size_of::<PatternBinding>() == 32);

/// The names `.{ area, volume as size, solid = .{ cube } }` binds, in source order; `None` for any other pattern.
pub(crate) fn pattern_bindings(tree: &SyntaxTree, source: &[u8], pattern: NodeIndex) -> Option<Vec<PatternBinding>> {
    let mut bindings = Vec::new();
    // The items not yet read, the next one last, each with the names above it.
    let mut open: Vec<(NodeIndex, Vec<NodeIndex>)> = Vec::new();
    let items_open = |open: &mut Vec<(NodeIndex, Vec<NodeIndex>)>, literal: NodeIndex, above: &[NodeIndex]| {
        if tree.kind(literal) != NodeKind::Literal || tree.slot(literal, 0).is_some() {
            return None;
        }
        let items: Vec<NodeIndex> = tree.children(tree.slot(literal, 1)?).collect();
        open.extend(items.into_iter().rev().map(|item| (item, above.to_vec())));
        Some(())
    };
    items_open(&mut open, pattern, &[])?;
    while let Some((item, mut path)) = open.pop() {
        let parts: Vec<NodeIndex> = match tree.kind(item) {
            NodeKind::Identifier => vec![item, item],
            NodeKind::Rename | NodeKind::Chain => tree.children(item).collect(),
            _ => return None,
        };
        let (key, bound) = match *parts.as_slice() {
            [key, bound] => (key, bound),
            [key, assign, bound] if tree.tokens.text(tree.main_token(assign), source) == b"=" => (key, bound),
            _ => return None,
        };
        if tree.kind(key) != NodeKind::Identifier {
            return None;
        }
        path.push(key);
        match tree.kind(bound) {
            NodeKind::Identifier => bindings.push(PatternBinding { name: bound, path }),
            _ => items_open(&mut open, bound, &path)?,
        }
    }
    (!bindings.is_empty()).then_some(bindings)
}

/// The names of `name` or `scope.inner.name`, parentheses around it unwrapped, each by its token; `None` for any other
/// expression.
pub(crate) fn path_tokens(tree: &SyntaxTree, node: NodeIndex) -> Option<Vec<TokenIndex>> {
    let mut names = Vec::new();
    let mut at = node;
    while let (NodeKind::Paren, Some(inner)) = (tree.kind(at), tree.slot(at, 0)) {
        at = inner;
    }
    while tree.kind(at) == NodeKind::Member {
        names.push(tree.last_token(at));
        at = tree.slot(at, 0)?;
    }
    if tree.kind(at) != NodeKind::Identifier {
        return None;
    }
    names.push(tree.main_token(at));
    names.reverse();
    names.iter().all(|&name| tree.tokens.kind(name) == TokenKind::Identifier).then_some(names)
}

/// A name a declaration gives another and the path it names, as `NameEntry::target` writes it.
struct AliasName {
    name: NodeIndex,
    target: String,
}

const _: () = assert!(size_of::<AliasName>() == 32);

/// The aliases a declaration states: its one name over a path, or every name of its scope pattern over a path or an
/// import, R-021; none for a declaration with a type or a value of its own.
fn aliases_of(tree: &SyntaxTree, source: &[u8], declaration: NodeIndex) -> Vec<AliasName> {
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
    let import = || {
        let path = tree.slot(value, 0).filter(|_| tree.kind(value) == NodeKind::ScopeImport)?;
        // One that does not decode names no scope, and its error is the declaration's.
        let decoded = || lang::string_text(tree.tokens.text(tree.main_token(path), source)).unwrap_or_default();
        tree.slot(value, 1).is_none().then(|| format!("\"{}\"", decoded()))
    };
    let Some(base) = path.or_else(import) else { return Vec::new() };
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

/// How a declaration's uses may expand, by its name and the result it writes.
fn declaration_expands(tree: &SyntaxTree, source: &[u8], declaration: NodeIndex) -> Expands {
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

/// The xxh3-128 of a function's significant tokens, kinds and texts, its body's left out, so neither whitespace,
/// comments, positions nor a body edit change it.
fn signature_hash(tree: &SyntaxTree, source: &[u8], statement: NodeIndex, body: Option<NodeIndex>) -> u128 {
    let skipped = body.map_or(0..0, |body| tree.main_token(body).0..tree.last_token(body).0 + 1);
    // One run of bytes hashed at once, which costs a fraction of a hasher fed three pieces for each token.
    let text_bytes = tree.byte_range(statement).len() - body.map_or(0, |body| tree.byte_range(body).len());
    let token_count = (tree.last_token(statement).0 + 1 - tree.main_token(statement).0) as usize - skipped.len();
    let mut significant: Vec<u8> = Vec::with_capacity(text_bytes + 5 * token_count);
    for index in tree.main_token(statement).0..=tree.last_token(statement).0 {
        let kind = tree.tokens.kind(TokenIndex(index));
        if skipped.contains(&index) || kind.is_trivia() {
            continue;
        }
        let text = tree.tokens.text(TokenIndex(index), source);
        significant.push(kind as u8);
        significant.extend_from_slice(&(text.len() as u32).to_le_bytes());
        significant.extend_from_slice(text);
    }
    xxhash_rust::xxh3::xxh3_128(&significant)
}

fn text_push(text: &mut String, pushed: &str) -> [u32; 2] {
    let start = text.len() as u32;
    text.push_str(pushed);
    [start, text.len() as u32]
}

/// How many declarations of each name and signature a summary holds so far. The names are borrowed from the source
/// when it is valid UTF-8, so no declaration allocates its name here.
type Ordinals<'source> = BTreeMap<(Cow<'source, str>, u128), u32>;

/// Tokens of a tree, in order, that a declaration's entry asks for: where its syntax errors stand, `fault_tokens`, and
/// where its operator chains begin, `chain_tokens`.
struct TokensFound {
    faults: Vec<u32>,
    chains: Vec<u32>,
}

/// Adds the declaration `statement` holds to a summary, or each name its scope pattern binds, in source order;
/// `by_name` is for a file of `std/`, whose declarations' key is their name's.
fn entry_push<'source>(
    summary: &mut FileSummary,
    ordinals: &mut Ordinals<'source>,
    tree: &SyntaxTree,
    source: &'source [u8],
    found: &TokensFound,
    statement: NodeIndex,
    by_name: bool,
) {
    let Some(declaration) = declaration_node(tree, statement) else { return };
    let public = tree.tokens.kind(tree.main_token(declaration)) == TokenKind::Pub;
    let start = tree.byte_range(statement).start;
    let (kind, body) = declaration_shape(tree, declaration);
    let is_bodiless = kind == DeclarationKind::Function && tree.slot(declaration, 2).is_none();
    let (first, last) = (tree.main_token(statement).0, tree.last_token(statement).0);
    let fault = fault_within(&found.faults, first, last, body_tokens(tree, body));
    let chains = &found.chains;
    let has_chains = chains.get(chains.partition_point(|&chain| chain < first)).is_some_and(|&chain| chain <= last);
    let name_of = |name: NodeIndex| String::from_utf8_lossy(tree.tokens.text(tree.main_token(name), source));
    let expands = declaration_expands(tree, source, declaration);
    let mut push =
        |name_text: Cow<'source, str>, (target, binding): (&str, u32), kind, signature: u128, has_constants| {
            let written = match tree.slot(declaration, 0).filter(|_| by_name && name_text.is_empty()) {
                Some(name) => source.get(tree.byte_range(name).start as usize..tree.byte_range(name).end as usize),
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
                has_constants,
                has_chains,
                fault,
                expands,
            });
            *ordinal += 1;
        };
    let aliases = aliases_of(tree, source, declaration);
    for (binding, alias) in aliases.iter().enumerate() {
        push(name_of(alias.name), (&alias.target, binding as u32), DeclarationKind::Alias, 0, false);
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
    let signature = if kind == DeclarationKind::Function { signature_hash(tree, source, statement, body) } else { 0 };
    let has_constants = fault == SyntaxFault::None && body.is_some_and(|body| constants_within(tree, body));
    push(name.unwrap_or_default(), ("", 0), kind, signature, has_constants);
}

/// Whether a `const` stands among a node's tokens.
pub(crate) fn constants_within(tree: &SyntaxTree, node: NodeIndex) -> bool {
    let (first, last) = (tree.main_token(node).0 as usize, tree.last_token(node).0 as usize);
    tree.tokens.kinds.get(first..=last).is_some_and(|kinds| kinds.contains(&TokenKind::Const))
}

/// The constants of a function's body from the function's copy, their declarations not yet interned. A function written
/// inside the body keeps its own.
fn body_summary_build(syntax: &DeclarationSyntax) -> BodySummary {
    let (tree, source) = (&syntax.tree, syntax.source.as_slice());
    let mut summary = BodySummary::default();
    let body = declaration_node(tree, SyntaxTree::ROOT).and_then(|declaration| declaration_shape(tree, declaration).1);
    let mut constants: Vec<(NodeIndex, u32)> = Vec::new();
    let mut stack: Vec<(NodeIndex, u32)> = body.map(|body| (body, BLOCK_NONE)).into_iter().collect();
    while let Some((node, around)) = stack.pop() {
        if tree.kind(node) == NodeKind::Function || !constants_within(tree, node) {
            continue;
        }
        let mut block = around;
        if tree.kind(node) == NodeKind::Block {
            let declares = |statement: NodeIndex| {
                declaration_node(tree, statement)
                    .is_some_and(|declaration| tree.tokens.kind(tree.main_token(declaration)) != TokenKind::Let)
            };
            let declared = constants.len();
            let next = summary.blocks.len() as u32;
            constants.extend(tree.children(node).filter(|&child| declares(child)).map(|child| (child, next)));
            if constants.len() > declared {
                summary.blocks.push(ConstantBlock { node, parent: around });
                block = next;
            }
        }
        let children = stack.len();
        stack.extend(tree.children(node).map(|child| (child, block)));
        // The first child is the next one read.
        stack[children..].reverse();
    }
    constants.sort_unstable_by_key(|&(node, _)| tree.main_token(node).0);
    let mut ordinals = Ordinals::new();
    // A body is read only when it holds no syntax error.
    let found = TokensFound { faults: Vec::new(), chains: chain_tokens(tree) };
    let mut uses: Vec<([u32; 2], TokenIndex, bool)> = Vec::new();
    for (node, block) in constants {
        let first = summary.names.entries.len() as u32;
        entry_push(&mut summary.names, &mut ordinals, tree, source, &found, node, false);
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
    uses.retain(|&(_, name, _)| Scalar::from_name(text(name)).is_none());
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
struct BodyLocal {
    name: TokenIndex,
    seen: [u32; 2],
}
const _: () = assert!(size_of::<BodyLocal>() == 12);

/// The locals of a function, those of a function inside it left out: its parameters, seen in the whole of it, each
/// `let`, seen after it to the end of its block, and the names of a pattern, seen to the end of its `case` or form.
fn body_locals(tree: &SyntaxTree, function: NodeIndex) -> Vec<BodyLocal> {
    let past = |node: NodeIndex| tree.last_token(node).0 + 1;
    let mut locals = Vec::new();
    for parameter in tree.slot(function, 1).into_iter().flat_map(|list| tree.children(list)) {
        let name = tree.slot(parameter, 0).filter(|_| tree.kind(parameter) == NodeKind::Parameter);
        let seen = [tree.main_token(function).0, past(function)];
        locals.extend(name.map(|name| BodyLocal { name: tree.main_token(name), seen }));
    }
    let mut stack: Vec<(NodeIndex, u32)> = tree.slot(function, 5).map(|body| (body, past(body))).into_iter().collect();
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

/// The names a pattern may bind: its own, or that of a variant's payload, `.some(value)`.
fn pattern_locals(tree: &SyntaxTree, pattern: NodeIndex) -> Vec<TokenIndex> {
    let names: Vec<NodeIndex> = match tree.kind(pattern) {
        NodeKind::Identifier => vec![pattern],
        NodeKind::Call => tree.slot(pattern, 1).into_iter().flat_map(|payload| tree.children(payload)).collect(),
        _ => Vec::new(),
    };
    names
        .into_iter()
        .filter(|&name| tree.kind(name) == NodeKind::Identifier)
        .map(|name| tree.main_token(name))
        .collect()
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
fn chain_tokens(tree: &SyntaxTree) -> Vec<u32> {
    let chains = tree.kinds.iter().zip(&tree.main_token).filter(|&(&kind, _)| kind == NodeKind::Chain);
    let mut tokens: Vec<u32> = chains.map(|(_, &token)| token).collect();
    if tokens.is_empty() {
        return tokens;
    }
    let clauses = RequiresClauses::of(tree);
    tokens.retain(|&token| !clauses.contain(TokenIndex(token)));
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
    // The last tokens of the top level statements that ended whole, a declaration at its `;` alone, a scope
    // line at its marks too.
    let whole: Vec<u32> = tree
        .children(SyntaxTree::ROOT)
        .filter(|&statement| match tree.tokens.kind(tree.last_token(statement)) {
            TokenKind::Semicolon => true,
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
        let pattern = name.filter(|&name| matches!(tree.kind(name), NodeKind::Literal | NodeKind::Tuple));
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
                Some(NodeKind::Identifier | NodeKind::Literal) => {}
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

/// The summary of a file's tree, its declarations not yet interned; `by_name` for a file of `std/`.
fn summary_build(tree: &SyntaxTree, source: &[u8], by_name: bool) -> FileSummary {
    let mut summary = FileSummary::default();
    let mut ordinals = Ordinals::new();
    let found = TokensFound { faults: fault_tokens(tree), chains: chain_tokens(tree) };
    for statement in tree.children(SyntaxTree::ROOT) {
        if tree.kind(statement) == NodeKind::ScopeLine {
            if let Some(name) = tree.slot(statement, 0).filter(|&name| tree.kind(name) == NodeKind::Identifier) {
                let scope_name = String::from_utf8_lossy(tree.tokens.text(tree.main_token(name), source));
                summary.scope_name = text_push(&mut summary.text, &scope_name);
                let bytes = tree.byte_range(name);
                summary.scope_name_span = [bytes.start, bytes.end];
            }
            continue;
        }
        entry_push(&mut summary, &mut ordinals, tree, source, &found, statement, by_name);
    }
    summary.entries_order();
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
    summary.diagnostics = Arc::new(diagnostics);
    summary.names_lost = Arc::new(names_lost_build(tree, source, &found.faults));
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
}

/// The subtree at `root` without the subtree at `removed`, its tokens and bytes, as a tree of its own: the root at
/// node 0 and the other nodes in their stored order, children first, the root's children last in `extra`, where the
/// parser puts them, `statement_parse`. A kept node whose last token lies in the removed tokens ends at the token
/// before them.
fn subtree_copy(tree: &SyntaxTree, source: &[u8], root: NodeIndex, removed: Option<NodeIndex>) -> DeclarationSyntax {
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
            tokens: Tokens { kinds: Vec::with_capacity(kept_tokens + 1), starts: Vec::with_capacity(kept_tokens + 1) },
            ..SyntaxTree::default()
        },
        fault: SyntaxFault::None,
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
fn signature_of(syntax: &Arc<DeclarationSyntax>) -> Arc<DeclarationSyntax> {
    let tree = &syntax.tree;
    let body = declaration_node(tree, SyntaxTree::ROOT).and_then(|declaration| declaration_shape(tree, declaration).1);
    let fault = if syntax.fault == SyntaxFault::Body { SyntaxFault::None } else { syntax.fault };
    match body {
        Some(_) => Arc::new(DeclarationSyntax { fault, ..subtree_copy(tree, &syntax.source, SyntaxTree::ROOT, body) }),
        None => Arc::clone(syntax),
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

    #[test]
    fn a_table_finds_names_that_share_their_prefix_or_are_shorter_than_it() {
        let sorted =
            ["", "a", "ab", "abcdefg", "abcdefgh", "abcdefgh", "abcdefghi", "abcdefghij", "abcdefgi", "é", "éa"];
        let mut table = DeclarationTable::default();
        let database = database();
        let file = SourceFile::new(&database, PathBuf::from(MAIN), read(""));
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

    const MAIN: &str = "/project/main.nl";
    const SOURCE: &str = "scope main;\n\nconst io := scope \"std/io\";\n\n@c_import(.{ library = \"c\" })\n\
        const write: fn(descriptor: s32) -> s64;\n\nconst add := fn(a: u32, b: u32) -> u32 {\n    return a + b;\n};\n\n\
        const Pair := struct { a: u32; };\nconst add := fn(a: u8) -> u8 { return a; };\n";

    const CORE: &str = "scope core;\n@lang(.void) pub const void := struct {};\n";

    /// `CORE` in as many lines, with the precedence group that `+` and `-` join.
    const GROUPED_CORE: &str = "scope core;\n@lang(.void) pub const void := struct {}; \
        const meta := scope \"std/meta\"; \
        @lang(.precedence) pub const PRECEDENCE := meta.precedence_groups(.{ .add = .{} });\n";

    /// The codes of the file's check beside a prelude that declares `void`, each with its line.
    fn check_codes(text: &str) -> Vec<(Code, usize)> {
        file_codes([CORE, text], MAIN)
    }

    /// The codes of the check of `path`, the prelude or the main file of those two texts, each with its line. It is the
    /// file a command names, so it is read whole.
    fn file_codes(texts: [&str; 2], path: &str) -> Vec<(Code, usize)> {
        let mut database = database();
        database.roots_set(vec![PathBuf::from(path)]);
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
                "@precedence(.add) @intrinsic(\"{scalar}.{name}\") pub const {scalar}.(_ {symbol} _): \
                 fn(a: {scalar}, b: {scalar}) -> {scalar};\n"
            )
        };
        let core = format!(
            "{GROUPED_CORE}{}{}{}",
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
            format!(
                "@precedence(.add) @intrinsic(\"u8.{name}\") pub const u8.(_ {symbol} _): fn(a: u8, b: u8) -> u8;\n"
            )
        };
        let core = format!("{GROUPED_CORE}{}{}", operator("+", "add"), operator("-", "subtract"));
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
        let operator = "@precedence(.add) @intrinsic(\"u8.add\") pub const u8.(_ + _): fn(a: u8, b: u8) -> u8;\n";
        let core =
            format!("{GROUPED_CORE}{operator}{operator}const add := fn(a: u8, b: u8) -> u8 {{ return a + b; }};\n");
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

    /// `std` with an operator, a conversion and a function, each query's own work in a project edit.
    const OPERATORS_CORE: &str = "scope core;\n\nconst meta := scope \"std/meta\";\n\n\
        @lang(.precedence) pub const PRECEDENCE := meta.precedence_groups(.{ .add = .{} });\n\n\
        @lang(.void)\npub const void := struct {};\n\n\
        @precedence(.add) @intrinsic(\"u8.add\") pub const u8.(_ + _): fn(left: u8, right: u8) -> u8;\n\n\
        pub const twice := fn(value: u8) -> u8 {\n    return value + value;\n};\n";

    /// The memos salsa verified or executed, as `query(id)`, while `after` ran, once `before` had run over `files` and
    /// `edited` had replaced `main.nl`; `roots` are the files a command names, read whole.
    fn memos_visited(
        files: &[(&str, &str)],
        roots: &[&str],
        edited: &str,
        before: impl Fn(&Database),
        after: impl Fn(&Database),
    ) -> Vec<String> {
        let visited: Arc<std::sync::Mutex<Vec<salsa::DatabaseKeyIndex>>> = Arc::default();
        let log = visited.clone();
        let layout = Layout { std: PathBuf::from("/std"), project: PathBuf::from("/project") };
        let events = move |event: salsa::Event| {
            if let salsa::EventKind::DidValidateMemoizedValue { database_key }
            | salsa::EventKind::WillExecute { database_key } = event.kind
            {
                log.lock().expect("no test thread panicked").push(database_key);
            }
        };
        let mut database = Database::with_events(layout, 8, Box::new(events));
        database.roots_set(roots.iter().map(PathBuf::from).collect());
        let (paths, texts): (Vec<PathBuf>, Vec<SourceText>) =
            files.iter().map(|(path, text)| (PathBuf::from(path), read(text))).unzip();
        database.apply_edit(&paths, texts);
        database.precedence_hold();
        before(&database);
        database.apply_edit(&[PathBuf::from(MAIN)], vec![read(edited)]);
        visited.lock().expect("no test thread panicked").clear();
        after(&database);
        let keys = visited.lock().expect("no test thread panicked").clone();
        salsa::Database::attach(&database, |_| keys.iter().map(|key| format!("{key:?}")).collect())
    }

    /// Asks one file's diagnostics, the checker's among them.
    fn file_ask(database: &Database, path: &str) {
        let file = database.file(Path::new(path)).expect("the file is loaded");
        database.file_diagnostics(file);
        assert_eq!(database.file_check_diagnostics(file), [], "{path} checks clean");
    }

    const USER: &str = "scope main;\n\nconst tripled := fn(value: u8) -> u8 {\n    return twice(value) + value;\n};\n";

    #[test]
    fn a_project_edit_verifies_a_std_memo_without_its_inputs() {
        let edited = USER.replacen("twice(value) + value", "value + twice(value)", 1);
        let files = [(MAIN, USER), ("/std/core.nl", OPERATORS_CORE)];
        let ask = |database: &Database| {
            file_ask(database, "/std/core.nl");
            file_ask(database, MAIN);
        };
        let visited = memos_visited(&files, &["/std/core.nl"], &edited, ask, ask);
        let count = |query: &str| visited.iter().filter(|key| key.starts_with(&format!("{query}("))).count();
        assert_eq!(count("file_parse"), 0, "apply_edit parsed main.nl, and nothing reads a std tree: {visited:?}");
        assert_eq!(count("language_items"), 1, "verified once, by itself: {visited:?}");
        assert_eq!(count("prelude"), 1, "verified once, by itself: {visited:?}");
        // A std signature or body verified by its inputs visits its syntax: main.nl's one signature is alone here.
        assert_eq!(count("signature_syntax"), 1, "no std signature's input is visited: {visited:?}");
        assert_eq!(count("declaration_syntax"), 0, "nor a std body's: {visited:?}");
    }

    #[test]
    fn a_body_edit_visits_no_memo_of_a_file_the_body_does_not_reach() {
        let edited = USER.replacen("twice(value) + value", "value + twice(value)", 1);
        let other =
            |name: &str| format!("scope {name};\n\nconst same := fn(value: u8) -> u8 {{\n    return value;\n}};\n");
        let visits = |others: usize| {
            let texts: Vec<(String, String)> = (0..others)
                .map(|index| (format!("/project/part_{index}.nl"), other(&format!("part_{index}"))))
                .collect();
            let mut files = vec![(MAIN, USER), ("/std/core.nl", OPERATORS_CORE)];
            files.extend(texts.iter().map(|(path, text)| (path.as_str(), text.as_str())));
            let before = |database: &Database| files.iter().for_each(|(path, _)| file_ask(database, path));
            memos_visited(&files, &[], &edited, before, |database| file_ask(database, MAIN))
        };
        let (few, many) = (visits(1), visits(20));
        assert_eq!(few.len(), many.len(), "the edit's work grows with the program: {many:?}");
    }
}
