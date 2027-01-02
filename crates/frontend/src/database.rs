//! The salsa database, COMPILER_SPEC, Salsa, with a fence around it: the inputs, `SourceFile` and the singleton
//! `Program`, and the queries, each a thin `#[salsa::tracked]` wrapper over `&dyn salsa::Database` whose first
//! statement is its probe, so a memo hit records nothing and the trace's query events count executions, R-381, over a
//! plain function below it. A query keeps its answer or the phase that stops it, `Kept`, and `queries_asked` declares
//! the function under its plain name that every other reader calls. Every result keyed below the file is position-free.
//! The rest of the compiler calls `Database`'s methods, never salsa, and `Database::apply_edit` is the one write path.
//! A method answered without a query executing on its thread is a cache hit, counted by its own handle, `CacheHits`,
//! and every tree `file_parse` holds is counted from its parse to its eviction in the singleton `Ledger`, so the
//! loader's trace carries the cache hits and the peak of trees and of their bytes, R-378.
//!
//! A file's diagnostics name it `FileId(0)`, another file by `file_id`, and a cached result names a place in another
//! declaration by `declaration_file_id`, relative to that declaration, so the result stays position-free; it becomes
//! the bytes of its file when the diagnostic is printed.

use std::borrow::Cow;
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::convert::Infallible;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use harness::NotSupported;
use harness::intern::{NameId, NameInterner, TypePool};
use harness::log::Level;
use harness::meter::{Owner, owner_enter};
use harness::target::Target;
use salsa::{Durability, Setter as _};
use serde_json::{Map, Value};

use crate::check::{
    self, Attached, Attachments, CheckedBody, Cycles, Entry, Found, FunctionInput, ImportInstance, ImportedFile,
    LanguageItems, MacroNames, Needs, Operators, ProgramScopes, ScopeHead, ScopePaths, ScopeTable, ShaderInput,
    Signature, SignatureKind, SingleBroken, StatedConstant, TaggedField, TestFunction, Type, TypeKey, TypeParameters,
};
use crate::constant::ConstantData;
use crate::constant_order::{self, ConstantFailures};
use crate::diagnostic::{Code, Diagnostic, FileId, LineIndex, Position, Span};
use crate::expand::{
    self, Expanded, Expansion, Fault, Template, TemplateCopy, TemplateCycle, TemplateCycles, TemplateNeeds,
    TemplateTable,
};
use crate::instances::{self, GrowingTypes, HeldBy, ProgramInstances};
use crate::interpret::{self, BodyAsks, Bytecode, ConstantRun, EntryTable, Evaluation, Functions, Limits, Subject};
use crate::lang;
use crate::layout::{self, TypeLayout};
use crate::loader::{Layout, path_order};
use crate::meta::{self, ReflectedTypes, TagRow, TagTypeRow, TaggedRows};
use crate::outline::{self, Outline, OutlineEntry};
use crate::precedence::{self, FilePrecedence, FoldedChains, PrecedenceTable};
use crate::query::{self, DeclarationNames, Seen};
pub use crate::summary::{
    BLOCK_NONE, BodySummary, BodyTable, ConstantBlock, DeclarationEntry, DeclarationKind, DeclarationSyntax,
    DeclarationTable, DirectoryEntry, DirectoryTable, Expands, FileSummary, Import, LocalUse, NameEntry, NamesLost,
    PlacedDeclaration, SyntaxFault,
};
pub(crate) use crate::summary::{
    EditedDeclaration, FilePart, LITERAL_NAME, TAG_NAME_START, aliases_of, body_declares, body_summary_build,
    declaration_edited, declaration_expands, declaration_node, declarations, declarations_placed, declarations_visit,
    declarations_within, import_target, is_scope_parameter, literal_declare, literal_is_declared, path_root,
    path_tokens, path_tokens_walk, pattern_bindings, scope_parameter_declare, signature_of, subtree_copy,
    summary_build, target_gives_arguments, text_entries, text_push, tree_of, value_names,
};
use crate::syntax::{NodeKind, SyntaxTree, TokenKind, statement_parse, tokens_scan};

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

    /// The bytes as text, empty where they are none, as they never are in a file with an outline.
    pub(crate) fn text(&self) -> &str {
        str::from_utf8(self.bytes()).unwrap_or_default()
    }
}

/// A source file as it is on disk, keyed by its path. salsa 0.29's input takes no `id =`, so it holds salsa's 8-byte
/// id, its generation always 0, since inputs are never deleted. The path is of `NEVER_CHANGE` durability whatever the
/// text's, since it is never written again and `std`'s queries read every path of the program to find `std`'s files.
/// So is the scope path it gives in the program's layout, R-025: a file that moves is another input.
#[salsa::input(debug)]
pub struct SourceInput {
    #[returns(ref)]
    pub path: PathBuf,
    #[returns(deref)]
    pub scope_path: Box<str>,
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

/// What names a file to embed, R-105: the directory of the calling file and the path as its string holds it.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct EmbedKey {
    pub directory: PathBuf,
    pub path: String,
}

/// The file that a path reaches, with its links followed, and why the calling file may not embed it: the project's root
/// where the project itself owns that one, and no package or scope of the toolchain.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ForeignFile {
    pub reached: PathBuf,
    pub project: Option<ProjectRoot>,
}

/// The directory taken for the project's, and whether a `build.nl` in it says so.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProjectRoot {
    pub directory: PathBuf,
    pub has_build_file: bool,
}

/// What the loader found for one path of `file.embed`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EmbedContent {
    Bytes(Arc<[u8]>),
    /// A file that the calling file's repository does not own.
    Outside(ForeignFile),
    /// The OS error, R-380.
    Failed(String),
}

/// A file `file.embed` names, an input of each constant and function that embeds it.
#[salsa::input(debug)]
pub struct EmbeddedFile {
    #[returns(ref)]
    pub key: EmbedKey,
    #[returns(ref)]
    pub content: EmbedContent,
}

/// What an import names, R-021: a file's scope, or a directory's, which holds its files' and directories' scopes.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScopeTarget {
    File(SourceFile),
    Directory(SourceDirectory),
}

const _: () = assert!(size_of::<SourceDirectory>() == 8);
const _: () = assert!(size_of::<EmbeddedFile>() == 8);
const _: () = assert!(size_of::<ScopeTarget>() == 12);

/// Whether an import of a file sets parameters of a scope line, and whether the file's own line takes any, R-229.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ScopeParameterUse {
    pub gives_arguments: bool,
    pub takes_parameters: bool,
}

const _: () = assert!(size_of::<ScopeParameterUse>() == 2);

impl ScopeParameterUse {
    pub(crate) const NONE: Self = Self { gives_arguments: false, takes_parameters: false };

    /// What a file with an outline does: the parameters of its scope line wait for P5, its imports are read as any
    /// file's are. A comment may stand between a path and its arguments, so one behind a path counts as they do.
    fn of_outline(outline: &Outline, source: &[u8]) -> Self {
        let behind = |import: &[u32; 2]| source[import[1] as usize..].trim_ascii_start().first();
        let gives_arguments = outline.imports.iter().any(|import| matches!(behind(import), Some(b'(' | b'/')));
        Self { gives_arguments, takes_parameters: false }
    }

    pub(crate) fn of_summary(summary: &FileSummary) -> Self {
        Self { gives_arguments: summary.gives_arguments, takes_parameters: summary.scope_parameter_count > 0 }
    }

    /// What a text that no summary was made of does, by its tokens: a `scope`, its path or name, then a `(`.
    fn of_text(source: &[u8]) -> Self {
        let mut used = Self::NONE;
        if !holds_scope_call(source) {
            return used;
        }
        let (mut before_previous, mut previous) = (TokenKind::Eof, TokenKind::Eof);
        for kind in tokens_scan(source).kinds.into_iter().filter(|kind| !kind.is_trivia()) {
            if kind == TokenKind::ParenOpen && before_previous == TokenKind::Scope {
                let is_line = previous == TokenKind::Identifier;
                used.takes_parameters |= is_line;
                used.gives_arguments |= !is_line;
            }
            before_previous = previous;
            previous = kind;
        }
        used
    }
}

/// Whether a text may hold a `scope`, its path or name, then a `(`: `false` for nearly every file, whose tokens need no
/// scan. A comment may stand there too, or the `\` of an escape or an aligned name, and then only the tokens tell.
fn holds_scope_call(source: &[u8]) -> bool {
    const SCOPE: &[u8] = b"scope";
    let is_called = |behind: &[u8]| {
        let behind = behind.trim_ascii_start();
        let named = match behind.strip_prefix(b"\"") {
            Some(path) => {
                let end = path.iter().take_while(|&&byte| byte != b'"' && byte != b'\\').count();
                path[end..].strip_prefix(b"\"").unwrap_or(&path[end..])
            }
            None => {
                let is_name = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_' || !byte.is_ascii();
                &behind[behind.iter().take_while(|byte| is_name(byte)).count()..]
            }
        };
        matches!(named.trim_ascii_start().first(), Some(b'(' | b'/' | b'\\'))
    };
    let starts = source.windows(SCOPE.len()).enumerate().filter(|(_, window)| *window == SCOPE);
    starts.map(|(start, _)| &source[start + SCOPE.len()..]).any(is_called)
}

/// A file that uses the parameters of scope lines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ParameterFile {
    pub file: SourceFile,
    pub used: ScopeParameterUse,
}

const _: () = assert!(size_of::<ParameterFile>() == 12);

/// The program's files and those among them that use the parameters of scope lines, each sorted by path, and the structs
/// that tags make fields of the context, R-175, in the order of its fields. All stand in one field, so that what reads
/// the files knows without a second question that no scope line has parameters.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ProgramFiles {
    files: Vec<SourceFile>,
    parameter_files: Vec<ParameterFile>,
    tagged_fields: Vec<TaggedField>,
}

const _: () = assert!(size_of::<ProgramFiles>() == 72);

/// The program's file set and the directories its imports read, each sorted by path, the one input whole-program
/// queries read, and the layout its imports resolve under, set once and so of `NEVER_CHANGE` durability. The rest but
/// the embedded files is of `HIGH` durability: every lookup in the prelude reads it, and an edit of a file's text never
/// writes it.
#[salsa::input(singleton, debug)]
pub struct Program {
    #[returns(ref)]
    pub held: ProgramFiles,
    #[returns(ref)]
    pub directories: Vec<SourceDirectory>,
    /// Sorted by key.
    #[returns(ref)]
    pub embedded: Vec<EmbeddedFile>,
    #[returns(ref)]
    pub layout: Layout,
    /// The files a command names, read whole though they stand in `std/`.
    #[returns(ref)]
    pub roots: Vec<PathBuf>,
}

impl Program {
    pub(crate) fn files(self, db: &dyn salsa::Database) -> &Vec<SourceFile> {
        &self.held(db).files
    }
}

/// The file one path of `file.embed` names, when the loader looked it up.
pub(crate) fn embedded_file(db: &dyn salsa::Database, key: &EmbedKey) -> Option<EmbeddedFile> {
    let embedded = Program::get(db).embedded(db);
    embedded.binary_search_by(|file| file.key(db).cmp(key)).ok().map(|index| embedded[index])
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
    /// The id of a file under arguments: the index of its interned key.
    ScopeInstanceId
}

immortal_id! {
    /// A declaration's id: the index of its interned key.
    DeclarationId
}

immortal_id! {
    /// An instance's id: the index of its interned key.
    InstanceId
}

immortal_id! {
    /// The id of an `ImportPrefix`: the index of its interned key.
    ImportPrefixId
}

/// What an import gives one parameter of a file's scope line, R-229.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct ScopeArgument {
    pub name: NameId,
    pub value: interpret::Value,
}

/// A source file under the arguments that an import gives its scope line, R-238, one or more in the order of the
/// parameters.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = ScopeInstanceId, constructor = interned, debug)]
pub struct ScopeInstance {
    #[returns(copy)]
    pub input: SourceInput,
    #[returns(ref)]
    pub arguments: Vec<ScopeArgument>,
}

/// A source file as one scope, its id the table's `FileId`, COMPILER_SPEC, Interned ids: the file as it is written,
/// whose parameters take their defaults, or it under arguments, R-238. Every declaration's key holds it, so what a file
/// declares under other arguments is another declaration, with types and symbols of its own. A file as written is its
/// input alone, so a program that sets no parameter interns nothing for it.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, salsa::Supertype)]
pub enum SourceFile {
    Written(SourceInput),
    Instance(ScopeInstance),
}

impl SourceFile {
    /// The file under `arguments`, as written where there are none.
    pub fn new(db: &dyn salsa::Database, input: SourceInput, arguments: Vec<ScopeArgument>) -> Self {
        if arguments.is_empty() {
            return Self::Written(input);
        }
        Self::Instance(salsa_ask(|| ScopeInstance::interned(db, input, arguments)))
    }

    pub fn input(self, db: &dyn salsa::Database) -> SourceInput {
        match self {
            Self::Written(input) => input,
            Self::Instance(instance) => instance.input(db),
        }
    }

    pub fn arguments(self, db: &dyn salsa::Database) -> &[ScopeArgument] {
        match self {
            Self::Written(_) => &[],
            Self::Instance(instance) => instance.arguments(db),
        }
    }

    pub fn written(self, db: &dyn salsa::Database) -> Self {
        Self::Written(self.input(db))
    }

    /// Whether an import set a parameter of its scope line, so that it is another scope than the file as written.
    pub fn is_instance(self) -> bool {
        matches!(self, Self::Instance(_))
    }

    /// The file whose id has `index`.
    fn from_index(db: &dyn salsa::Database, index: u32) -> Self {
        salsa::plumbing::FromIdWithDb::from_id(salsa::Id::from_index(index), db.zalsa())
    }

    pub fn path(self, db: &dyn salsa::Database) -> &PathBuf {
        self.input(db).path(db)
    }

    pub fn text(self, db: &dyn salsa::Database) -> &SourceText {
        self.input(db).text(db)
    }
}

/// A declaration by its stable symbol, R-025: its file, the function whose body declares it, `None` for one of the file's
/// scope, its name, its signature syntax hash when it is a function, 0 otherwise, and its ordinal among the
/// declarations of an equal key, R-186. One of `std/` has `outline::name_key` of its name in the hash's place, so that
/// its key is known before its signature is read.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = DeclarationId, constructor = interned, debug)]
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

impl Declaration {
    pub fn new(
        db: &dyn salsa::Database,
        file: SourceFile,
        owner: Option<Declaration>,
        name: NameId,
        signature: u128,
        ordinal: u32,
    ) -> Self {
        salsa_ask(|| Self::interned(db, file, owner, name, signature, ordinal))
    }

    /// The same declaration in `file`, its own file under other arguments, R-229.
    pub(crate) fn within(self, db: &dyn salsa::Database, file: SourceFile) -> Self {
        let own = self.file(db);
        if own == file {
            return self;
        }
        assert_eq!(own.input(db), file.input(db), "a declaration stands in one source file");
        let owner = self.owner(db).map(|owner| owner.within(db, file));
        Self::new(db, file, owner, self.name(db), self.signature(db), self.ordinal(db))
    }

    /// The declaration in its file as written, which has the same syntax.
    pub fn written(self, db: &dyn salsa::Database) -> Self {
        match self.file(db) {
            SourceFile::Written(_) => self,
            SourceFile::Instance(scope) => self.within(db, SourceFile::Written(scope.input(db))),
        }
    }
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
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = TemplateCopyIndex, constructor = interned, debug)]
pub struct TemplateCopyId {
    #[returns(copy)]
    pub template: Declaration,
    #[returns(copy)]
    pub shape: u32,
}

impl TemplateCopyId {
    fn new(db: &dyn salsa::Database, template: Declaration, shape: u32) -> Self {
        salsa_ask(|| Self::interned(db, template, shape))
    }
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
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = InstanceId, constructor = interned, debug)]
pub struct Instance {
    #[returns(copy)]
    pub declaration: Declaration,
    #[returns(ref)]
    pub arguments: Vec<Type>,
}

impl Instance {
    pub fn new(db: &dyn salsa::Database, declaration: Declaration, arguments: Vec<Type>) -> Self {
        salsa_ask(|| Self::interned(db, declaration, arguments))
    }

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
const _: () = assert!(size_of::<SourceInput>() == 8);
const _: () = assert!(size_of::<ScopeInstance>() == 4);
const _: () = assert!(size_of::<SourceFile>() == 8);
const _: () = assert!(size_of::<ScopeArgument>() == 32);
const _: () = assert!(size_of::<Declaration>() == 4);
const _: () = assert!(size_of::<TemplateCopyId>() == 4);
const _: () = assert!(size_of::<Instance>() == 4);

/// The names every declaration's key holds, interned once per database, COMPILER_SPEC, Interned ids and arenas; set
/// once by `Database::new` and never written again, so no query reading it ever re-executes for it. It is of
/// `NEVER_CHANGE` durability, whose reads salsa does not record: a query reads its names and types more often than
/// anything else.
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

/// The database's names.
pub(crate) fn name_interner(db: &dyn salsa::Database) -> &NameInterner {
    Names::get(db).interner(db)
}

/// The database's type pool, which `check::Type`'s methods alone read.
pub(crate) fn type_pool(db: &dyn salsa::Database) -> &TypePool<TypeKey> {
    Types::get(db).pool(db)
}

/// What lowering a function tells the front end: the hash of its code, R-017, the bytes of its stack slots and whether its
/// deferred blocks lowered past `layout::DEFER_ROWS_MAX` rows, so the lowering left the rest of them out.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FunctionCode {
    pub hash: u128,
    pub frame_bytes: u64,
    pub defers_too_many: bool,
}
const _: () = assert!(size_of::<FunctionCode>() == 32);

/// Lowers a function for its `FunctionCode`, which the driver installs, since the lowering is the back end's and the
/// front end names it only through this, COMPILER_SPEC, Salsa; set once and never written again.
pub type FunctionHash = fn(&FunctionInput) -> FunctionCode;

#[salsa::input(singleton)]
struct CodeHasher {
    hash: Option<FunctionHash>,
}

/// The back end's compiler of `@shader` entries, R-093: the SPIR-V of an entry or the rule it breaks. A database is
/// made with it, since a body that calls `gpu.spirv` checks through it.
pub type ShaderCompiler = fn(ShaderInput) -> Result<Vec<u8>, check::ShaderRefusal>;

/// The `ShaderCompiler` of a program that no back end is linked to: it refuses every entry.
pub fn shaders_refused(_input: ShaderInput) -> Result<Vec<u8>, check::ShaderRefusal> {
    Err(check::ShaderRefusal { function: 0, rule: "no back end is linked that writes SPIR-V".to_owned() })
}

#[salsa::input(singleton)]
struct InstalledShaderCompiler {
    compiler: ShaderCompiler,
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

/// The target the program is checked for, set once with the program's layout.
pub fn target(db: &dyn salsa::Database) -> &'static Target {
    Program::get(db).layout(db).library.target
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

/// The names of outlined files looked up and found since the round began, by file and key: bookkeeping, as the count of
/// trees is, and never read inside a query. An edit may take the last use of a name the round noted, so where one is
/// mistaken or not looked at yet the next edit begins another, `Database::names_round_begin`. Salsa's accumulators would
/// say what is read exactly, but none may stand below a `cycle_result`, R-198.
#[derive(Debug, Default)]
struct NamesNoted {
    keys: BTreeSet<(u32, u64)>,
    /// Those in which the last search found no mistake. An edit of the project may still bring one, where a file of it
    /// takes the symbol of a type's member, R-025, so each is asked again.
    clean: BTreeSet<(u32, u64)>,
}

impl NamesNoted {
    /// Whether one is mistaken or not looked at yet.
    fn is_doubted(&self) -> bool {
        self.clean.len() < self.keys.len()
    }
}

#[salsa::input(singleton)]
struct NameLedger {
    #[returns(ref)]
    noted: Arc<Mutex<NamesNoted>>,
    /// Read by each query that notes a name, `name_note`, so a new round has every one the program still asks note it
    /// again.
    #[returns(copy)]
    round: u64,
}

/// The file a note holds by its index.
pub(crate) fn file_of_index(db: &dyn salsa::Database, index: u32) -> SourceFile {
    SourceFile::from_index(db, index)
}

/// What the round noted, for a caller that asks no query while it holds it.
fn names_noted(db: &dyn salsa::Database) -> std::sync::MutexGuard<'_, NamesNoted> {
    NameLedger::get(db).noted(db).lock().unwrap_or_else(PoisonError::into_inner)
}

/// Notes that a query read what an outlined file declares under a name.
pub(crate) fn name_note(db: &dyn salsa::Database, file: SourceFile, key: u64) {
    let _round = NameLedger::get(db).round(db);
    let file = salsa::plumbing::AsId::as_id(&file).index();
    names_noted(db).keys.insert((file, key));
}

/// Where `file_parse` counts the trees it holds and the evaluation of clauses, `interpret/entries.rs`, keeps what it
/// knows, and that of imports which scope each made. Set once by `Database::new` and never written again, so no query
/// reading it ever re-executes for it.
#[salsa::input(singleton)]
struct Ledger {
    #[returns(ref)]
    trees: Arc<TreeCount>,
    #[returns(ref)]
    entries: Arc<EntryTable>,
    #[returns(ref)]
    scopes: Arc<ScopeTable>,
}

pub(crate) fn entry_table(db: &dyn salsa::Database) -> &EntryTable {
    Ledger::get(db).entries(db)
}

pub(crate) fn scope_table(db: &dyn salsa::Database) -> &ScopeTable {
    Ledger::get(db).scopes(db)
}

// ---------------------------------------------------------------------------------------------------------- queries

/// What a query keeps: its answer, or the phase of the form of a later phase that stopped it. Every query keeps one or
/// the other, so no such form leaves a query as a panic: a query that panicked has no memo, a thread that waited for it
/// is told only that it panicked, and salsa would record nothing of what it had read.
pub(crate) type Kept<Answer> = Result<Answer, Unkept<Answer>>;

/// What a query keeps where it has no answer that a later revision could take over: the phase that stopped it, or an
/// answer that `EntryTable` had a part in, which no query sees: that of a member of a circle, R-198, or of a query whose
/// reads followed from what the table knew.
#[derive(Clone, PartialEq)]
pub(crate) enum Unkept<Answer> {
    Phase(Arc<NotSupported>),
    InRevision(InRevision<Answer>),
}

/// An answer that holds in its own revision alone. It equals none, not even itself: salsa takes an answer that equals
/// the one before as old as that. A query that an edit took off a circle would then seem never to have changed to those
/// that read it, since nothing it reads now says that it was on one.
#[derive(Clone)]
pub(crate) struct InRevision<Answer>(Answer);
const _: () = assert!(size_of::<Kept<Arc<Signature>>>() == 16);

impl<Answer> PartialEq for InRevision<Answer> {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// What an asker takes from what a query keeps: the answer, whatever it stands for, or the phase.
pub(crate) type Asked<Answer> = Result<Answer, &'static str>;

fn kept_read<Answer>(kept: &Kept<Answer>) -> Asked<&Answer> {
    match kept {
        Ok(answer) => Ok(answer),
        Err(Unkept::Phase(form)) => {
            let NotSupported(phase) = **form;
            Err(phase)
        }
        Err(Unkept::InRevision(InRevision(answer))) => {
            // What reads it holds for as long as it does.
            interpret::table_follow();
            Ok(answer)
        }
    }
}

/// Runs the body of a query to its answer or to the phase of the form that stopped it. Any other panic goes on. What
/// the body allocates counts for `owner`, what salsa does around it for salsa.
fn answer_or_phase<Answer>(owner: Owner, build: impl FnOnce() -> Answer) -> Kept<Answer> {
    let _owner = owner_enter(owner);
    QUERIES_EXECUTED.with(|executed| executed.set(executed.get() + 1));
    let around = interpret::body_asks_set(BodyAsks::default());
    let kept = supported(build);
    let asks = interpret::body_asks_set(around);
    match kept {
        Ok(answer) if asks.refusal.is_some() || asks.follows_table => {
            salsa::with_attached_database(|db| db.report_untracked_read());
            in_revision(answer)
        }
        Ok(answer) => Ok(answer),
        Err(form) => Err(Unkept::Phase(Arc::new(form))),
    }
}

/// The answer of a query, or its phase raised on the thread that asks.
fn answer_or_raise<Answer>(asked: Asked<Answer>) -> Answer {
    asked.unwrap_or_else(|phase| {
        check::kept_form_raised();
        #[cfg(test)]
        tests::PHASES_RAISED.with(|raised| raised.set(raised.get() + 1));
        harness::not_supported(phase)
    })
}

/// Asks salsa, whose own allocator calls the designer leaves outside R-378: they count apart from the asker's.
pub(crate) fn salsa_ask<Answer>(ask: impl FnOnce() -> Answer) -> Answer {
    let _owner = owner_enter(Owner::Salsa);
    ask()
}

/// Asks salsa for what a query gives by value.
pub(crate) fn query_read<Answer, Ask>(ask: Ask) -> Asked<Answer>
where
    Answer: Clone,
    Ask: FnOnce() -> Kept<Answer>,
{
    match salsa_ask(ask) {
        Ok(answer) => Ok(answer),
        unkept => kept_read(&unkept).cloned(),
    }
}

/// Declares the function by which other code asks a query, `answer_or_raise` of what it keeps.
macro_rules! queries_asked {
    ($($name:ident = $query:ident($($argument:ident: $type:ty),*) -> $answer:ty;)*) => {$(
        pub(crate) fn $name(db: &dyn salsa::Database, $($argument: $type),*) -> $answer {
            answer_or_raise(query_read(|| $query(db, $($argument),*)))
        }
    )*};
}

queries_asked! {
    language_item_of = language_item_or_phase(program: Program, name: &'static str) -> Option<Declaration>;
    is_language_item = is_language_item_or_phase(declaration: Declaration) -> bool;
    shape_requirement = shape_requirement_or_phase(shape: Declaration) -> Option<Declaration>;
    shape_constant_types = shape_constant_types_or_phase(shape: Declaration) -> Arc<[StatedConstant]>;
    inherited_signature = inherited_signature_or_phase(distinct: Declaration, function: Declaration) -> Arc<Signature>;
    type_parameters = type_parameters_or_phase(declaration: Declaration) -> Arc<TypeParameters>;
    template_table = template_table_or_phase(file: SourceFile) -> Arc<TemplateTable>;
    body_check = body_check_or_phase(instance: Instance) -> Arc<CheckedBody>;
    live_body = live_body_or_phase(instance: Instance) -> Arc<CheckedBody>;
    shader_diagnostics = shader_diagnostics_or_phase(entry: Declaration) -> Arc<Vec<Diagnostic>>;
    shader_code = shader_code_or_phase(entry: Declaration) -> check::ShaderCode;
    declaration_lowers = declaration_lowers_or_phase(declaration: Declaration) -> bool;
    function_bytecode = function_bytecode_or_phase(instance: Instance) -> interpret::Code;
    program_read = program_read_or_phase(program: Program) -> ();
    file_parse = file_parse_or_phase(file: SourceFile) -> Arc<HeldTree>;
    file_summary = file_summary_or_phase(file: SourceFile) -> Arc<FileSummary>;
    file_outline = file_outline_or_phase(file: SourceFile) -> Option<Arc<Outline>>;
    is_outlined = is_outlined_or_phase(file: SourceFile) -> bool;
    context_field_type = context_field_type_or_phase(context: Declaration, index: u32) -> Type;
    outline_named = outline_named_or_phase(file: SourceFile, key: u64) -> Arc<DeclarationTable>;
    body_summary = body_summary_or_phase(function: Declaration) -> Arc<BodySummary>;
    body_declarations = body_declarations_or_phase(function: Declaration) -> Arc<BodyTable>;
    file_diagnostics = file_diagnostics_or_phase(file: SourceFile) -> Arc<Vec<Diagnostic>>;
    declaration_syntax = declaration_syntax_or_phase(declaration: Declaration) -> Option<Arc<DeclarationSyntax>>;
    signature_syntax = signature_syntax_or_phase(declaration: Declaration) -> Option<Arc<DeclarationSyntax>>;
    scope_declarations = scope_declarations_or_phase(file: SourceFile) -> Arc<DeclarationTable>;
    alias_as_written = alias_as_written_or_phase(declaration: Declaration) -> Found;
    generics_held = generics_held_or_phase(program: Program) -> Arc<check::GenericsHeld>;
    needs_past = needs_past_or_phase(program: Program, needs: Needs) -> Arc<BTreeSet<u32>>;
    outlined_cycles = outlined_cycles_or_phase(declaration: Declaration) -> Arc<Cycles>;
    import_scope = import_scope_or_phase(_program: Program, path: Arc<str>) -> Option<ScopeTarget>;
    directory_scopes = directory_scopes_or_phase(directory: SourceDirectory) -> Arc<DirectoryTable>;
    scope_tagged = scope_tagged_or_phase(file: SourceFile) -> Arc<[TagRow]>;
    file_tagged = file_tagged_or_phase(file: SourceFile, tag_type: Type) -> Arc<TaggedRows>;
    scope_diagnostics = scope_diagnostics_or_phase(file: SourceFile) -> Arc<Vec<Diagnostic>>;
    names_lost = names_lost_or_phase(file: SourceFile) -> Arc<NamesLost>;
    arguments_symbol = arguments_symbol_or_phase(file: SourceFile) -> Arc<str>;
    file_attachments = file_attachments_or_phase(file: SourceFile) -> Arc<Attachments>;
    file_imports = file_imports_or_phase(file: SourceFile) -> Option<Arc<[ImportedFile]>>;
    outlined_attached = outlined_attached_or_phase(program: Program, key: u64) -> Arc<Vec<Attached>>;
    shape_functions = shape_functions_or_phase(shape: Declaration) -> Arc<Vec<(Declaration, String)>>;
    enum_value_names = enum_value_names_or_phase(declaration: Declaration) -> Arc<[NameId]>;
    compile_time_names = compile_time_names_or_phase(function: Declaration) -> Arc<[NameId]>;
    variant_order = variant_order_or_phase(declaration: Declaration) -> Arc<[u32]>;
    macro_names = macro_names_or_phase(file: SourceFile) -> Arc<MacroNames>;
    template = template_or_phase(declaration: Declaration) -> Option<Arc<Template>>;
    template_needs = template_needs_or_phase(declaration: Declaration) -> Arc<TemplateNeeds>;
    template_cycle = template_cycle_or_phase(declaration: Declaration) -> Arc<TemplateCycle>;
    template_copy = template_copy_or_phase(copy: TemplateCopyId) -> Arc<TemplateCopy>;
    file_operators = file_operators_or_phase(file: SourceFile) -> Arc<Operators>;
    file_precedence = file_precedence_or_phase(file: SourceFile) -> Arc<FilePrecedence>;
    precedence_part = precedence_part_or_phase(_program: Program, operators: Vec<u64>) -> Option<Arc<PrecedenceTable>>;
    expression_fold = expression_fold_or_phase(declaration: Declaration) -> Arc<FoldedChains>;
    declaration_names = declaration_names_or_phase(declaration: Declaration) -> Arc<DeclarationNames>;
    evaluation = evaluation_or_phase(invocation: Invocation) -> Arc<Evaluation>;
    constant_data = constant_data_or_phase(instance: Instance) -> Option<Arc<ConstantData>>;
    is_index_trapping = is_index_trapping_or_phase(instance: Instance) -> bool;
    index_input = index_input_or_phase(operator: Instance) -> Option<Arc<FunctionInput>>;
    function_code = function_code_or_phase(instance: Instance) -> Option<FunctionCode>;
}

/// `declaration_signature` for code that goes on where the signature waits for a later phase.
pub(crate) fn signature_kept(db: &dyn salsa::Database, declaration: Declaration) -> Asked<Arc<Signature>> {
    Subject::Signature(declaration).query_ask(db, Signature::error, || declaration_signature_or_phase(db, declaration))
}

pub(crate) fn declaration_signature(db: &dyn salsa::Database, declaration: Declaration) -> Arc<Signature> {
    answer_or_raise(signature_kept(db, declaration))
}

pub(crate) fn declaration_layout(db: &dyn salsa::Database, instance: Instance) -> Arc<TypeLayout> {
    let subject = Subject::Layout(instance);
    answer_or_raise(subject.query_ask(db, TypeLayout::cyclic, || declaration_layout_or_phase(db, instance)))
}

pub(crate) fn constant_value(db: &dyn salsa::Database, constant: Instance) -> Arc<Evaluation> {
    let (subject, in_error) = (Subject::Value(constant), constant_order::evaluation_cyclic);
    answer_or_raise(subject.query_ask(db, in_error, || constant_value_or_phase(db, constant)))
}

pub(crate) fn constant_count_value(db: &dyn salsa::Database, constant: Instance) -> Arc<Evaluation> {
    let (subject, in_error) = (Subject::Value(constant), constant_order::evaluation_cyclic);
    answer_or_raise(subject.query_ask(db, in_error, || constant_count_value_or_phase(db, constant)))
}

/// `import_instance_or_phase` as other code asks it. Its arguments are constants, so where the asker is only looked at
/// for what it needs, it is read apart, as `constant_body` is.
pub(crate) fn import_instance(db: &dyn salsa::Database, import: Declaration) -> Arc<ImportInstance> {
    if interpret::is_foreseeing() {
        return Arc::new(check::import_instance_build(db, import));
    }
    answer_or_raise(query_read(|| import_instance_or_phase(db, import)))
}

/// `import_prefix_or_phase` as other code asks it, read apart as `import_instance` is.
pub(crate) fn import_prefix(db: &dyn salsa::Database, prefix: ImportPrefix) -> Arc<Vec<ScopeArgument>> {
    if interpret::is_foreseeing() {
        return Arc::new(check::import_prefix_build(db, prefix));
    }
    answer_or_raise(query_read(|| import_prefix_or_phase(db, prefix)))
}

/// `alias_target_or_phase` as other code asks it, read apart as `import_instance` is where one may stand on the way.
pub(crate) fn alias_target(db: &dyn salsa::Database, alias: Declaration) -> Found {
    if interpret::is_foreseeing() && program_gives_arguments(db) {
        return check::alias_target_build(db, alias);
    }
    answer_or_raise(query_read(|| alias_target_or_phase(db, alias)))
}

/// `macro_at_or_phase` as other code asks it, read apart as `alias_target` is.
pub(crate) fn macro_at(db: &dyn salsa::Database, call: MacroCall) -> Option<Declaration> {
    if interpret::is_foreseeing() && program_gives_arguments(db) {
        return check::macro_at_build(db, call.file(db), call.path(db));
    }
    answer_or_raise(query_read(|| macro_at_or_phase(db, call)))
}

/// `expansion_or_phase` as other code asks it. The scope of a macro may stand under arguments, so where the asker is
/// only looked at, the uses are found apart first: there is none while that needs what is not known.
pub(crate) fn expansion(db: &dyn salsa::Database, declaration: Declaration) -> Option<Arc<Expansion>> {
    if interpret::is_foreseeing() && program_gives_arguments(db) {
        expand::expansion_build(db, declaration)?;
        if interpret::is_wanting() {
            return None;
        }
    }
    answer_or_raise(query_read(|| expansion_or_phase(db, declaration)))
}

/// `constant_body_or_phase` as other code asks it. One that is only looked at is read apart, as what asks for it is.
pub(crate) fn constant_body(db: &dyn salsa::Database, constant: Declaration) -> Arc<CheckedBody> {
    if interpret::is_foreseeing() {
        return Arc::new(check::constant_body_build(db, constant, Seen::NOTHING));
    }
    answer_or_raise(query_read(|| constant_body_or_phase(db, constant)))
}

pub(crate) fn growing_types(db: &dyn salsa::Database, held_by: HeldBy) -> Arc<GrowingTypes> {
    let search = salsa_ask(|| GrowthSearch::interned(db, held_by));
    answer_or_raise(query_read(|| growing_types_or_phase(db, search)))
}

/// `queries_asked` of the queries about the whole program. Each has the one `Program` as its key: salsa registers an
/// interner of its own for every query without an argument, which each new database would build and drop.
macro_rules! program_queries_asked {
    ($($name:ident = $query:ident -> $answer:ty;)*) => {$(
        pub(crate) fn $name(db: &dyn salsa::Database) -> $answer {
            answer_or_raise(query_read(|| $query(db, Program::get(db))))
        }
    )*};
}

program_queries_asked! {
    language_items = language_items_or_phase -> Arc<LanguageItems>;
    constants_failed = constants_failed_or_phase -> Arc<ConstantFailures>;
    program_instances = program_instances_or_phase -> Arc<ProgramInstances>;
    cycles = cycles_or_phase -> Arc<Cycles>;
    scope_paths = scope_paths_or_phase -> Arc<ScopePaths>;
    prelude = prelude_or_phase -> Option<SourceFile>;
    program_scopes = program_scopes_or_phase -> Arc<ProgramScopes>;
    singles_broken = singles_broken_or_phase -> Arc<Vec<SingleBroken>>;
    template_cycles = template_cycles_or_phase -> Arc<TemplateCycles>;
    prelude_templates = prelude_templates_or_phase -> Arc<TemplateTable>;
    precedence_table = precedence_table_or_phase -> Arc<PrecedenceTable>;
    tag_types = tag_types_or_phase -> Arc<[TagTypeRow]>;
    reflected_types = reflected_types_or_phase -> Option<Arc<ReflectedTypes>>;
}

/// The files that use the parameters of scope lines, which all else about them asks first.
pub(crate) fn parameter_files(db: &dyn salsa::Database) -> &[ParameterFile] {
    &salsa_ask(|| Program::get(db).held(db)).parameter_files
}

/// The structs that tags of the program make fields of the context, in the order of its fields.
pub(crate) fn tagged_fields(db: &dyn salsa::Database) -> &[TaggedField] {
    &salsa_ask(|| Program::get(db).held(db)).tagged_fields
}

/// Whether any import of the program sets parameters of a scope line.
pub(crate) fn program_gives_arguments(db: &dyn salsa::Database) -> bool {
    parameter_files(db).iter().any(|known| known.used.gives_arguments)
}

/// Whether a scope line of the program takes parameters, apart from the file set, so that a file added or gone leaves
/// what asks it for one file alone.
#[salsa::tracked(returns(clone))]
fn takes_parameters_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<bool> {
    answer_or_phase(Owner::Names, || parameter_files(db).iter().any(|known| known.used.takes_parameters))
}

/// `scope_head_or_phase` as other code asks it, which a program without parameters never does.
pub(crate) fn scope_head(db: &dyn salsa::Database, file: SourceFile) -> Option<Arc<ScopeHead>> {
    if !answer_or_raise(query_read(|| takes_parameters_or_phase(db, Program::get(db)))) {
        return None;
    }
    answer_or_raise(query_read(|| scope_head_or_phase(db, file)))
}

/// `outline_keys_or_phase` as other code asks it.
pub(crate) fn outline_keys(db: &dyn salsa::Database, file: SourceFile) -> Option<&[u64]> {
    answer_or_raise(kept_read(salsa_ask(|| outline_keys_or_phase(db, file)))).as_deref()
}

/// `destructured_names_or_phase` as other code asks it.
pub(crate) fn destructured_names(db: &dyn salsa::Database, file: SourceFile) -> &Vec<Vec<u8>> {
    answer_or_raise(kept_read(salsa_ask(|| destructured_names_or_phase(db, file))))
}

/// The file's tree; a file that did not read is an empty file without diagnostics, R-380. Kept under an LRU of one
/// file per thread, read only by `file_summary` and `declaration_syntax`, R-003.
#[salsa::tracked(returns(clone), lru = 1)]
fn file_parse_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<HeldTree>> {
    let _span = harness::probe!("file_parse");
    answer_or_phase(Owner::Syntax, || {
        let count = Ledger::get(db).trees(db).clone();
        Arc::new(HeldTree::new(tree_of(file.path(db), file.text(db)), count))
    })
}

#[salsa::tracked(returns(clone))]
fn file_summary_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<FileSummary>> {
    let _span = harness::probe!("file_summary");
    answer_or_phase(Owner::Load, || {
        if file.is_instance() {
            let mut summary = FileSummary::clone(&file_summary(db, file.written(db)));
            summary.declarations_intern(db, file, None);
            return Arc::new(summary);
        }
        let parsed = file_parse(db, file);
        let mut summary = summary_build(&parsed.tree, file.text(db).bytes(), check::file_is_std(db, file));
        if let SourceText::Failed(_) = file.text(db) {
            summary.names_lost = Arc::new(NamesLost { every: true, ..NamesLost::default() });
        }
        summary.declarations_intern(db, file, None);
        Arc::new(summary)
    })
}

/// The outline of a file of `std/` or of a shipped C library's binding, whose declarations are read one by one where the
/// program uses them; `None` for a project's file, for the one a command names and for one the outline's pass does not
/// know, which are read whole.
#[salsa::tracked(returns(clone))]
fn file_outline_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Option<Arc<Outline>>> {
    answer_or_phase(Owner::Load, || {
        let is_root = || Program::get(db).roots(db).contains(file.path(db));
        let is_shipped = check::file_is_std(db, file) || check::file_is_binding(db, file);
        if !is_shipped || is_root() {
            return None;
        }
        let _span = harness::probe!("file_outline");
        let SourceText::Read(source) = file.text(db) else { return None };
        let outline = outline::outline_read(source)?;
        harness::log!(Level::Debug, "outline.file", outline.entries.len() as u64, source.len() as u64);
        harness::counter!("outline.declarations", outline.entries.len() as u64);
        Some(Arc::new(outline))
    })
}

/// Whether the file has an outline, which no edit inside its declarations changes.
#[salsa::tracked(returns(clone))]
fn is_outlined_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<bool> {
    answer_or_phase(Owner::Load, || file_outline(db, file).is_some())
}

/// The keys of an outlined file's names, sorted, each once, which no edit inside its declarations changes; `None` for a
/// file that is read whole. A name it lacks is answered here and makes no `outline_named` of its own.
#[salsa::tracked(returns(ref))]
fn outline_keys_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Option<Vec<u64>>> {
    let _span = harness::probe!("outline_keys");
    answer_or_phase(Owner::Load, || {
        let outline = file_outline(db, file)?;
        let first_of_each_name = outline.entries.iter().filter(|entry| entry.ordinal == 0);
        let mut keys: Vec<u64> = first_of_each_name.map(|entry| entry.key).collect();
        keys.sort_unstable();
        Some(keys)
    })
}

/// The declarations of one name of an outlined file, by its `outline::name_key`: the part of `scope_declarations` a
/// lookup needs, position-free as that is.
#[salsa::tracked(returns(clone))]
fn outline_named_or_phase(db: &dyn salsa::Database, file: SourceFile, key: u64) -> Kept<Arc<DeclarationTable>> {
    let _span = harness::probe!("outline_named");
    answer_or_phase(Owner::Load, || {
        let Some(outline) = file_outline(db, file) else { return Arc::default() };
        let mut table = DeclarationTable::default();
        for entry in outline.named(key) {
            let declaration = outline_declaration(db, file, entry);
            let name = text_push(&mut table.text, declaration_name(db, declaration));
            // The paths of aliases are read with their declarations, that of a scope pattern's name at its own place.
            let alias = || {
                let syntax = declaration_syntax(db, declaration)?;
                let node = declaration_node(&syntax.tree, SyntaxTree::ROOT)?;
                let mut aliases = aliases_of(&syntax.tree, &syntax.source, node).into_iter().enumerate();
                let place = entry.name[0] - entry.span[0];
                aliases.find(|(_, alias)| !entry.in_pattern || alias.start(&syntax.tree) == place)
            };
            let alias = if entry.kind == DeclarationKind::Alias { alias() } else { None };
            let binding = alias.as_ref().map_or(0, |(binding, _)| *binding as u32);
            let target = alias.map_or(String::new(), |(_, alias)| alias.target);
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
                target: text_push(&mut table.text, &target),
                binding,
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
    })
}

/// The declaration an outline's entry stands for.
pub(crate) fn outline_declaration(db: &dyn salsa::Database, file: SourceFile, entry: &OutlineEntry) -> Declaration {
    let written = if entry.operator { "" } else { outline_text(db, file, entry.name) };
    // Space stands in few names, `Ring . count`, and the others are read where they stand.
    let name = match written.contains(char::is_whitespace) {
        true => Cow::Owned(written.split_whitespace().collect()),
        false => Cow::Borrowed(written),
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
    names_of_parts(db, file, [name, "", ""])
}

/// `names_of` of a name given in parts, `Counter`, `.` and `doubled`, which nothing joins.
pub(crate) fn names_of_parts(db: &dyn salsa::Database, file: SourceFile, parts: [&str; 3]) -> Arc<DeclarationTable> {
    let Some(keys) = outline_keys(db, file) else { return scope_declarations(db, file) };
    let key = outline::name_key(parts.map(str::as_bytes));
    match keys.binary_search(&key) {
        Ok(_) => outline_named(db, file, key),
        Err(_) => Arc::default(),
    }
}

/// The paths of what an outlined file imports and of the names its scope patterns bind, in source order, as
/// `NameEntry::target` writes them; `None` for a statement that does not parse. None of it is noted as read,
/// `name_note`.
pub(crate) fn outlined_imports(db: &dyn salsa::Database, file: SourceFile, outline: &Outline) -> Vec<Option<String>> {
    let mut targets = Vec::new();
    // The names of one scope pattern share its bytes, so the first stands for all.
    for statement in outline.entries.chunk_by(|left, right| left.span == right.span) {
        let first = &statement[0];
        if first.kind != DeclarationKind::Import && !first.in_pattern {
            continue;
        }
        let syntax = declaration_syntax(db, outline_declaration(db, file, first));
        let parsed = syntax.as_ref().and_then(|syntax| {
            let node = declaration_node(&syntax.tree, SyntaxTree::ROOT)?;
            Some((syntax, node, syntax.tree.slot(node, 2)?))
        });
        let Some((syntax, node, value)) = parsed else {
            targets.push(None);
            continue;
        };
        if syntax.tree.kind(value) == NodeKind::ScopeImport && syntax.tree.slot(value, 1).is_some() {
            harness::not_supported("P5");
        }
        if first.kind == DeclarationKind::Alias {
            let aliases = aliases_of(&syntax.tree, &syntax.source, node);
            targets.extend(aliases.into_iter().map(|alias| Some(alias.target)));
            continue;
        }
        targets.push(import_target(&syntax.tree, &syntax.source, value));
    }
    targets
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

/// What a file says of itself without its declarations: its stated name, empty without one, where it stands, its
/// imports, each a decoded path and the bytes of its string, and the paths it embeds.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct FileHead {
    pub scope_name: String,
    pub scope_name_span: [u32; 2],
    pub imports: Vec<(String, [u32; 2])>,
    pub embeds: Vec<String>,
}

pub(crate) fn file_head(db: &dyn salsa::Database, file: SourceFile) -> FileHead {
    if let Some(outline) = file_outline(db, file) {
        // A literal that does not decode names no path, and its one error is the checker's.
        let path = |&string: &[u32; 2]| lang::string_text(outline_text(db, file, string).as_bytes()).ok();
        return FileHead {
            scope_name: outline_text(db, file, outline.scope_name).to_owned(),
            scope_name_span: outline.scope_name,
            imports: outline.imports.iter().filter_map(|string| Some((path(string)?, *string))).collect(),
            embeds: outline.embeds.iter().filter_map(path).collect(),
        };
    }
    let summary = file_summary(db, file);
    FileHead {
        scope_name: summary.scope_name().to_owned(),
        scope_name_span: summary.scope_name_span,
        imports: summary.imports.iter().map(|import| (summary.import_path(import).to_owned(), import.span)).collect(),
        embeds: summary.embeds.clone(),
    }
}

/// What a declaration declares inside itself, with positions in its copy, `file_summary`'s twin one scope further in:
/// the constants of a function's body or a constant's value, R-050, R-210, and its function literals,
/// `literal_is_declared`, and the tags before the declaration and in its signature, R-073, each a constant that no name
/// in the source finds. Asked only of a declaration whose `DeclarationEntry::holds_declarations` says it may have any.
#[salsa::tracked(returns(clone))]
fn body_summary_or_phase(db: &dyn salsa::Database, function: Declaration) -> Kept<Arc<BodySummary>> {
    let _span = harness::probe!("body_summary");
    answer_or_phase(Owner::Names, || {
        let Some(syntax) = declaration_syntax(db, function) else { return Arc::default() };
        let mut summary = body_summary_build(&syntax);
        summary.names.declarations_intern(db, function.file(db), Some(function));
        Arc::new(summary)
    })
}

/// The declaration table of a function's body, `scope_declarations`' twin: its constants by name with their blocks,
/// position-free, so an edit that only moves them leaves what reads their names unexecuted.
#[salsa::tracked(returns(clone))]
fn body_declarations_or_phase(db: &dyn salsa::Database, function: Declaration) -> Kept<Arc<BodyTable>> {
    let _span = harness::probe!("body_declarations");
    answer_or_phase(Owner::Names, || Arc::new(BodyTable::new(&body_summary(db, function))))
}

/// The tags before the declarations of a scope, R-175, which an edit of a body leaves equal. A `#` before an outlined
/// declaration's name may stand in a comment, and then no tag is found.
#[salsa::tracked(returns(clone))]
fn scope_tagged_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<[TagRow]>> {
    let _span = harness::probe!("scope_tagged");
    answer_or_phase(Owner::Names, || {
        let Some(outline) = file_outline(db, file) else {
            let summary = file_summary(db, file);
            let declared = summary.entries.iter().zip(&summary.declarations);
            return meta::tag_rows(db, declared.filter(|(entry, _)| entry.is_tagged).map(|(_, &tagged)| tagged));
        };
        let source = file.text(db).bytes();
        let may_be_tagged = outline.entries.iter().filter(|entry| {
            let before_name = &source[entry.span[0] as usize..entry.name[0] as usize];
            before_name.iter().any(|&byte| char::from(byte) == TAG_NAME_START)
        });
        meta::tag_rows(db, may_be_tagged.map(|entry| outline_declaration(db, file, entry)))
    })
}

/// Which files have a tag of which type, one search for all the sets of a program.
#[salsa::tracked(returns(clone))]
fn tag_types_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<[TagTypeRow]>> {
    let _span = harness::probe!("tag_types");
    answer_or_phase(Owner::Names, || meta::tag_types_find(db))
}

/// The declarations of a file with a tag of one type, by stable symbol.
#[salsa::tracked(returns(clone))]
fn file_tagged_or_phase(db: &dyn salsa::Database, file: SourceFile, tag_type: Type) -> Kept<Arc<TaggedRows>> {
    let _span = harness::probe!("file_tagged");
    answer_or_phase(Owner::Constants, || Arc::new(meta::tagged_rows(db, file, tag_type)))
}

/// The structs of `std/meta` that a description is made of, read once for all of them.
#[salsa::tracked(returns(clone))]
fn reflected_types_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Option<Arc<ReflectedTypes>>> {
    let _span = harness::probe!("reflected_types");
    answer_or_phase(Owner::Constants, || ReflectedTypes::find(db).map(Arc::new))
}

#[salsa::tracked(returns(clone))]
fn file_diagnostics_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<Vec<Diagnostic>>> {
    let _span = harness::probe!("file_diagnostics");
    answer_or_phase(Owner::Load, || {
        match file.text(db) {
            SourceText::Failed(error) => {
                Arc::new(vec![Diagnostic::read_failed(FileId(0), &file.path(db).to_string_lossy(), error)])
            }
            // A declaration that does not parse is reported where the program reads it.
            SourceText::Read(_) if is_outlined(db, file) => Arc::default(),
            SourceText::Read(_) => file_summary(db, file).diagnostics.clone(),
        }
    })
}

#[salsa::tracked(returns(clone))]
fn declaration_syntax_or_phase(
    db: &dyn salsa::Database,
    declaration: Declaration,
) -> Kept<Option<Arc<DeclarationSyntax>>> {
    let _span = harness::probe!("declaration_syntax");
    answer_or_phase(Owner::Load, || {
        if declaration.file(db).is_instance() {
            return declaration_syntax(db, declaration.written(db));
        }
        if let Some(owner) = declaration.owner(db) {
            if check::is_held_constant(db, declaration) {
                return declaration_syntax(db, owner);
            }
            let summary = body_summary(db, owner);
            let entry = summary.names.declared(declaration)?;
            let syntax = declaration_syntax(db, owner)?;
            let mut copy = subtree_copy(&syntax.tree, &syntax.source, entry.node, None);
            if copy.tree.kind(SyntaxTree::ROOT) == NodeKind::Function {
                literal_declare(&mut copy.tree);
            }
            return Some(Arc::new(copy));
        }
        let file = declaration.file(db);
        if let Some(outline) = file_outline(db, file) {
            let [start, end] = outline.find(declaration.signature(db) as u64, declaration.ordinal(db))?.span;
            let source = file.text(db).bytes().get(start as usize..end as usize)?;
            let tree = statement_parse(source)?;
            let source = source.to_vec();
            return Some(Arc::new(DeclarationSyntax {
                source,
                tree,
                fault: SyntaxFault::None,
                is_body_removed: false,
            }));
        }
        let summary = file_summary(db, file);
        let entry = summary.declared(declaration)?;
        let parsed = file_parse(db, file);
        let mut copy = subtree_copy(&parsed.tree, file.text(db).bytes(), entry.node, None);
        if copy.tree.kind(SyntaxTree::ROOT) == NodeKind::Parameter {
            scope_parameter_declare(&mut copy.tree);
        }
        Some(Arc::new(DeclarationSyntax { fault: entry.fault, ..copy }))
    })
}

#[salsa::tracked(returns(clone))]
fn signature_syntax_or_phase(
    db: &dyn salsa::Database,
    declaration: Declaration,
) -> Kept<Option<Arc<DeclarationSyntax>>> {
    let _span = harness::probe!("signature_syntax");
    answer_or_phase(Owner::Load, || {
        if declaration.file(db).is_instance() {
            return signature_syntax(db, declaration.written(db));
        }
        declaration_syntax(db, declaration).map(|syntax| signature_of(&syntax))
    })
}

/// The declaration table of a file's scope, a file being a scope, R-026: its declarations by name, position-free,
/// COMPILER_SPEC, Salsa. Every name lookup of the checker reads it in place of the summary, so an edit that moves
/// declarations without changing them leaves it equal and nothing below it executes, R-381.
#[salsa::tracked(returns(clone))]
fn scope_declarations_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<DeclarationTable>> {
    let _span = harness::probe!("scope_declarations");
    answer_or_phase(Owner::Names, || Arc::new(DeclarationTable::new(&file_summary(db, file))))
}

/// What a query on a circle through the values of a scope's arguments gives, R-229: nothing, since the query of a
/// declaration on the circle reports it, R-198.
fn circle_unanswered<Key, Answer>(db: &dyn salsa::Database, _id: salsa::Id, _key: Key) -> Kept<Answer>
where
    Answer: Default,
{
    interpret::circle_give_up(db);
    cycle_member_answer(db, Answer::default())
}

/// What an alias names once every alias on the way is followed, R-198; the error's silent nothing for one on a cycle or
/// past `check::NEEDS_MAX`. It follows them itself, asking no other alias's.
#[salsa::tracked(returns(clone), cycle_result = alias_target_cyclic)]
fn alias_target_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Found> {
    let _span = harness::probe!("alias_target");
    answer_or_phase(Owner::Names, || check::alias_target_build(db, declaration))
}

/// An alias over an import whose arguments need the alias: its signature reports the cycle, R-198.
fn alias_target_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _declaration: Declaration) -> Kept<Found> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Found::Nothing { silent: true })
}

/// `alias_target` with the names on the way read as written, for an alias of a file as written, `names_as_written`.
#[salsa::tracked(returns(clone), cycle_result = alias_target_cyclic)]
fn alias_as_written_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Found> {
    let _span = harness::probe!("alias_as_written");
    answer_or_phase(Owner::Names, || check::alias_as_written_build(db, declaration))
}

/// The declarations a constant's value or a type's layout needs, in source order, each once, R-198.
#[salsa::tracked(returns(ref))]
fn declaration_needs_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Vec<Declaration>> {
    let _span = harness::probe!("declaration_needs");
    answer_or_phase(Owner::Names, || check::declaration_needs_build(db, declaration))
}

/// `declaration_needs` for one that others may need: none for a declaration that a form of a later phase stops, which
/// its own check reports. Raised here, one such form would end every search for a long row or a cycle in the program.
/// They are those of the declaration in its file as written, and stand in files as written.
pub(crate) fn declaration_needs(db: &dyn salsa::Database, declaration: Declaration) -> &[Declaration] {
    declaration_needs_as_written(db, declaration.written(db))
}

/// `declaration_needs` for a declaration that stands in a file as written already.
pub(crate) fn declaration_needs_as_written(db: &dyn salsa::Database, declaration: Declaration) -> &[Declaration] {
    salsa_ask(|| declaration_needs_or_phase(db, declaration)).as_deref().unwrap_or_default()
}

/// The names of a declared enum's values, sorted, from its syntax alone: a search of what the declarations need meets
/// `Color.red` while the enum's signature waits for that search.
#[salsa::tracked(returns(clone))]
fn enum_value_names_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<[NameId]>> {
    let _span = harness::probe!("enum_value_names");
    answer_or_phase(Owner::Names, || check::enum_value_names_build(db, declaration))
}

/// The names of a function's compile time parameters, `$T` and `T: type`, sorted, from its syntax alone: the needs of
/// what its body declares are read while a signature is, and may be while this one is.
#[salsa::tracked(returns(clone))]
fn compile_time_names_or_phase(db: &dyn salsa::Database, function: Declaration) -> Kept<Arc<[NameId]>> {
    let _span = harness::probe!("compile_time_names");
    answer_or_phase(Owner::Names, || check::compile_time_names_build(db, function))
}

/// Which parameters the program's generic types hold by value, found by one pass over it; asked only for a type that
/// leads to more others than are followed for it alone.
#[salsa::tracked(returns(clone))]
fn generics_held_or_phase(db: &dyn salsa::Database, program: Program) -> Kept<Arc<check::GenericsHeld>> {
    let _span = harness::probe!("generics_held");
    answer_or_phase(Owner::Names, || Arc::new(check::generics_held_build(db, program)))
}

/// The constants, aliases and types that more than `check::NEEDS_MAX` needs follow, or needs without end, found by one
/// pass over the program on no stack of its queries, so it costs what the declarations are, however wide and deep they
/// stand; asked only for a declaration whose needs pass what is followed for it alone.
#[salsa::tracked(returns(clone))]
fn needs_past_or_phase(db: &dyn salsa::Database, program: Program, needs: Needs) -> Kept<Arc<BTreeSet<u32>>> {
    let _span = harness::probe!("needs_past");
    answer_or_phase(Owner::Names, || Arc::new(check::needs_past_build(db, program, needs)))
}

/// Whether the declaration needs itself, needs one that does or needs more than `check::NEEDS_MAX` in a row, so that
/// nothing may compute it. A query that asks another declaration's twin asks this first, and so never nests deeper.
/// Most need nothing, which takes no query of its own.
pub(crate) fn needs_too_long(db: &dyn salsa::Database, declaration: Declaration) -> bool {
    !declaration_needs(db, declaration).is_empty() && need_too_long(db, declaration)
}

/// `needs_too_long` for a need of one that is, which mostly has needs itself and so is not asked for them first.
pub(crate) fn need_too_long(db: &dyn salsa::Database, need: Declaration) -> bool {
    let need = need.written(db);
    answer_or_raise(query_read(|| needs_too_long_or_phase(db, need)))
}

#[salsa::tracked(returns(clone))]
fn needs_too_long_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<bool> {
    let _span = harness::probe!("needs_too_long");
    answer_or_phase(Owner::Names, || check::needs_too_long_build(db, declaration))
}

/// How the types that `growing_types_or_phase` looks for hold themselves, its one key: a query on a circle has one.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, constructor = interned, debug)]
struct GrowthSearch {
    #[returns(copy)]
    held_by: HeldBy,
}

/// The generic types that hold themselves over an ever larger argument, R-311, found by one pass over all of them; asked
/// only for a type whose members grow an argument.
#[salsa::tracked(returns(clone), cycle_result = circle_unanswered)]
fn growing_types_or_phase(db: &dyn salsa::Database, search: GrowthSearch) -> Kept<Arc<GrowingTypes>> {
    let _span = harness::probe!("growing_types");
    answer_or_phase(Owner::Check, || Arc::new(instances::growing_types_build(db, search.held_by(db))))
}

/// The cycles of the constants, aliases and types of the files read whole, R-198, found by one search over all of them;
/// asked only once a declaration cannot be computed.
#[salsa::tracked(returns(clone))]
fn cycles_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<Cycles>> {
    let _span = harness::probe!("cycles");
    answer_or_phase(Owner::Names, || Arc::new(check::cycles_build(db)))
}

/// `cycles` among what a declaration of an outlined file needs, the only ones it can be on, asked once it cannot be
/// computed.
#[salsa::tracked(returns(clone))]
fn outlined_cycles_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<Cycles>> {
    let _span = harness::probe!("outlined_cycles");
    answer_or_phase(Owner::Names, || Arc::new(check::outlined_cycles_build(db, declaration)))
}

/// The program's files by scope path, R-025, asked again only where the set of files changed, and those whose path
/// another has.
#[salsa::tracked(returns(clone))]
fn scope_paths_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<ScopePaths>> {
    let _span = harness::probe!("scope_paths");
    answer_or_phase(Owner::Names, || Arc::new(check::scope_paths_build(db)))
}

/// The scope an import's path names, R-021, a query of its own per path, so a file added to the program or taken from
/// it executes nothing past this for an import that names what it named before.
#[salsa::tracked(returns(clone))]
fn import_scope_or_phase(db: &dyn salsa::Database, _program: Program, path: Arc<str>) -> Kept<Option<ScopeTarget>> {
    let _span = harness::probe!("import_scope");
    answer_or_phase(Owner::Names, || check::import_scope_find(db, &path))
}

/// The scopes a directory's scope holds, R-021, from the stated names of its files and its directories' own names.
#[salsa::tracked(returns(clone))]
fn directory_scopes_or_phase(db: &dyn salsa::Database, directory: SourceDirectory) -> Kept<Arc<DirectoryTable>> {
    let _span = harness::probe!("directory_scopes");
    answer_or_phase(Owner::Names, || Arc::new(check::directory_scopes_build(db, directory)))
}

/// The names a file's scope binds twice or takes from the prelude, R-210, position-free: each diagnostic names its
/// declarations by `declaration_file_id`.
#[salsa::tracked(returns(clone))]
fn scope_diagnostics_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<Vec<Diagnostic>>> {
    let _span = harness::probe!("scope_diagnostics");
    answer_or_phase(Owner::Names, || Arc::new(check::scope_diagnostics_build(db, file)))
}

/// The mistakes of one name of an outlined file, position-free. This and the two below are what the search of the
/// outlined files asks again of every name after each edit, `Database::kept_ask`.
#[salsa::tracked(returns(clone))]
fn name_diagnostics_or_phase(db: &dyn salsa::Database, file: SourceFile, key: u64) -> Kept<Vec<Diagnostic>> {
    let _span = harness::probe!("name_diagnostics");
    answer_or_phase(Owner::Names, || check::name_diagnostics(db, file, &outline_named(db, file, key)))
}

/// What a declaration of an outlined file has wrong beside its signature, in its copy.
#[salsa::tracked(returns(clone))]
fn outlined_diagnostics_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Vec<Diagnostic>> {
    let _span = harness::probe!("outlined_diagnostics");
    answer_or_phase(Owner::Check, || {
        check::constant_or_type_diagnostics(db, declaration, &declaration_signature(db, declaration))
    })
}

/// The error of a declaration of an outlined file that duplicates one above it, in its copy.
#[salsa::tracked(returns(clone))]
fn outlined_duplicate_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Option<Box<Diagnostic>>> {
    let _span = harness::probe!("outlined_duplicate");
    answer_or_phase(Owner::Names, || check::duplicate_error(db, declaration).map(Box::new))
}

/// The names the file's syntax errors could have lost, R-380, and those its patterns bind, which wait for a later phase.
/// It stands apart from `scope_declarations` and is read only by a lookup that found nothing, so what an edit breaks in
/// one declaration re-checks no body that finds its names.
#[salsa::tracked(returns(clone))]
fn names_lost_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<NamesLost>> {
    let _span = harness::probe!("names_lost");
    answer_or_phase(Owner::Names, || {
        // A declaration of an outlined file that does not parse keeps its name.
        if is_outlined(db, file) {
            return Arc::default();
        }
        file_summary(db, file).names_lost.clone()
    })
}

/// What a file's scope line takes, R-238; `None` without parameters. An import asks it, so that an edit of the file's
/// declarations leaves the import's signature unexecuted, R-381.
#[salsa::tracked(returns(clone))]
fn scope_head_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Option<Arc<ScopeHead>>> {
    let _span = harness::probe!("scope_head");
    answer_or_phase(Owner::Names, || check::scope_head_build(db, file))
}

/// The file that an import names under the arguments it sets, R-229, and what is wrong with them. An argument that
/// needs the import it stands in is on a cycle, which the import's signature reports, R-198.
#[salsa::tracked(returns(clone), cycle_result = circle_unanswered)]
fn import_instance_or_phase(db: &dyn salsa::Database, import: Declaration) -> Kept<Arc<ImportInstance>> {
    let _span = harness::probe!("import_instance");
    answer_or_phase(Owner::Constants, || Arc::new(check::import_instance_build(db, import)))
}

/// The first `count` parameters of the scope line that an import sets.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = ImportPrefixId, constructor = interned, debug)]
pub struct ImportPrefix {
    #[returns(copy)]
    pub import: Declaration,
    #[returns(copy)]
    pub count: u32,
}

impl ImportPrefix {
    pub(crate) fn new(db: &dyn salsa::Database, import: Declaration, count: u32) -> Self {
        salsa_ask(|| Self::interned(db, import, count))
    }
}

/// The values an import gives the first parameters of a scope line, for the type of the one behind them.
#[salsa::tracked(returns(clone), cycle_result = circle_unanswered)]
fn import_prefix_or_phase(db: &dyn salsa::Database, prefix: ImportPrefix) -> Kept<Arc<Vec<ScopeArgument>>> {
    let _span = harness::probe!("import_prefix");
    answer_or_phase(Owner::Constants, || Arc::new(check::import_prefix_build(db, prefix)))
}

/// The arguments a file stands under in its symbols, which each function of the file asks for its own.
#[salsa::tracked(returns(clone), cycle_result = circle_unanswered)]
fn arguments_symbol_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<str>> {
    let _span = harness::probe!("arguments_symbol");
    answer_or_phase(Owner::Names, || Arc::from(check::arguments_symbol_build(db, file)))
}

/// The files under the arguments that the program's imports set, R-229; none in a program that sets none.
#[salsa::tracked(returns(clone))]
fn program_scopes_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<ProgramScopes>> {
    let _span = harness::probe!("program_scopes");
    answer_or_phase(Owner::Names, || Arc::new(check::program_scopes_build(db)))
}

/// The imports that give a `@single` scope a second set of arguments, R-229.
#[salsa::tracked(returns(clone))]
fn singles_broken_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<Vec<SingleBroken>>> {
    let _span = harness::probe!("singles_broken");
    answer_or_phase(Owner::Names, || Arc::new(check::singles_broken_build(db)))
}

/// The files a command names, in its order.
pub(crate) fn program_roots(db: &dyn salsa::Database) -> Vec<SourceFile> {
    let program = Program::get(db);
    let files = program.files(db);
    let file_at =
        |path: &PathBuf| files.binary_search_by(|file| file.path(db).cmp(path)).ok().map(|index| files[index]);
    program.roots(db).iter().filter_map(file_at).collect()
}

/// The prelude, `language/core.nl`, when the program holds it, R-258, found once per file set.
#[salsa::tracked(returns(clone))]
fn prelude_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Option<SourceFile>> {
    let _span = harness::probe!("prelude");
    answer_or_phase(Owner::Names, || check::prelude_find(db))
}

/// The language items of `std`'s `@lang` marks, from syntax alone, R-401.
#[salsa::tracked(returns(clone))]
fn language_items_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<LanguageItems>> {
    let _span = harness::probe!("language_items");
    answer_or_phase(Owner::Names, || Arc::new(check::language_items_build(db)))
}

/// The type of one field that `std.Context` declares, so a program reads of `std` what stands behind the fields it names.
#[salsa::tracked(returns(clone), cycle_result = context_field_type_cyclic)]
fn context_field_type_or_phase(db: &dyn salsa::Database, context: Declaration, index: u32) -> Kept<Type> {
    let _span = harness::probe!("context_field_type");
    answer_or_phase(Owner::Names, || check::field_type_read(db, context, index))
}

fn context_field_type_cyclic(db: &dyn salsa::Database, _: salsa::Id, _: Declaration, _: u32) -> Kept<Type> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Type::ERROR)
}

/// The declaration of one language item, a query of its own per name, so a file of `std` that joins the program or
/// leaves it, with items of its own, executes nothing past this for a query that asks an item it leaves as it was.
#[salsa::tracked(returns(clone))]
fn language_item_or_phase(
    db: &dyn salsa::Database,
    _program: Program,
    name: &'static str,
) -> Kept<Option<Declaration>> {
    let _span = harness::probe!("language_item");
    answer_or_phase(Owner::Names, || {
        let item = language_items(db).first(name)?;
        // One of the prelude is every program's; one of another file is read by the program whose check asks for it.
        let file = item.file(db);
        if prelude(db) != Some(file) && is_outlined(db, file) {
            name_note(db, file, item.signature(db) as u64);
        }
        Some(item)
    })
}

/// Whether the parameters of the type `declaration` wait for a later phase, so that no value is of it yet.
pub(crate) fn type_parameters_wait(db: &dyn salsa::Database, declaration: Declaration) -> bool {
    query_read(|| type_parameters_or_phase(db, declaration)).is_err()
}

/// `language_item_or_phase` as other code asks it.
pub(crate) fn language_item(db: &dyn salsa::Database, name: &'static str) -> Option<Declaration> {
    language_item_of(db, Program::get(db), name)
}

/// Whether a declaration is any language item, a query of its own as `language_item_or_phase` is.
#[salsa::tracked(returns(clone))]
fn is_language_item_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<bool> {
    let _span = harness::probe!("is_language_item");
    answer_or_phase(Owner::Names, || language_items(db).holds(declaration))
}

/// Reads the declaration's `signature_syntax`, the `scope_declarations` of the scopes its names reach, the language
/// items and the signatures of the imports and constants it names, nothing positioned, R-381. A constant on a cycle
/// has the error's signature, wherever the cycle was entered, and its `body_check` says so, R-198.
#[salsa::tracked(returns(clone), cycle_result = declaration_signature_cyclic)]
fn declaration_signature_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<Signature>> {
    let _span = harness::probe!("declaration_signature");
    Subject::Signature(declaration).query_run(db, signature_cyclic, || {
        answer_or_phase(Owner::Check, || declaration_signature_build(db, declaration))
    })
}

pub(crate) fn declaration_signature_build(db: &dyn salsa::Database, declaration: Declaration) -> Arc<Signature> {
    let template = template(db, declaration);
    code_macro_refuse(template.as_deref());
    match template.as_deref() {
        None | Some(Template { fault: Some(Fault::Later(_) | Fault::Function), .. }) => {}
        // A template has no code of its own: a use's copy is what the checker types, R-268.
        Some(_) => {
            let diagnostics = expand::template_diagnostics(db, declaration);
            return Arc::new(Signature { kind: SignatureKind::Skipped, diagnostics, ..Signature::error() });
        }
    }
    Arc::new(check::signature_build(db, declaration))
}

fn signature_cyclic() -> Signature {
    Signature { is_cyclic: true, ..Signature::error() }
}

/// Gives the answer of a member of a cycle, which runs again in each revision, R-198. A check that an edit stops may have
/// ended the cycle's first query and not the others: were that one's answer taken as unchanged, the others would run
/// again outside the cycle and give what stands in none.
fn cycle_member_answer<Answer>(db: &dyn salsa::Database, answer: Answer) -> Kept<Answer> {
    db.report_untracked_read();
    in_revision(answer)
}

pub(crate) fn in_revision<Answer>(answer: Answer) -> Kept<Answer> {
    Err(Unkept::InRevision(InRevision(answer)))
}

fn declaration_signature_cyclic(db: &dyn salsa::Database, _: salsa::Id, _: Declaration) -> Kept<Arc<Signature>> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Arc::new(signature_cyclic()))
}

/// The compile time parameters of a struct or union and what they require, R-051, from its syntax alone, so a type may
/// name itself over its own parameters.
#[salsa::tracked(returns(clone), cycle_result = circle_unanswered)]
fn type_parameters_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<TypeParameters>> {
    let _span = harness::probe!("type_parameters");
    answer_or_phase(Owner::Check, || Arc::new(check::type_parameters_build(db, declaration)))
}

/// The signature with which the distinct type `distinct` inherits `function` of its base, R-033.
#[salsa::tracked(returns(clone))]
fn inherited_signature_or_phase(
    db: &dyn salsa::Database,
    distinct: Declaration,
    function: Declaration,
) -> Kept<Arc<Signature>> {
    let _span = harness::probe!("inherited_signature");
    answer_or_phase(Owner::Check, || Arc::new(check::inherited_signature_build(db, distinct, function)))
}

/// The attached functions and free operators of one file read whole by their names, from syntax alone, R-185; the edit
/// path asks for no other file's than `file_operators` does.
#[salsa::tracked(returns(clone))]
fn file_attachments_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<Attachments>> {
    let _span = harness::probe!("file_attachments");
    answer_or_phase(Owner::Names, || check::attachments_build(db, file))
}

/// The files a file imports directly, R-222, which a use of an attached function or an operator asks.
#[salsa::tracked(returns(clone))]
fn file_imports_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Option<Arc<[ImportedFile]>>> {
    let _span = harness::probe!("file_imports");
    answer_or_phase(Owner::Names, || check::imported_files_shared(db, file))
}

/// The functions the outlined files attach under one name, by `outline::name_key` of the whole of it, in file and source
/// order; `file_attachments` for the files that are read name by name.
#[salsa::tracked(returns(clone))]
fn outlined_attached_or_phase(db: &dyn salsa::Database, program: Program, key: u64) -> Kept<Arc<Vec<Attached>>> {
    let _span = harness::probe!("outlined_attached", program.files(db).len() as u64);
    answer_or_phase(Owner::Names, || Arc::new(check::outlined_attached_build(db, key)))
}

/// The first attached declaration without a value that makes a struct a shape, R-223; `None` for one with values, and
/// for one whose attached signature needs a body that holds a literal of the struct, which the cycle's error names,
/// R-198.
#[salsa::tracked(returns(clone), cycle_result = shape_requirement_cyclic)]
pub(crate) fn shape_requirement_or_phase(db: &dyn salsa::Database, shape: Declaration) -> Kept<Option<Declaration>> {
    let _span = harness::probe!("shape_requirement");
    answer_or_phase(Owner::Check, || check::shape_requirement_build(db, shape))
}

fn shape_requirement_cyclic(db: &dyn salsa::Database, _: salsa::Id, _: Declaration) -> Kept<Option<Declaration>> {
    cycle_member_answer(db, None)
}

/// The types a shape states for its constants, R-223, which each read of `T.bits` under a clause looks in. A circle
/// through one of their signatures states none, and that signature has the error, R-198.
#[salsa::tracked(returns(clone), cycle_result = shape_constant_types_cyclic)]
fn shape_constant_types_or_phase(db: &dyn salsa::Database, shape: Declaration) -> Kept<Arc<[StatedConstant]>> {
    let _span = harness::probe!("shape_constant_types");
    answer_or_phase(Owner::Check, || check::shape_constant_types_build(db, shape))
}

fn shape_constant_types_cyclic(db: &dyn salsa::Database, _: salsa::Id, _: Declaration) -> Kept<Arc<[StatedConstant]>> {
    cycle_member_answer(db, Arc::default())
}

/// The functions the file of a shape attaches to it, what it requires of a type among them, R-223, by name.
#[salsa::tracked(returns(clone))]
fn shape_functions_or_phase(db: &dyn salsa::Database, shape: Declaration) -> Kept<Arc<Vec<(Declaration, String)>>> {
    let _span = harness::probe!("shape_functions");
    answer_or_phase(Owner::Check, || Arc::new(check::shape_functions_build(db, shape)))
}

/// The layout of a declared type, R-330, the memo of `layout::type_layout`, whose other types need none. A type that
/// holds itself by value has `LayoutKind::Cyclic`, wherever the cycle was entered, R-198.
#[salsa::tracked(returns(clone), cycle_result = declaration_layout_cyclic)]
fn declaration_layout_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<Arc<TypeLayout>> {
    let _span = harness::probe!("declaration_layout");
    harness::counter!("check.layouts", 1);
    Subject::Layout(instance).query_run(db, TypeLayout::cyclic, || {
        answer_or_phase(Owner::Layout, || Arc::new(layout::declaration_layout_build(db, instance)))
    })
}

fn declaration_layout_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _instance: Instance) -> Kept<Arc<TypeLayout>> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Arc::new(TypeLayout::cyclic()))
}

/// The indices of a union's variants in the order of their names, for `check::patterns::variant_find`.
#[salsa::tracked(returns(clone))]
fn variant_order_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<[u32]>> {
    let _span = harness::probe!("variant_order");
    answer_or_phase(Owner::Check, || check::variant_order_build(db, declaration))
}

/// The macros a file calls by a name of its own or of a scope it binds, R-255, which most files have none of: what an
/// expansion asks of its calls, so that no other declaration of the file or of its imports expands it again.
#[salsa::tracked(returns(clone))]
fn macro_names_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<MacroNames>> {
    let _span = harness::probe!("macro_names");
    answer_or_phase(Owner::Names, || Arc::new(check::macro_names_build(db, file)))
}

/// A path by which a file calls what may be a macro.
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, constructor = interned, debug)]
pub struct MacroCall {
    #[returns(copy)]
    pub file: SourceFile,
    #[returns(deref)]
    pub path: String,
}

impl MacroCall {
    pub(crate) fn new(db: &dyn salsa::Database, file: SourceFile, path: &str) -> Self {
        salsa_ask(|| Self::interned(db, file, path))
    }
}

/// The macro a file calls by a path that `macro_names` does not hold: a longer one, `std.io.println`, and one into an
/// outlined file, whose declarations are read by name.
#[salsa::tracked(returns(clone), cycle_result = circle_unanswered)]
fn macro_at_or_phase(db: &dyn salsa::Database, call: MacroCall) -> Kept<Option<Declaration>> {
    let _span = harness::probe!("macro_at");
    answer_or_phase(Owner::Names, || check::macro_at_build(db, call.file(db), call.path(db)))
}

/// The declaration as a template, R-268, `None` for any but a free operator's function and one returning `meta.Code`.
/// What reads it found its name.
#[salsa::tracked(returns(clone))]
fn template_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Option<Arc<Template>>> {
    let _span = harness::probe!("template");
    answer_or_phase(Owner::Expand, || {
        let file = declaration.file(db);
        if is_outlined(db, file) {
            name_note(db, file, declaration.signature(db) as u64);
        }
        expand::template_read(db, declaration).map(Arc::new)
    })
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
    template(db, declaration).is_some_and(|template| !matches!(template.fault, Some(Fault::Later(_) | Fault::Function)))
}

/// The templates a template's own quote expands through and what is wrong with its forms.
#[salsa::tracked(returns(clone))]
fn template_needs_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<TemplateNeeds>> {
    let _span = harness::probe!("template_needs");
    answer_or_phase(Owner::Expand, || Arc::new(expand::template_needs_build(db, declaration)))
}

/// The templates of the program's files read whole that need themselves, R-198, or one that does.
#[salsa::tracked(returns(clone))]
fn template_cycles_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<TemplateCycles>> {
    let _span = harness::probe!("template_cycles");
    answer_or_phase(Owner::Expand, || Arc::new(expand::template_cycles_build(db)))
}

/// Whether a template needs itself, apart from every other, so that an edit of one spares the uses of the rest.
#[salsa::tracked(returns(clone))]
fn template_cycle_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<TemplateCycle>> {
    let _span = harness::probe!("template_cycle");
    answer_or_phase(Owner::Expand, || {
        Arc::new(match is_outlined(db, declaration.file(db)) {
            true => expand::outlined_cycle_build(db, declaration),
            // The file under arguments writes the same templates.
            false => template_cycles(db).of(declaration.written(db)),
        })
    })
}

/// The names the patterns of a file's declarations declare, sorted.
#[salsa::tracked(returns(ref))]
fn destructured_names_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Vec<Vec<u8>>> {
    let _span = harness::probe!("destructured_names");
    answer_or_phase(Owner::Expand, || expand::destructured_names_build(db, file))
}

/// The free operators of `language/core`, which every file sees.
#[salsa::tracked(returns(clone))]
fn prelude_templates_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<TemplateTable>> {
    let _span = harness::probe!("prelude_templates");
    answer_or_phase(Owner::Expand, || Arc::new(expand::prelude_templates_build(db)))
}

/// The free operators a file sees, R-192.
#[salsa::tracked(returns(clone))]
fn template_table_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<TemplateTable>> {
    let _span = harness::probe!("template_table");
    answer_or_phase(Owner::Expand, || expand::template_table_build(db, file))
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
fn template_copy_or_phase(db: &dyn salsa::Database, copy: TemplateCopyId) -> Kept<Arc<TemplateCopy>> {
    let _span = harness::probe!("template_copy");
    answer_or_phase(Owner::Expand, || {
        COPIES_MADE.with(|made| made.set(made.get() + 1));
        let Some(template) = template(db, copy.template(db)) else {
            panic!("a template copy is interned for a declaration that is a template");
        };
        let declaration = copy.template(db);
        let needs = template.holds_uses.then(|| template_needs(db, declaration));
        let patterns = needs.as_ref().map_or(&[][..], |needs| &needs.patterns);
        Arc::new(expand::template_copy_build(declaration, &template, patterns, copy.shape(db)))
    })
}

/// The uses of templates in a declaration and their diagnostics, COMPILER_SPEC, Expansion: what an expansion keeps,
/// the core tree being written again for each reader by `expand::expanded_build`.
#[salsa::tracked(returns(clone), cycle_result = expansion_cyclic)]
fn expansion_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Option<Arc<Expansion>>> {
    let _span = harness::probe!("expansion");
    answer_or_phase(Owner::Expand, || {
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
    })
}

/// A declaration whose expansion needs the scope of a macro that its own value gives: its uses stay as written.
fn expansion_cyclic(
    db: &dyn salsa::Database,
    _id: salsa::Id,
    _declaration: Declaration,
) -> Kept<Option<Arc<Expansion>>> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Some(Arc::new(Expansion { incomplete: true, ..Expansion::default() })))
}

/// The operator declarations of one file by symbol and owner, from names alone, so that it needs no constant, R-198: a
/// use reads those of `language/core` and of the scopes declaring its operands' types, never the program's, so the edit
/// path asks no whole-program query, COMPILER_SPEC, Incremental model and queries.
#[salsa::tracked(returns(clone), cycle_result = circle_unanswered)]
fn file_operators_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<Operators>> {
    let _span = harness::probe!("file_operators");
    answer_or_phase(Owner::Fold, || Arc::new(check::operators_build(db, file)))
}

/// The groups and operator heads a file declares, from its declarations' copies: the firewall that keeps an edit
/// changing neither from `precedence_table`, R-269.
#[salsa::tracked(returns(clone))]
fn file_precedence_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<FilePrecedence>> {
    let _span = harness::probe!("file_precedence");
    answer_or_phase(Owner::Fold, || Arc::new(precedence::file_precedence_build(db, file)))
}

/// The program's graph of precedence groups and each operator symbol's group, from syntax alone, R-269.
#[salsa::tracked(returns(clone))]
fn precedence_table_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<PrecedenceTable>> {
    let _span = harness::probe!("precedence_table");
    answer_or_phase(Owner::Fold, || Arc::new(precedence::precedence_table_build(db)))
}

/// What the table says of a few operators, a query of its own per set of them, so an operator or a group that joins the
/// program or leaves it executes nothing past this for the chains that name none of it.
#[salsa::tracked(returns(clone))]
fn precedence_part_or_phase(
    db: &dyn salsa::Database,
    _program: Program,
    operators: Vec<u64>,
) -> Kept<Option<Arc<PrecedenceTable>>> {
    let _span = harness::probe!("precedence_part");
    answer_or_phase(Owner::Fold, || precedence_table(db).part(&operators).map(Arc::new))
}

/// The declaration's operator chains folded by the table, R-269; none once its file no longer declares it. It reads the
/// whole table, since what reads this query is executed again only where the declaration's own fold changed.
#[salsa::tracked(returns(clone))]
fn expression_fold_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<FoldedChains>> {
    let _span = harness::probe!("expression_fold");
    answer_or_phase(Owner::Fold, || {
        if declaration.file(db).is_instance() {
            return expression_fold(db, declaration.written(db));
        }
        let Some(syntax) = declaration_syntax(db, declaration) else { return Arc::default() };
        let folded = precedence::chains_fold(&syntax, &precedence_table(db));
        precedence::table_mistakes_note(db, &syntax, &folded);
        Arc::new(folded)
    })
}

/// An instance's check meets itself where a constant it reads or a `requires` of what it calls evaluates it, R-198.
#[salsa::tracked(returns(clone), cycle_result = body_check_cyclic)]
pub(crate) fn body_check_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<Arc<CheckedBody>> {
    let _span = harness::probe!("body_check");
    Subject::Body(instance).query_run(db, check_cyclic, || {
        answer_or_phase(Owner::Check, || Arc::new(check::body_check_build(db, instance)))
    })
}

fn check_cyclic() -> CheckedBody {
    CheckedBody { is_cyclic: true, ..CheckedBody::refused(Vec::new()) }
}

fn body_check_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _instance: Instance) -> Kept<Arc<CheckedBody>> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Arc::new(check_cyclic()))
}

/// The body code is generated for: `body_check`'s without the arms of a `switch` over a compile time constant that
/// never run, R-197. It evaluates those constants, so no evaluation may ask for it.
#[salsa::tracked(returns(clone))]
fn live_body_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<Arc<CheckedBody>> {
    let _span = harness::probe!("live_body");
    answer_or_phase(Owner::Check, || check::live_body_build(db, body_check(db, instance)))
}

/// The body of a constant whose value is no number, boolean, string or name, R-070. A constant without a type takes it
/// from here, so one whose value needs its own type is on a cycle, R-198, which its `body_check` reports.
#[salsa::tracked(returns(clone), cycle_result = constant_body_cyclic)]
fn constant_body_or_phase(db: &dyn salsa::Database, constant: Declaration) -> Kept<Arc<CheckedBody>> {
    let _span = harness::probe!("constant_body");
    answer_or_phase(Owner::Check, || {
        let body = check::constant_body_build(db, constant, Seen::NOTHING);
        harness::counter!("check.constants", 1);
        Arc::new(body)
    })
}

fn constant_body_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _constant: Declaration) -> Kept<Arc<CheckedBody>> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Arc::new(CheckedBody::refused(Vec::new())))
}

/// What breaks a rule of shaders in the code an entry reaches, R-091. An entry that reads its own SPIR-V meets itself
/// here and in `shader_code`, which the check of the constant that holds it reports, R-198.
#[salsa::tracked(returns(clone), cycle_result = shader_diagnostics_cyclic)]
fn shader_diagnostics_or_phase(db: &dyn salsa::Database, entry: Declaration) -> Kept<Arc<Vec<Diagnostic>>> {
    let _span = harness::probe!("shader_diagnostics");
    answer_or_phase(Owner::Check, || Arc::new(check::shader_diagnostics_build(db, entry)))
}

fn shader_diagnostics_cyclic(db: &dyn salsa::Database, _: salsa::Id, _: Declaration) -> Kept<Arc<Vec<Diagnostic>>> {
    cycle_member_answer(db, Arc::default())
}

/// The SPIR-V of an entry, the value of `gpu.spirv`, R-093.
#[salsa::tracked(returns(clone), cycle_result = shader_code_cyclic)]
fn shader_code_or_phase(db: &dyn salsa::Database, entry: Declaration) -> Kept<check::ShaderCode> {
    let _span = harness::probe!("shader_code");
    answer_or_phase(Owner::Check, || {
        let compiler = InstalledShaderCompiler::get(db).compiler(db);
        check::shader_code_build(db, *compiler, entry)
    })
}

fn shader_code_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _entry: Declaration) -> Kept<check::ShaderCode> {
    cycle_member_answer(db, check::ShaderCode::Broken)
}

/// Every name a declaration writes with what the checker resolved it to, and every type it gave, R-340; asked by a
/// query or the language server alone, never by a check.
#[salsa::tracked(returns(clone))]
fn declaration_names_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<Arc<DeclarationNames>> {
    let _span = harness::probe!("declaration_names");
    answer_or_phase(Owner::Names, || Arc::new(query::names_build(db, declaration)))
}

/// Whether a declaration of a file that parsed may lower: it duplicates none above it. A query of its own, so another
/// declaration's new name or signature executes no `function_code` but its dependants'.
#[salsa::tracked(returns(clone), cycle_result = declaration_lowers_cyclic)]
fn declaration_lowers_or_phase(db: &dyn salsa::Database, declaration: Declaration) -> Kept<bool> {
    let _span = harness::probe!("declaration_lowers");
    answer_or_phase(Owner::Check, || check::function_duplicated(db, declaration).is_none())
}

/// A function above it of its name may need a constant that it computes, R-198.
fn declaration_lowers_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _declaration: Declaration) -> Kept<bool> {
    cycle_member_answer(db, false)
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
#[salsa::interned(unsafe(no_lifetime), revisions = usize::MAX, id = InvocationId, constructor = interned, debug)]
pub struct Invocation {
    #[returns(clone)]
    pub instance: Instance,
    #[returns(ref)]
    pub arguments: interpret::Value,
}

impl Invocation {
    fn new(db: &dyn salsa::Database, instance: Instance, arguments: interpret::Value) -> Self {
        salsa_ask(|| Self::interned(db, instance, arguments))
    }
}

/// What a function is to the interpreter: the bytecode of its body, position-free as the body is.
#[salsa::tracked(returns(clone), cycle_result = function_bytecode_cyclic)]
fn function_bytecode_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<interpret::Code> {
    let _span = harness::probe!("function_bytecode");
    answer_or_phase(Owner::Constants, || function_bytecode_build(db, instance))
}

fn function_bytecode_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _instance: Instance) -> Kept<interpret::Code> {
    cycle_member_answer(db, interpret::Code::Broken)
}

fn function_bytecode_build(db: &dyn salsa::Database, instance: Instance) -> interpret::Code {
    // The walk over the program's instances reports it, so that no evaluation goes on over ever larger types.
    if instances::arguments_nest_past(db, instance.arguments(db)) {
        return interpret::Code::Broken;
    }
    match check::given_value(db, instance) {
        Some(Ok(given)) => {
            let reads_tagged = check::is_tagged_set(db, instance.declaration(db));
            let evaluation = Evaluation { outcome: Ok(given), steps: 0, bytes: 0, reads_tagged };
            return interpret::Code::Constant(Arc::new(evaluation));
        }
        Some(Err(())) => return interpret::Code::Broken,
        None => {}
    }
    let signature = declaration_signature(db, instance.declaration(db));
    match signature.function().map(|function| &function.implementation) {
        Some(check::Implementation::CImport { .. }) => interpret::Code::Foreign,
        Some(check::Implementation::Intrinsic(intrinsic)) => {
            interpret::Code::Bytecode(Arc::new(Bytecode::of_intrinsic(*intrinsic)))
        }
        _ => {
            let Some(input) = check::function_input_build(db, instance) else {
                let waits_for = body_check(db, instance).waits_for;
                return waits_for.map_or(interpret::Code::Broken, interpret::Code::Awaits);
            };
            let bytecode = interpret::bytecode_build(db, &input);
            harness::counter!("interpret.instructions", bytecode.instructions.len() as u64);
            interpret::Code::Bytecode(Arc::new(bytecode))
        }
    }
}

/// What a top level evaluation gave under the build's budgets, R-080. A cancelled one unwinds and is never held,
/// R-081.
#[salsa::tracked(returns(clone))]
fn evaluation_or_phase(db: &dyn salsa::Database, invocation: Invocation) -> Kept<Arc<Evaluation>> {
    let _span = harness::probe!("evaluation");
    answer_or_phase(Owner::Constants, || {
        let (instance, arguments) = (invocation.instance(db), invocation.arguments(db));
        Arc::new(interpret::evaluate(db, &FunctionsForCall { db }, instance, arguments, Limits::BUILD))
    })
}

/// What a constant's own evaluation gave, under a budget of its own, R-070, R-080: a constant that reads it takes the
/// value and is charged its bytes alone. A read of a constant nobody asked for yet asks from inside the evaluation, so
/// `constants_failed` asks for the program's in an order that nests none; a cycle, which it never asks for, gives none
/// a value wherever it is entered, R-198.
#[salsa::tracked(returns(clone), cycle_result = constant_value_cyclic)]
pub(crate) fn constant_value_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<Arc<Evaluation>> {
    let _span = harness::probe!("constant_value");
    Subject::Value(instance).query_run(db, constant_order::evaluation_cyclic, || {
        answer_or_phase(Owner::Constants, || Arc::new(constant_order::constant_value_build(db, instance)))
    })
}

/// `constant_value` for a count in a signature, R-070, and a condition in a body, R-197, which are read before
/// `constants_failed` has asked for any constant in its order: it nests none in another along the constants whose
/// values it reads, however many they are.
#[salsa::tracked(returns(clone), cycle_result = constant_value_cyclic)]
fn constant_count_value_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<Arc<Evaluation>> {
    let _span = harness::probe!("constant_count_value");
    answer_or_phase(Owner::Constants, || constant_order::constant_evaluate(db, instance))
}

fn constant_value_cyclic(db: &dyn salsa::Database, _id: salsa::Id, _instance: Instance) -> Kept<Arc<Evaluation>> {
    interpret::circle_give_up(db);
    cycle_member_answer(db, Arc::new(constant_order::evaluation_cyclic()))
}

/// A constant's value as the read-only data a function that reads it lowers to, R-070; `None` for one without a value.
#[salsa::tracked(returns(clone))]
fn constant_data_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<Option<Arc<ConstantData>>> {
    let _span = harness::probe!("constant_data");
    answer_or_phase(Owner::Constants, || {
        let written = check::constant_type(db, instance)?;
        let evaluation = constant_value(db, instance);
        let value = evaluation.outcome.as_ref().ok()?;
        let align = layout::type_layout(db, written).align;
        let data = ConstantData::new(value, align, |named, text| check::named_symbol_write(db, named, text));
        harness::counter!("interpret.constant_bytes", data.bytes.len() as u64);
        Some(Arc::new(data))
    })
}

/// Whether a function is an index operator of `std` that reaches a trap, whose body the lowering puts in the place of a
/// call from outside `std`, R-121.
#[salsa::tracked(returns(clone))]
fn is_index_trapping_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<bool> {
    answer_or_phase(Owner::Check, || check::index_reaches_trap(db, instance))
}

/// The input of an `is_index_trapping` operator, which every function that indexes by it shares.
#[salsa::tracked(returns(clone))]
fn index_input_or_phase(db: &dyn salsa::Database, operator: Instance) -> Kept<Option<Arc<FunctionInput>>> {
    let _span = harness::probe!("index_input");
    answer_or_phase(Owner::Check, || check::index_input_build(db, operator).map(Arc::new))
}

/// The evaluation of a constant under a build's limits, not begun yet.
pub(crate) fn constant_run<'run>(
    db: &'run dyn salsa::Database,
    functions: &'run dyn Functions,
    instance: Instance,
) -> ConstantRun<'run> {
    let written = check::constant_type(db, instance).expect("a constant whose value a body gives");
    ConstantRun::new(db, functions, instance, function_bytecode(db, instance), written, Limits::BUILD)
}

/// The program's constants without a value, once every constant was asked for.
#[salsa::tracked(returns(clone))]
fn constants_failed_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<ConstantFailures>> {
    let _span = harness::probe!("constants_failed");
    answer_or_phase(Owner::Constants, || Arc::new(constant_order::program_constants_evaluate(db)))
}

/// `constants_failed` among the constants that stand in one file and those they reach, so that an edit asks nothing of
/// a file its constants do not reach, R-016.
#[salsa::tracked(returns(clone))]
fn file_constants_failed_or_phase(db: &dyn salsa::Database, file: SourceFile) -> Kept<Arc<ConstantFailures>> {
    let _span = harness::probe!("file_constants_failed");
    answer_or_phase(Owner::Constants, || Arc::new(constant_order::file_constants_evaluate(db, file)))
}

/// The program's functions and constants, each through its query, for the evaluation of a call, which no constant's evaluation asks for, so that it may ask for all of them.
struct FunctionsForCall<'database> {
    db: &'database dyn salsa::Database,
}

impl Functions for FunctionsForCall<'_> {
    fn code(&self, instance: Instance) -> interpret::Code {
        if !check::is_constant(self.db, instance.declaration(self.db)) {
            return function_bytecode(self.db, instance);
        }
        constant_code(program_constant_value(self.db, instance))
    }
}

/// A constant's evaluation after those of all the constants it reads.
fn program_constant_value(db: &dyn salsa::Database, constant: Instance) -> Arc<Evaluation> {
    if let Some(failed) = constants_failed(db).evaluation_of(constant) {
        return Arc::clone(failed);
    }
    constant_value(db, constant)
}

pub(crate) fn constant_code(evaluation: Arc<Evaluation>) -> interpret::Code {
    if evaluation.outcome.is_err() {
        return interpret::Code::Broken;
    }
    interpret::Code::Constant(evaluation)
}

/// Where the declaration's copy starts in its file. A query that asks runs again for each edit above the declaration.
pub(crate) fn declaration_start(db: &dyn salsa::Database, declaration: Declaration) -> Option<u32> {
    match declaration.owner(db) {
        Some(owner) if check::is_held_constant(db, declaration) => declaration_start(db, owner),
        Some(owner) => {
            let start = body_summary(db, owner).names.declared(declaration)?.start;
            Some(declaration_start(db, owner)? + start)
        }
        None => {
            let file = declaration.file(db);
            match file_outline(db, file) {
                Some(outline) => {
                    let found = outline.find(declaration.signature(db) as u64, declaration.ordinal(db));
                    found.map(|entry| entry.span[0])
                }
                None => file_summary(db, file).declared(declaration).map(|entry| entry.start),
            }
        }
    }
}

/// Notes the language items of the prelude as read, which every program's are.
fn items_read(db: &dyn salsa::Database, file: SourceFile, outline: &Outline) {
    if prelude(db) == Some(file) {
        for &index in &outline.marked {
            outline_named(db, file, outline.entries[index as usize].key);
        }
    }
}

/// Folds the chains of a declaration of a file read whole, which its file's report does whether or not a body gets to
/// them: one of a generic function that nothing calls waits for a mistake of `std/` all the same.
fn chains_ask(db: &dyn salsa::Database, placed: PlacedDeclaration) {
    if placed.has_chains && !check::file_broken(db, placed.declaration.file(db)) {
        expression_fold(db, placed.declaration);
    }
}

/// Asks all a check of the program reads: the files read whole, what the language items name and the functions reached.
#[salsa::tracked(returns(clone))]
fn program_read_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<()> {
    answer_or_phase(Owner::Check, || {
        precedence_table(db);
        for &file in check::scopes_all(db).iter() {
            if let Some(outline) = file_outline(db, file) {
                items_read(db, file, &outline);
                continue;
            }
            scope_diagnostics(db, file);
            for placed in declarations_placed(db, file) {
                chains_ask(db, placed);
                let signature = declaration_signature(db, placed.declaration);
                check::clause_diagnostics(db, &signature);
                if !placed.is_bodiless || signature.is_cyclic {
                    body_check(db, Instance::of(db, placed.declaration));
                }
            }
        }
        for &(_, instance) in &program_instances(db).reached {
            body_check(db, instance);
        }
    })
}

/// The instances with arguments that the program's functions reach, each with the file of the function that reaches it
/// first, in path and source order, COMPILER_SPEC, Code generation.
#[salsa::tracked(returns(clone))]
fn program_instances_or_phase(db: &dyn salsa::Database, _program: Program) -> Kept<Arc<ProgramInstances>> {
    let _span = harness::probe!("program_instances");
    answer_or_phase(Owner::Check, || {
        let found =
            instances::program_instances_build(db, |instance| Some(answer_or_raise(reached_body(db, instance))));
        harness::counter!("check.instances", found.reached.len() as u64);
        Arc::new(found)
    })
}

/// The body of an instance the program reaches, without the arms that never run, R-197, or the phase that stops it.
pub(crate) fn reached_body(db: &dyn salsa::Database, instance: Instance) -> Asked<Arc<CheckedBody>> {
    // A body that waits for a phase keeps it, and no second query raises it to keep it once more.
    query_read(|| body_check_or_phase(db, instance))?;
    query_read(|| live_body_or_phase(db, instance))
}

/// The hash and the stack of the function's lowered code, `None` for an instance that lowers to no function or when
/// no lowering is installed, as on the check-only path.
#[salsa::tracked(returns(clone))]
fn function_code_or_phase(db: &dyn salsa::Database, instance: Instance) -> Kept<Option<FunctionCode>> {
    let _span = harness::probe!("function_code");
    answer_or_phase(Owner::Check, || {
        let hash = (*CodeHasher::get(db).hash(db))?;
        check::function_input_lowered(db, instance).map(|input| hash(&input))
    })
}

/// The trees `file_parse` holds across every handle of one database: how many and their bytes now, and the peak of
/// each since the database began.
#[derive(Debug, Default)]
struct TreeCount {
    held: AtomicU64,
    bytes: AtomicU64,
    held_peak: AtomicU64,
    bytes_peak: AtomicU64,
    evicted_cap: u64,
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
pub(crate) struct HeldTree {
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

    pub(crate) fn tree(&self) -> &SyntaxTree {
        &self.tree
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
/// writer waits for every clone. `form_passed` is the first form of a later phase that a part asked through this handle
/// alone, `answer_ask`, held in the revision.
#[salsa::db]
#[derive(Clone)]
pub struct Database {
    cache_hits: CacheHits,
    storage: salsa::Storage<Self>,
    /// The files that left the program, by path: an input is never freed, so a file that comes back takes its own.
    files_left: Arc<BTreeMap<PathBuf, SourceFile>>,
    outlined: Arc<Mutex<Option<(salsa::Revision, OutlinedReads)>>>,
    form_passed: Cell<Option<(salsa::Revision, NotSupported)>>,
}

/// What the program reads of its outlined files, found once a revision, since each file's check asks it.
#[derive(Clone, Default)]
struct OutlinedReads {
    names: Option<Arc<NamesFound>>,
    instances: Option<Arc<ProgramInstances>>,
    /// The first form the program reaches, in the order of its files and not in that of the checks.
    form_reached: Option<Arc<Option<NotSupported>>>,
}

/// The names a program reads of its outlined files, by file and key. `mistakes` are by the file that declares the names,
/// `functions` are those that the names' constants in error alone reach, the shader entries these take among them, `held`
/// is what `Database::declarations_held` gives, and `form` is the first form of a later phase that the search passed over.
pub(crate) struct NamesFound {
    pub keys: BTreeSet<(u32, u64)>,
    mistakes: BTreeMap<u32, Vec<Diagnostic>>,
    functions: Vec<Instance>,
    held: Vec<PlacedDeclaration>,
    form: Option<NotSupported>,
}

/// What the check of some names of an outlined file found.
struct NamesChecked {
    diagnostics: Vec<Diagnostic>,
    /// Whether no form of a later phase stopped a part of it.
    is_whole: bool,
}

#[salsa::db]
impl salsa::Database for Database {}

thread_local! {
    /// The queries this thread executed, counted by `answer_or_phase`, which every query runs its body through.
    static QUERIES_EXECUTED: Cell<u64> = const { Cell::new(0) };
}

/// The cache hits of one handle, which writes no memory that another thread reads until it ends: only then its count
/// joins those of the handles that ended before.
#[derive(Default)]
struct CacheHits {
    own: Cell<u64>,
    ended: Arc<AtomicU64>,
}

impl CacheHits {
    fn total(&self) -> u64 {
        self.ended.load(Ordering::Relaxed) + self.own.get()
    }
}

impl Clone for CacheHits {
    /// The count of a new handle, which has none of its own yet.
    fn clone(&self) -> Self {
        Self { own: Cell::new(0), ended: self.ended.clone() }
    }
}

impl Drop for CacheHits {
    fn drop(&mut self) {
        self.ended.fetch_add(self.own.get(), Ordering::Relaxed);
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

/// The forms of a later phase that the check of one file met: the first that stopped a step of it, and the first that a
/// step passed over, in what the program reads of its outlined files.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct FormsMet {
    pub stopped: Option<NotSupported>,
    pub passed: Option<NotSupported>,
}

/// What runs the steps of a file's check one after the other and keeps what they find.
type StepRun<'run, Stop> = &'run mut dyn FnMut(u32, &mut dyn FnMut(&Database) -> StepFound) -> Result<(), Stop>;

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

/// Whether a caught panic is only the echo of another one: a query that waited for one that panicked on another thread
/// gives this in place of its own panic, and so does, to each later asker of the revision, a query that recovers from
/// cycles and panicked. A form of a later phase is never behind one, since every query keeps its own, `Kept`.
pub fn panic_is_echo(payload: &(dyn std::any::Any + Send)) -> bool {
    matches!(payload.downcast_ref::<salsa::Cancelled>(), Some(salsa::Cancelled::PropagatedPanic))
}

/// Runs `work` to its end or to the form of a later phase it holds; any other panic goes on, an echo with them, which
/// is never such a form's, since each query keeps its own.
pub fn supported<Answer>(work: impl FnOnce() -> Answer) -> Result<Answer, NotSupported> {
    catch_unwind(AssertUnwindSafe(work)).map_err(|payload| match payload.downcast::<NotSupported>() {
        Ok(form) => *form,
        Err(payload) => resume_unwind(payload),
    })
}

/// What `Database::new` takes.
struct EmptyProgram {
    layout: Layout,
    threads: usize,
    shader_compiler: ShaderCompiler,
}

impl Database {
    /// An empty program over `layout`; `file_parse` keeps the trees of `threads` files, one per thread.
    pub fn new(layout: Layout, threads: usize, shader_compiler: ShaderCompiler) -> Self {
        Self::over_storage(EmptyProgram { layout, threads, shader_compiler }, salsa::Storage::new(None))
    }

    /// `new` over `events` as salsa's event hook, which salsa calls at every read of a query, not only where one runs.
    #[cfg(test)]
    fn with_events(
        layout: Layout,
        threads: usize,
        shader_compiler: ShaderCompiler,
        events: Box<dyn Fn(salsa::Event) + Send + Sync>,
    ) -> Self {
        Self::over_storage(EmptyProgram { layout, threads, shader_compiler }, salsa::Storage::new(Some(events)))
    }

    fn over_storage(program: EmptyProgram, storage: salsa::Storage<Self>) -> Self {
        let EmptyProgram { layout, threads, shader_compiler } = program;
        let mut database = Self {
            cache_hits: CacheHits::default(),
            storage,
            files_left: Arc::default(),
            outlined: Arc::default(),
            form_passed: Cell::new(None),
        };
        let files = ProgramFiles { files: Vec::new(), parameter_files: Vec::new(), tagged_fields: Vec::new() };
        let _program = Program::builder(files, Vec::new(), Vec::new(), layout, Vec::new())
            .durability(Durability::HIGH)
            .layout_durability(Durability::NEVER_CHANGE)
            .new(&database);
        let _names = Names::builder(Arc::default()).durability(Durability::NEVER_CHANGE).new(&database);
        let _types =
            Types::builder(Arc::new(check::type_pool_new())).durability(Durability::NEVER_CHANGE).new(&database);
        let trees_cap = threads.max(1);
        let trees = Arc::new(TreeCount { evicted_cap: trees_cap as u64, ..TreeCount::default() });
        let _ledger =
            Ledger::builder(trees, Arc::default(), Arc::default()).durability(Durability::NEVER_CHANGE).new(&database);
        let _noted = NameLedger::builder(Arc::default(), 0)
            .durability(Durability::HIGH)
            .noted_durability(Durability::NEVER_CHANGE)
            .new(&database);
        let _hasher = CodeHasher::builder(None).durability(Durability::HIGH).new(&database);
        let _shaders =
            InstalledShaderCompiler::builder(shader_compiler).durability(Durability::NEVER_CHANGE).new(&database);
        let _precedence = PrecedenceHeld::builder(None).durability(Durability::HIGH).new(&database);
        let _libraries = ShippedLibraries::builder(BTreeSet::new()).durability(Durability::HIGH).new(&database);
        file_parse_or_phase::set_lru_capacity(&mut database, trees_cap);
        database
    }

    /// A database without a file, set up as this one is.
    pub(crate) fn emptied(&self) -> Self {
        let threads = self.trees_cap() as usize;
        let mut database =
            Self::new(self.layout().clone(), threads, *InstalledShaderCompiler::get(self).compiler(self));
        database.roots_set(Program::get(self).roots(self).clone());
        if let Some(hash) = CodeHasher::get(self).hash(self) {
            database.code_hasher_install(*hash);
        }
        database.libraries_install(libraries_shipped(self).clone());
        database
    }

    /// The directories of the program, each with the paths it holds.
    pub(crate) fn directories_listed(&self) -> BTreeMap<PathBuf, Vec<PathBuf>> {
        let path_of = |held: &ScopeTarget| match held {
            ScopeTarget::File(file) => file.path(self).clone(),
            ScopeTarget::Directory(directory) => directory.path(self).clone(),
        };
        let listed = |directory: &SourceDirectory| {
            (directory.path(self).clone(), directory.held(self).iter().map(path_of).collect())
        };
        self.directories().iter().map(listed).collect()
    }

    /// What each path of `file.embed` holds.
    pub(crate) fn embeds(&self) -> BTreeMap<EmbedKey, EmbedContent> {
        let embedded = Program::get(self).embedded(self).iter();
        embedded.map(|file| (file.key(self).clone(), file.content(self).clone())).collect()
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

    pub fn language_item(&self, name: &'static str) -> Option<Declaration> {
        self.asked(|database| language_item(database, name))
    }

    pub fn declaration_signature(&self, declaration: Declaration) -> Arc<Signature> {
        answer_or_raise(self.declaration_signature_or_phase(declaration))
    }

    pub(crate) fn declaration_signature_or_phase(&self, declaration: Declaration) -> Asked<Arc<Signature>> {
        self.asked(|database| query_read(|| declaration_signature_or_phase(database, declaration)))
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
            let declaration = problem.place.declaration;
            // Of a file read by its outline alone, one of an operator or a group that the program reads.
            let is_read = || self.is_read_at(file, self.declaration_start(declaration).unwrap_or(0));
            if declaration.file(self) == file && is_read() {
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

    pub fn function_bytecode(&self, instance: Instance) -> interpret::Code {
        self.asked(|database| function_bytecode(database, instance))
    }

    /// Calls a function while compiling, R-077, on arguments `interpret::arguments_join` laid out.
    pub fn evaluation(&self, instance: Instance, arguments: interpret::Value) -> Arc<Evaluation> {
        self.asked(|database| evaluation(database, Invocation::new(database, instance, arguments)))
    }

    /// What a constant's evaluation gave, R-070.
    pub fn constant_value(&self, instance: Instance) -> Arc<Evaluation> {
        self.asked(|database| program_constant_value(database, instance))
    }

    /// A constant's value as the data that a function reads or the program's first thread copies, R-070, `None` for one
    /// without a value.
    pub fn constant_data(&self, constant: Instance) -> Option<Arc<ConstantData>> {
        self.asked(|database| constant_data(database, constant))
    }

    /// The constants that the value of a constant names by their symbols, or the code of a function.
    pub fn constants_named(&self, instance: Instance) -> Vec<Instance> {
        self.asked(|database| {
            if !self.is_constant(instance) {
                let body = live_body(database, instance);
                let written = |&callee: &Instance| check::is_written_constant(database, callee.declaration(database));
                return body.callees.iter().copied().filter(written).collect();
            }
            let evaluation = constant_value(database, instance);
            let objects = evaluation.outcome.as_ref().map_or(&[][..], interpret::Value::objects);
            objects.iter().filter_map(|object| object.function).filter(|&named| self.is_constant(named)).collect()
        })
    }

    pub fn is_constant(&self, instance: Instance) -> bool {
        check::is_constant(self, instance.declaration(self))
    }

    /// Whether every constant that a body names has a value; a function that names one without has no input, R-070.
    pub fn body_constants_have_values(&self, body: &CheckedBody) -> bool {
        self.asked(|database| {
            let mut constants =
                body.callees.iter().filter(|callee| check::is_constant(database, callee.declaration(database)));
            constants.all(|&constant| constant_data(database, constant).is_some())
        })
    }

    /// `evaluation` under other budgets than the build's, outside salsa, for the executors of the differential tests.
    pub fn evaluation_within(&self, instance: Instance, arguments: &interpret::Value, limits: Limits) -> Evaluation {
        interpret::evaluate(self, &FunctionsForCall { db: self }, instance, arguments, limits)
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

    /// The body code is generated for: `instance_check`'s without the arms that never run, R-197, and the callees that
    /// only those name.
    pub fn instance_live(&self, instance: Instance) -> Arc<CheckedBody> {
        self.asked(|database| live_body(database, instance))
    }

    pub fn instance_check(&self, instance: Instance) -> Arc<CheckedBody> {
        answer_or_raise(self.instance_check_or_phase(instance))
    }

    pub(crate) fn instance_check_or_phase(&self, instance: Instance) -> Asked<Arc<CheckedBody>> {
        self.asked(|database| query_read(|| body_check_or_phase(database, instance)))
    }

    /// The instances with arguments that the program's functions reach, each with the file that reaches it first.
    pub fn program_instances(&self) -> Arc<ProgramInstances> {
        answer_or_raise(self.program_instances_or_phase())
    }

    fn program_instances_or_phase(&self) -> Asked<Arc<ProgramInstances>> {
        self.asked(|database| query_read(|| program_instances_or_phase(database, Program::get(database))))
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
    /// phase that the check met and no file named ends the run here with its phase.
    pub(crate) fn instances_read(&self) -> Vec<Instance> {
        let scopes = self.scopes_lowered();
        let whole = scopes.iter().filter(|&&file| !is_outlined(self, file));
        let declared = whole.flat_map(|&file| self.declarations(file));
        let mut instances: Vec<Instance> = declared.map(|declaration| Instance::of(self, declaration)).collect();
        let reached = self.answer_ask(|| self.program_instances_or_phase());
        if let Some(NotSupported(phase)) = self.form_reached() {
            harness::not_supported(phase);
        }
        let reached = reached.expect("the instances of a program that reaches no form of a later phase");
        instances.extend(reached.reached.iter().map(|&(_, instance)| instance));
        instances
    }

    /// Panics when a program no diagnostic reports holds a body that did not check, which a declaration in error
    /// elsewhere or a value that waits for a later phase would explain and nothing here does.
    pub fn bodies_clean_assert(&self) {
        let _owner = owner_enter(Owner::Assertion);
        if let Some(&instance) = self.bodies_in_error().first() {
            self.body_in_error_panic(instance);
        }
    }

    pub(crate) fn body_in_error_panic(&self, instance: Instance) -> ! {
        let name = self.declaration_key(instance.declaration(self)).name;
        let row = self.instance_check(instance).row_in_error();
        panic!("the body of `{name}` is in error and none is reported: {row}");
    }

    /// The bodies the program reads that did not check and wait for no later phase.
    pub fn bodies_in_error(&self) -> Vec<Instance> {
        let is_in_error = |&instance: &Instance| {
            let body = self.instance_check(instance);
            !body.is_clean() && body.waits_for.is_none()
        };
        self.instances_read().into_iter().filter(is_in_error).collect()
    }

    /// The phase the first body holding a value this one cannot check waits for, in load order; the driver refuses the
    /// program with it once nothing else is wrong. After `functions_lower`, `FunctionsLowered::waits_for` holds it.
    pub fn phase_awaited(&self) -> Option<&'static str> {
        self.instances_read().into_iter().find_map(|instance| self.instance_check(instance).waits_for)
    }

    /// How many declarations a check reads of a file: all of it, or of an outlined one those whose names were looked up.
    pub fn declarations_read(&self, file: SourceFile) -> u64 {
        let count = match file_outline(self, file) {
            Some(outline) => self.names_found(file).into_iter().map(|key| outline.named(key).count()).sum::<usize>(),
            None => self.declarations(file).len(),
        };
        count as u64
    }

    /// Counts what a check read, the `declarations_read` of every file, and the cache hits so far.
    pub fn check_count(&self, declarations: u64) {
        harness::counter!("check.declarations", declarations);
        harness::counter!("check.cache_hits", self.cache_hits());
    }

    /// Asks all a check of the program reads. A form of a later phase stops the one query that asks it all, and each
    /// part is then asked alone, so that such a form in one body hides no mistake of `std/` that another reads.
    fn program_ask(&self) {
        let whole = self.answer_ask(|| {
            self.asked(|database| query_read(|| program_read_or_phase(database, Program::get(database))))
        });
        if whole.is_some() {
            return;
        }
        for &file in check::scopes_all(self).iter() {
            if let Some(outline) = self.file_outline(file) {
                items_read(self, file, &outline);
                continue;
            }
            self.part_ask(|| scope_diagnostics(self, file).len());
            for placed in self.declarations_placed(file) {
                let declaration = placed.declaration;
                self.part_ask(|| chains_ask(self, placed));
                self.answer_ask(|| self.declaration_signature_or_phase(declaration));
                self.part_ask(|| self.clause_diagnostics(declaration));
                self.answer_ask(|| self.instance_check_or_phase(Instance::of(self, declaration)));
            }
        }
        self.instances_found();
    }

    /// Asks one part of what the program reads; `None` where a form of a later phase stops it, which is noted,
    /// `form_note`.
    fn part_ask<Part>(&self, ask: impl FnOnce() -> Part) -> Option<Part> {
        self.answer_ask(|| Ok(ask()))
    }

    /// `part_ask` of a query that keeps the phase which stopped it: its answer is read as a value, since a panic for
    /// each reader costs more than the rest of the read.
    fn answer_ask<Part>(&self, ask: impl FnOnce() -> Asked<Part>) -> Option<Part> {
        let answer = supported(ask).and_then(|answer| answer.map_err(NotSupported));
        match answer {
            Ok(part) => Some(part),
            Err(form) => {
                self.form_note(form);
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

    /// `program_instances`, past the bodies that hold a form of a later phase.
    pub(crate) fn instances_found(&self) -> Arc<ProgramInstances> {
        self.answer_ask(|| self.program_instances_or_phase()).unwrap_or_else(|| {
            self.outlined_held(
                |reads| &mut reads.instances,
                || {
                    let body_of = |instance| self.answer_ask(|| reached_body(self, instance));
                    instances::program_instances_build(self, body_of)
                },
            )
        })
    }

    /// Finds what the program reads of its outlined files, which the check of each then takes as found, and gives the
    /// first form of a later phase that it passed over. A caller that checks files on several threads asks this first,
    /// or each thread finds it all again, `outlined_held`.
    pub fn outlined_reads_find(&self) -> Option<NotSupported> {
        self.form_passed_within(|| self.names_held()).1
    }

    /// The names found, with the form that the search passed over noted as passed over by this handle too.
    pub(crate) fn names_held(&self) -> Arc<NamesFound> {
        let found = self.outlined_held(
            |reads| &mut reads.names,
            || {
                let (found, form) = self.form_passed_within(|| self.names_find());
                NamesFound { form, ..found }
            },
        );
        if let Some(form) = found.form {
            self.form_note(form);
        }
        found
    }

    /// Whether the program reads what stands at `offset` of the file: a declaration of an outlined file whose name it
    /// looked up, and anything of another file.
    pub(crate) fn is_read_at(&self, file: SourceFile, offset: u32) -> bool {
        let Some(outline) = self.file_outline(file) else { return true };
        let found = self.names_held();
        let id = salsa::plumbing::AsId::as_id(&file).index();
        let mut around = outline.entries.iter().filter(|entry| (entry.span[0]..entry.span[1]).contains(&offset));
        around.any(|entry| found.keys.contains(&(id, entry.key)))
    }

    /// The keys of the names found in an outlined file.
    fn names_found(&self, file: SourceFile) -> BTreeSet<u64> {
        let found = self.names_held();
        let file = salsa::plumbing::AsId::as_id(&file).index();
        found.keys.range((file, 0)..=(file, u64::MAX)).map(|&(_, key)| key).collect()
    }

    /// What an outlined file declares under a name that the program reads, but for a free operator that no use can mean.
    fn outline_read<'outline>(
        &'outline self,
        file: SourceFile,
        outline: &'outline Outline,
        key: u64,
    ) -> impl Iterator<Item = (&'outline OutlineEntry, Declaration)> {
        let declared = outline.named(key).map(move |entry| (entry, outline_declaration(self, file, entry)));
        declared.filter(|&(entry, operator)| !(entry.is_free_operator() && check::takes_waiting_type(self, operator)))
    }

    /// The names found in every outlined file, once all the program reads has been asked for: what its queries looked up
    /// and what the signatures, their clauses, the constants and the types of that name in turn; then their mistakes.
    fn names_find(&self) -> NamesFound {
        let _owner = owner_enter(Owner::Names);
        let _span = harness::probe!("names_find");
        self.program_ask();
        let mut keys: BTreeSet<(u32, u64)> = BTreeSet::new();
        let mut in_error: Vec<Declaration> = Vec::new();
        let mut functions: Vec<Instance> = Vec::new();
        let mut held: Vec<PlacedDeclaration> = Vec::new();
        loop {
            let noted = names_noted(self).keys.clone();
            if noted.len() == keys.len() {
                break;
            }
            for &(id, key) in noted.difference(&keys) {
                let file = file_of_index(self, id);
                let outline = self.file_outline(file);
                let is_kept = names_noted(self).clean.contains(&(id, key));
                for (entry, declaration) in outline.iter().flat_map(|outline| self.outline_read(file, outline, key)) {
                    let signature = self.answer_ask(|| self.declaration_signature_or_phase(declaration));
                    let Some(signature) = signature else { continue };
                    if entry.kind == DeclarationKind::Constant && signature.kind == SignatureKind::Error {
                        in_error.push(declaration);
                    }
                    // It alone reads what a field's default names.
                    self.outlined_diagnostics(declaration, &signature, is_kept);
                    self.part_ask(|| check::clause_diagnostics(self, &signature));
                }
            }
            // The bodies found here may read more names, which the next round checks.
            held = self.declarations_held(&functions);
            let is_in_error = |held: &&PlacedDeclaration| {
                let signature = self.declaration_signature_or_phase(held.declaration);
                signature.is_ok_and(|signature| signature.kind == SignatureKind::Error)
            };
            let held_in_error = held.iter().filter(is_in_error).map(|held| held.declaration);
            functions = self.constants_functions(&in_error.iter().copied().chain(held_in_error).collect::<Vec<_>>());
            keys = noted;
        }
        let mut mistakes: BTreeMap<u32, Vec<Diagnostic>> = BTreeMap::new();
        for keys in keys.iter().copied().collect::<Vec<_>>().chunk_by(|left, right| left.0 == right.0) {
            let id = keys[0].0;
            let file = file_of_index(self, id);
            let Some(outline) = self.file_outline(file) else { continue };
            let checked = self.names_check(file, &outline, keys);
            if checked.is_whole && checked.diagnostics.is_empty() {
                names_noted(self).clean.extend(keys);
            } else {
                names_noted(self).clean.retain(|name| !keys.contains(name));
            }
            mistakes.insert(id, checked.diagnostics);
        }
        NamesFound { keys, mistakes, functions, held, form: None }
    }

    /// The functions of outlined files that constants in error reach.
    fn constants_functions(&self, constants: &[Declaration]) -> Vec<Instance> {
        let body_of = |instance| self.answer_ask(|| reached_body(self, instance));
        let reached = instances::constants_instances_build(self, constants, body_of);
        reached.reached.into_iter().map(|(_, instance)| instance).collect()
    }

    /// Begins a round of notes, after which only what the program reads from here on is known as read: every query that
    /// looked up a name is verified again, and runs again only where the edit changed what it reads.
    pub fn names_round_begin(&mut self) {
        if names_noted(self).keys.is_empty() {
            return;
        }
        let ledger = NameLedger::get(self);
        let round = ledger.round(self) + 1;
        ledger.set_round(self).with_durability(Durability::HIGH).to(round);
        // The write waited for the readers of the revision before, which note names of the round before.
        *names_noted(self) = NamesNoted::default();
    }

    /// The mistakes of the names the program looks up in an outlined file.
    fn outline_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        let found = self.names_held();
        found.mistakes.get(&salsa::plumbing::AsId::as_id(&file).index()).cloned().unwrap_or_default()
    }

    /// The functions of an outlined file that the program reaches, those with arguments apart, `instance_diagnostics`.
    fn outlined_functions(&self, file: SourceFile) -> Vec<Instance> {
        let reached = self.instances_found();
        let names = self.names_held();
        let is_own =
            |instance: &Instance| instance.declaration(self).file(self) == file && instance.arguments(self).is_empty();
        let mut functions: Vec<Instance> =
            reached.reached.iter().map(|&(_, instance)| instance).filter(is_own).collect();
        for &instance in names.functions.iter().filter(|&instance| is_own(instance)) {
            if !functions.contains(&instance) {
                functions.push(instance);
            }
        }
        functions
    }

    /// The constants and types that the bodies of the functions of outlined files declare, `functions` and those the
    /// program reaches. A body names one in error without a word and without a callee, so nothing else reports it.
    fn declarations_held(&self, functions: &[Instance]) -> Vec<PlacedDeclaration> {
        let reached = self.instances_found();
        let mut held: Vec<PlacedDeclaration> = Vec::new();
        let mut looked: BTreeSet<u32> = BTreeSet::new();
        for instance in reached.reached.iter().map(|&(_, instance)| instance).chain(functions.iter().copied()) {
            let declaration = instance.declaration(self);
            if !is_outlined(self, declaration.file(self)) || !looked.insert(declaration_index(declaration)) {
                continue;
            }
            let start = self.declaration_start(declaration).unwrap_or(0);
            let mut holders = vec![(declaration, start)];
            while let Some((holder, start)) = holders.pop() {
                let names = body_summary(self, holder);
                let placed =
                    (0..names.names.entries.len()).map(|index| PlacedDeclaration::of(&names.names, index, start));
                // A function literal is an instance of its own once a body reaches it.
                for inner in placed.filter(|inner| inner.kind != DeclarationKind::Function) {
                    held.push(inner);
                    if inner.holds_declarations {
                        holders.push((inner.declaration, inner.start));
                    }
                }
            }
        }
        held
    }

    /// The mistakes of `declarations_held` in one file. A form of a later phase in one refuses only a program whose
    /// bodies read it, which find it themselves.
    fn held_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        let names = self.names_held();
        let mut diagnostics = Vec::new();
        for &PlacedDeclaration { declaration, start, .. } in &names.held {
            if declaration.file(self) != file {
                continue;
            }
            let found = supported(|| {
                let signature = self.declaration_signature(declaration);
                let mut found = self.signature_diagnostics(declaration, &signature);
                found.extend(check::constant_or_type_diagnostics(self, declaration, &signature));
                found
            });
            diagnostics.extend(found.iter().flatten().map(|found| self.diagnostic_moved(found, start)));
        }
        diagnostics
    }

    /// Asks the query `kept` for a name that an earlier search found clean, and otherwise what it runs, `found`: a
    /// command searches once, so it holds no memo that nothing asks again.
    fn kept_ask<Part, Query, Find>(&self, is_kept: bool, kept: Query, found: Find) -> Option<Part>
    where
        Part: Clone,
        Query: FnOnce() -> Kept<Part>,
        Find: FnOnce() -> Part,
    {
        self.answer_ask(|| if is_kept { query_read(kept) } else { Ok(found()) })
    }

    /// What a declaration of an outlined file has wrong beside its signature, `kept_ask`.
    fn outlined_diagnostics(
        &self,
        declaration: Declaration,
        signature: &Signature,
        is_kept: bool,
    ) -> Option<Vec<Diagnostic>> {
        let found = || check::constant_or_type_diagnostics(self, declaration, signature);
        self.kept_ask(is_kept, || outlined_diagnostics_or_phase(self, declaration), found)
    }

    /// Checks names of one outlined file, by file and key: their signatures and clauses and the constants and types
    /// among them, the file's own report where one does not parse. A form of a later phase stops the one part that
    /// holds it, and hides no mistake of another name.
    fn names_check(&self, file: SourceFile, outline: &Outline, names: &[(u32, u64)]) -> NamesChecked {
        let mut diagnostics = Vec::new();
        let mut is_whole = true;
        for name @ &(_, key) in names {
            let is_kept = names_noted(self).clean.contains(name);
            for (entry, declaration) in self.outline_read(file, outline, key) {
                if self.declaration_syntax(declaration).is_none() {
                    return NamesChecked { diagnostics: file_parse(self, file).tree.diagnostics.clone(), is_whole };
                }
                match self.answer_ask(|| self.declaration_signature_or_phase(declaration)) {
                    Some(signature) => {
                        let found = self.signature_diagnostics(declaration, &signature);
                        diagnostics.extend(self.diagnostics_move(declaration, found.iter()));
                        let clause = self.part_ask(|| check::clause_diagnostics(self, &signature));
                        // A cycle, R-198, and a field's wrong default, R-049; a function's body is
                        // `outlined_functions`' part.
                        let own = self.outlined_diagnostics(declaration, &signature, is_kept);
                        is_whole &= clause.is_some() && own.is_some();
                        for found in [clause, own].iter().flatten() {
                            diagnostics.extend(self.diagnostics_move(declaration, found.iter()));
                        }
                    }
                    None => is_whole = false,
                }
                if !entry.operator {
                    let kept = || outlined_duplicate_or_phase(self, declaration);
                    let found = || check::duplicate_error(self, declaration).map(Box::new);
                    match self.kept_ask(is_kept, kept, found) {
                        Some(duplicate) => {
                            diagnostics.extend(self.diagnostics_move(declaration, duplicate.as_deref().into_iter()));
                        }
                        None => is_whole = false,
                    }
                }
            }
            let found = || check::name_diagnostics(self, file, &outline_named(self, file, key));
            let bound = self.kept_ask(is_kept, || name_diagnostics_or_phase(self, file, key), found);
            is_whole &= bound.is_some();
            let bound = bound.iter().flatten();
            diagnostics.extend(bound.map(|diagnostic| self.diagnostic_moved(diagnostic, 0)));
        }
        NamesChecked { diagnostics, is_whole }
    }

    /// What the lowering reads for a function whose body checked clean, outside salsa, for the driver's module jobs,
    /// which lower again what `function_code` hashed, COMPILER_SPEC, Salsa.
    pub fn function_input(&self, declaration: Declaration) -> Option<FunctionInput> {
        self.instance_input(Instance::of(self, declaration))
    }

    pub fn instance_input(&self, instance: Instance) -> Option<FunctionInput> {
        let _owner = owner_enter(Owner::Check);
        self.asked(|database| check::function_input_lowered(database, instance))
    }

    /// Why `function_input` gives none, `None` for a function that has one.
    pub fn function_input_missing(&self, declaration: Declaration) -> Option<check::InputMissing> {
        self.asked(|database| check::input_missing(database, Instance::of(database, declaration)))
    }

    /// The declaration in error that gives a silent one the error type, `None` where nothing that it names is.
    pub fn error_origin(&self, declaration: Declaration) -> Option<Declaration> {
        self.asked(|database| check::error_origin(database, declaration))
    }

    /// The imports the program reads whose C function another of them gives another nya type, those of one function side
    /// by side and in the order they stand in the program: what `c_import::imports_compare` asks clang about.
    pub fn imports_shared(&self) -> Vec<check::SharedImport> {
        let files = check::scopes_all(self);
        let place_find = |declaration: Declaration| {
            let file = declaration.file(self);
            (files.iter().position(|&held| held == file), self.declaration_start(declaration))
        };
        check::imports_shared(self, self.import_candidates().into_iter(), place_find)
    }

    /// Every declaration the program reads that may be an `@c_import`, called or not: the functions without a body of a
    /// file read whole, and of an outlined file the functions it names and those a reached body there calls. One may be
    /// listed twice.
    fn import_candidates(&self) -> Vec<Declaration> {
        let mut found = Vec::new();
        for &file in check::scopes_all(self).iter() {
            let Some(outline) = self.file_outline(file) else {
                declarations_visit(self, FilePart { file, range: [0, u32::MAX] }, |placed| {
                    if placed.is_bodiless {
                        found.push(placed.declaration);
                    }
                });
                continue;
            };
            for key in self.names_found(file) {
                let read = self.outline_read(file, &outline, key);
                let functions = read.filter(|(entry, _)| entry.kind == DeclarationKind::Function);
                found.extend(functions.map(|(_, declaration)| declaration));
            }
        }
        for &(_, instance) in self.instances_found().reached.iter() {
            if is_outlined(self, instance.declaration(self).file(self)) {
                let body = self.instance_check(instance);
                found.extend(body.callees.iter().map(|callee| callee.declaration(self)));
            }
        }
        found
    }

    /// The error at `second`, which C would pass differently than `first`, an import of the same C function, R-057, with
    /// the files its spans index.
    pub fn imports_clash_diagnostic(&self, first: Declaration, second: Declaration) -> (Diagnostic, Vec<SourceFile>) {
        let mut files = vec![second.file(self)];
        let mut span = |declaration: Declaration| {
            let file = declaration.file(self);
            let index = files.iter().position(|held| *held == file).unwrap_or_else(|| {
                files.push(file);
                files.len() - 1
            });
            self.declaration_span(declaration, FileId(index as u32))
        };
        let message = format!(
            "the C function `{}` is declared with two signatures, which C passes differently",
            self.function_symbol(second)
        );
        let diagnostic = Diagnostic::error(Code::ImportSignatures, message)
            .with_primary(span(second), "declared here with another signature")
            .with_secondary(span(first), "declared here first")
            .with_help("declare the function once, with the signature C gives it, and call that declaration");
        (diagnostic, files)
    }

    /// The error at `declaration`, an import that clang refuses for the target of the name `target` over `reason`, with
    /// the file its span indexes.
    pub fn import_refused_diagnostic(
        &self,
        declaration: Declaration,
        target: &str,
        reason: &str,
    ) -> (Diagnostic, SourceFile) {
        let symbol = self.function_symbol(declaration);
        let message = format!("C cannot pass the values of the C function `{symbol}` on `{target}`: {reason}");
        let diagnostic = Diagnostic::error(Code::MarkInvalid, message)
            .with_primary(self.declaration_span(declaration, FileId(0)), "declared here");
        (diagnostic, declaration.file(self))
    }

    /// All of `declaration` in its file, which a diagnostic holds as `file`.
    fn declaration_span(&self, declaration: Declaration, file: FileId) -> Span {
        let start = self.declaration_start(declaration).unwrap_or(0);
        let length = self.declaration_syntax(declaration).map_or(0, |syntax| syntax.source.len());
        Span::new(file, start, start + u32::try_from(length).expect("a file is under 4 GiB"))
    }

    /// What the lowering reads for a `@shader` entry that checked and all it reaches, `None` for another declaration.
    pub fn shader_input(&self, entry: Declaration) -> Option<ShaderInput> {
        let _owner = owner_enter(Owner::Check);
        check::shader_input_build(self, entry).ok()
    }

    /// The errors within the declaration's `requires`, R-084, positioned in its copy.
    fn clause_diagnostics(&self, declaration: Declaration) -> Vec<Diagnostic> {
        check::clause_diagnostics(self, &self.declaration_signature(declaration))
    }

    /// The declaration's diagnostics from its signature, its clause and its body, moved from its copy into its file.
    pub fn declaration_diagnostics(&self, declaration: Declaration) -> Vec<Diagnostic> {
        let signature = self.declaration_signature(declaration);
        let body = self.body_diagnostics(Instance::of(self, declaration), &self.body_check(declaration));
        let mut clause = self.clause_diagnostics(declaration);
        // What a body without compile time parameters shares with its clause, an error of its expansion, once.
        clause.retain(|diagnostic| !body.contains(diagnostic));
        let entry = self.entry_diagnostics(declaration);
        let found = signature.diagnostics.iter().chain(&clause).chain(&body).chain(entry.iter());
        self.diagnostics_move(declaration, found)
    }

    /// The diagnostics of an instance's body in its copy, and that of the cycle it is on, R-198. No query finds the
    /// cycle, since that asks for the bodies on it, which would close one more. A shader that breaks a rule of the back
    /// end is an error in every body that takes its SPIR-V, and is reported by the first file with one, R-142.
    fn body_diagnostics(&self, instance: Instance, body: &CheckedBody) -> Vec<Diagnostic> {
        let mut diagnostics = body.diagnostics.clone();
        if body.is_cyclic {
            diagnostics.extend(self.asked(|database| check::instance_cycle_diagnostic(database, instance)));
        }
        self.refusals_reported_drop(instance, body, &mut diagnostics);
        diagnostics
    }

    /// The diagnostics of a declaration's signature, an untyped constant's of its value among them, in its copy and
    /// without the refused shaders that another file reports.
    fn signature_diagnostics(&self, declaration: Declaration, signature: &Signature) -> Vec<Diagnostic> {
        let mut diagnostics = signature.diagnostics.clone();
        diagnostics.extend(check::entry_error(self, declaration, signature));
        if diagnostics.iter().any(|diagnostic| diagnostic.code == Code::ShaderInvalid) {
            let instance = Instance::of(self, declaration);
            self.refusals_reported_drop(instance, &self.instance_check(instance), &mut diagnostics);
        }
        diagnostics
    }

    /// Drops the refused shaders whose SPIR-V the instance takes and that an earlier file reports.
    fn refusals_reported_drop(&self, instance: Instance, body: &CheckedBody, diagnostics: &mut Vec<Diagnostic>) {
        let file = instance.declaration(self).file(self);
        for &entry in &body.shader_entries {
            let code = self.asked(|database| shader_code(database, entry.declaration(database)));
            let check::ShaderCode::Refused(error) = code else { continue };
            if self.refusal_reporter(entry).is_some_and(|reporter| reporter != file) {
                diagnostics.retain(|diagnostic| !diagnostic.is_same_mistake(&error));
            }
        }
    }

    /// The file that reports a refused shader: the first with a body that takes its SPIR-V and reports its own errors,
    /// else that of an entry of an outlined file, `refusal_diagnostic`; `None` leaves it to whoever takes it.
    fn refusal_reporter(&self, entry: Instance) -> Option<SourceFile> {
        let entry_file = entry.declaration(self).file(self);
        self.spirv_taken_first(entry).or_else(|| is_outlined(self, entry_file).then_some(entry_file))
    }

    /// The refusal of an entry of an outlined file whose SPIR-V no body the program reaches takes.
    fn refusal_diagnostic(&self, entry: Instance) -> Option<Diagnostic> {
        let declaration = entry.declaration(self);
        let signature = self.declaration_signature(declaration);
        if signature.shader.is_none() || !signature.diagnostics.is_empty() {
            return None;
        }
        let code = self.asked(|database| shader_code(database, declaration));
        let check::ShaderCode::Refused(error) = code else { return None };
        self.spirv_taken_first(entry).is_none().then(|| Diagnostic::clone(&error))
    }

    /// The first file with a body that takes the SPIR-V of an entry: of the files read whole in path order, else of the
    /// functions the program reaches.
    fn spirv_taken_first(&self, entry: Instance) -> Option<SourceFile> {
        let takes = |instance: Instance| {
            let body = self.answer_ask(|| self.instance_check_or_phase(instance));
            body.is_some_and(|body| body.shader_entries.contains(&entry))
        };
        for &file in check::scopes_all(self).iter() {
            if is_outlined(self, file) || check::file_broken(self, file) {
                continue;
            }
            if self.declarations(file).into_iter().any(|declaration| takes(Instance::of(self, declaration))) {
                return Some(file);
            }
        }
        let file_of = |instance: Instance| instance.declaration(self).file(self);
        let found = self.instances_found();
        found.reached.iter().map(|&(_, instance)| instance).find(|&instance| takes(instance)).map(file_of)
    }

    /// Where the functions of a shader stand in their files.
    pub fn shader_places(&self, input: &ShaderInput) -> check::ShaderPlaces {
        let _owner = owner_enter(Owner::Check);
        check::ShaderPlaces::from_input(self, input)
    }

    /// What breaks a rule of shaders in the code a `@shader` entry reaches, R-091, in its copy; nothing for any other
    /// declaration, nor for an entry whose signature has errors, which may be of the same types.
    fn entry_diagnostics(&self, declaration: Declaration) -> Arc<Vec<Diagnostic>> {
        let signature = self.declaration_signature(declaration);
        if signature.shader.is_none() || !signature.diagnostics.is_empty() {
            return Arc::default();
        }
        self.asked(|database| shader_diagnostics(database, declaration))
    }

    /// The error of an import declaration's path literal that does not decode, R-106, a pattern's import among them.
    pub fn import_error(&self, declaration: Declaration) -> Option<Diagnostic> {
        let error = check::import_literal_error(self, declaration)?;
        Some(self.diagnostic_moved(&error, self.declaration_start(declaration)?))
    }

    /// What `nya build` and `nya run` start of `root`, a file without an error, the error that nothing does as spans of
    /// the file.
    pub fn entry_find(&self, root: SourceFile) -> Entry {
        match self.asked(|database| check::entry_find(database, root)) {
            Entry::Missing(error, Some(meant)) => {
                let start = self.declaration_start(meant).unwrap_or(0);
                Entry::Missing(self.diagnostic_moved(&error, start), None)
            }
            Entry::Missing(error, None) => {
                Entry::Missing(error.with_primary(Span::new(FileId(0), 0, 0), "the program's root file"), None)
            }
            started @ (Entry::Starts(_) | Entry::WaitsFor(..)) => started,
        }
    }

    /// Where a declaration's name stands in its file.
    pub fn declaration_name_place(&self, declaration: Declaration) -> Option<Position> {
        let start = self.declaration_start(declaration)?;
        let span = check::declaration_name_span(self, declaration)?;
        let source = self.text(declaration.file(self)).bytes();
        Some(LineIndex::new(source).position(span.start + start))
    }

    /// Diagnostics positioned in a declaration's copy, moved into its file.
    pub(crate) fn diagnostics_move<'moved>(
        &self,
        declaration: Declaration,
        diagnostics: impl Iterator<Item = &'moved Diagnostic>,
    ) -> Vec<Diagnostic> {
        let mut diagnostics = diagnostics.peekable();
        if diagnostics.peek().is_none() {
            return Vec::new();
        }
        let Some(start) = self.declaration_start(declaration) else { return Vec::new() };
        diagnostics.map(|found| self.diagnostic_moved(found, start)).collect()
    }

    /// The declarations of a file that `wanted` takes, of an outlined file the functions the program reaches.
    fn functions_reached(&self, file: SourceFile, wanted: impl Fn(&PlacedDeclaration) -> bool) -> Vec<Declaration> {
        if !is_outlined(self, file) {
            let declared = self.declarations_placed(file).into_iter().filter(wanted);
            return declared.map(|placed| placed.declaration).collect();
        }
        let instances = self.instances_found();
        let mut met = BTreeSet::new();
        let declarations = instances.reached.iter().map(|&(_, instance)| instance.declaration(self));
        let own = declarations.filter(|declaration| declaration.file(self) == file);
        own.filter(|&declaration| met.insert(declaration_index(declaration))).collect()
    }

    /// The diagnostics of the instances the program reaches of the file's generic functions, each once however many
    /// instances give it, and those of its calls that instantiate without end, R-311.
    fn instance_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        if !is_outlined(self, file) && !self.has_generic_function(file) {
            return Vec::new();
        }
        let instances = self.instances_found();
        let deep_calls = instances.deep.iter().filter_map(|calls| check::deep_calls_diagnostic(self, calls));
        let own_calls = deep_calls.filter(|(caller, _)| caller.file(self) == file);
        let mut found: Vec<Diagnostic> =
            own_calls.flat_map(|(caller, error)| self.diagnostics_move(caller, [&error].into_iter())).collect();
        for &(_, instance) in &instances.reached {
            let declaration = instance.declaration(self);
            if declaration.file(self) != file || instance.arguments(self).is_empty() {
                continue;
            }
            let Some(body) = self.answer_ask(|| self.instance_check_or_phase(instance)) else { continue };
            found.extend(self.diagnostics_move(declaration, self.body_diagnostics(instance, &body).iter()));
        }
        let mut diagnostics: Vec<Diagnostic> = Vec::new();
        for diagnostic in found {
            let is_known = diagnostics.iter().any(|known| {
                known.code == diagnostic.code
                    && known.primary().map(|label| label.span) == diagnostic.primary().map(|label| label.span)
            });
            if !is_known {
                diagnostics.push(diagnostic);
            }
        }
        diagnostics
    }

    fn has_generic_function(&self, file: SourceFile) -> bool {
        self.declarations(file).into_iter().any(|declaration| {
            let signature = self.answer_ask(|| self.declaration_signature_or_phase(declaration));
            signature.is_some_and(|signature| signature.function().is_some() && !signature.parameters.is_empty())
        })
    }

    /// The errors of the file's constants without a value, R-070, each where `interpret::failure_diagnostic` places it,
    /// maybe in another file, and of the cycles that begin at one of them, each once, R-198.
    fn constant_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        // A constant of a generic function, or of an outlined file, is reached from any file of the program.
        let is_outlined = is_outlined(self, file);
        let is_reached_from_outside = is_outlined || self.has_generic_function(file);
        let failures = self.answer_ask(|| {
            self.asked(|database| match is_reached_from_outside {
                true => query_read(|| constants_failed_or_phase(database, Program::get(database))),
                false => query_read(|| file_constants_failed_or_phase(database, file)),
            })
        });
        let Some(failures) = failures else { return Vec::new() };
        let is_own = |constant: Instance| constant.declaration(self).file(self) == file;
        let mut found = Vec::new();
        for failed in failures.failed.iter().filter(|failed| is_own(failed.constant)) {
            let Err(failure) = &failed.evaluation.outcome else { continue };
            found.extend(interpret::failure_diagnostic(self, failed.constant, failure, Code::EvaluationFailed));
        }
        for cycle in failures.cycles.iter().filter(|cycle| is_own(cycle[0].constant)) {
            found.extend(interpret::cycle_diagnostic(self, cycle));
        }
        if !is_outlined {
            found.extend(self.arguments_failed(file));
        }
        found.into_iter().map(|found| found.reported_by(self, file.written(self))).collect()
    }

    /// The failures of the arguments that the file's imports give, each a constant that no body names. One without an end
    /// has that error alone.
    fn arguments_failed(&self, file: SourceFile) -> Vec<interpret::FileDiagnostic> {
        if !file_summary(self, file).gives_arguments {
            return Vec::new();
        }
        let mut found = Vec::new();
        for import in self.declarations(file) {
            if !check::holds_arguments(self, import) {
                continue;
            }
            let kept = self.answer_ask(|| query_read(|| import_instance_or_phase(self, import)));
            let Some(instance) = kept else { continue };
            if instance.failed.is_empty() || check::is_import_endless(self, import) {
                continue;
            }
            for &constant in &instance.failed {
                let evaluation = constant_count_value(self, constant);
                let Err(failure) = &evaluation.outcome else { continue };
                found.extend(interpret::failure_diagnostic(self, constant, failure, Code::EvaluationFailed));
            }
        }
        found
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
                Span::new(file_id(named.file(self).written(self)), span.start + start, span.end + start)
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
    /// diagnostics, every other one gives its own, and the first form met comes beside them. An outlined file, whose
    /// check reads what the whole program does, answers with the program's.
    pub fn file_check(&self, file: SourceFile) -> (Vec<Diagnostic>, Option<NotSupported>) {
        let (diagnostics, forms) = self.file_check_alone(file);
        (diagnostics, self.file_form(file, forms))
    }

    /// `file_check` as if this handle had checked no file before, so that every thread gives the same. The forms met
    /// say what refuses the program only beside those of the files before, `file_form`.
    pub fn file_check_alone(&self, file: SourceFile) -> (Vec<Diagnostic>, FormsMet) {
        let mut unsupported = None;
        let mut step_run = |_, step: &mut dyn FnMut(&Self) -> StepFound| match supported(|| step(self)) {
            Ok(found) => Ok::<_, Infallible>(Some(found)),
            Err(form) => {
                unsupported = unsupported.or(Some(form));
                Ok(None)
            }
        };
        let (Ok(diagnostics), passed) = self.form_passed_within(|| self.file_check_by(file, &mut step_run));
        (diagnostics, FormsMet { stopped: unsupported, passed })
    }

    /// The form of a later phase that the check of a file refuses the program with. A caller that checked files on other
    /// handles asks this one for each, in the order of the files.
    pub fn file_form(&self, file: SourceFile, met: FormsMet) -> Option<NotSupported> {
        if let Some(form) = met.passed {
            self.form_note(form);
        }
        if is_outlined(self, file) { self.form_reached().or(met.stopped) } else { met.stopped }
    }

    /// The form that refuses the program where a part of its check passed over one: the first in the order the program
    /// is read, so that the order of the checks chooses none.
    fn form_reached(&self) -> Option<NotSupported> {
        let passed = self.form_passed()?;
        let read = || supported(|| program_read(self, Program::get(self)));
        *self.outlined_held(|reads| &mut reads.form_reached, || read().err().or(Some(passed)))
    }

    /// The first form that this handle passed over in this revision.
    fn form_passed(&self) -> Option<NotSupported> {
        let (revision, form) = self.form_passed.get()?;
        (revision == salsa::plumbing::current_revision(self)).then_some(form)
    }

    /// Holds the first form that this handle passes over in a revision.
    fn form_note(&self, form: NotSupported) {
        if self.form_passed().is_none() {
            self.form_passed.set(Some((salsa::plumbing::current_revision(self), form)));
        }
    }

    /// What `ask` gives and the first form that it passed over, which this handle does not note.
    fn form_passed_within<Answer, Ask>(&self, ask: Ask) -> (Answer, Option<NotSupported>)
    where
        Ask: FnOnce() -> Answer,
    {
        let before = self.form_passed.take();
        let answer = ask();
        let within = self.form_passed();
        self.form_passed.set(before);
        (answer, within)
    }

    /// `file_check` in steps, for a caller that goes on past one that fails: `run` gets the byte a step's failure
    /// belongs to and the step, and answers what it found, `None` when it failed, or why to stop.
    pub fn file_check_by<Stop>(&self, file: SourceFile, run: CheckRun<'_, Stop>) -> Result<Vec<Diagnostic>, Stop> {
        let _owner = owner_enter(Owner::Check);
        let mut outline = None;
        let mut declarations: Vec<PlacedDeclaration> = Vec::new();
        // The scopes that the file is under arguments, each checked as the file is, R-229.
        let mut instances: Vec<SourceFile> = Vec::new();
        run(0, &mut |database| {
            outline = file_outline(database, file);
            if outline.is_none() {
                declarations = database.declarations_placed(file);
                // Asked first, so that the scopes are found in the order of the program and by one query.
                if program_gives_arguments(database) {
                    program_scopes(database);
                }
                instances = check::file_instances(database, file);
            }
            StepFound::default()
        })?;
        let mut diagnostics: Vec<Diagnostic> = Vec::new();
        let mut step_run = |at: u32, step: &mut dyn FnMut(&Self) -> StepFound| {
            diagnostics.extend(run(at, step)?.unwrap_or_default().diagnostics);
            Ok(())
        };
        if outline.is_some() {
            step_run(0, &mut |database| database.outline_diagnostics(file).into_iter().collect())?;
            // Each reached function with the start of its declaration, where a form that stops its check is reported.
            let mut functions: Vec<(Instance, u32)> = Vec::new();
            step_run(0, &mut |database| {
                let start_of = |instance: Instance| database.declaration_start(instance.declaration(database));
                let reached = database.outlined_functions(file).into_iter();
                functions = reached.map(|instance| (instance, start_of(instance).unwrap_or(0))).collect();
                StepFound::default()
            })?;
            for (instance, start) in functions {
                step_run(start, &mut |database| {
                    let body = database.instance_check(instance);
                    let found = database.body_diagnostics(instance, &body);
                    let found = database.diagnostics_move(instance.declaration(database), found.iter());
                    StepFound { diagnostics: found, waits_for: body.waits_for }
                })?;
                step_run(start, &mut |database| {
                    let declaration = instance.declaration(database);
                    let found = database.entry_diagnostics(declaration);
                    let refusal = database.refusal_diagnostic(instance);
                    database.diagnostics_move(declaration, found.iter().chain(&refusal)).into_iter().collect()
                })?;
            }
        }
        for &placed in &declarations {
            Self::declaration_steps_run(placed, &mut step_run)?;
        }
        if outline.is_none() {
            step_run(0, &mut |database| {
                let found = database.asked(|database| scope_diagnostics(database, file));
                found.iter().map(|found| database.diagnostic_moved(found, 0)).collect()
            })?;
        } else {
            step_run(0, &mut |database| database.held_diagnostics(file).into_iter().collect())?;
        }
        step_run(0, &mut |database| database.instance_diagnostics(file).into_iter().collect())?;
        step_run(0, &mut |database| database.constant_diagnostics(file).into_iter().collect())?;
        for &instance in &instances {
            let mut placed: Vec<PlacedDeclaration> = Vec::new();
            step_run(0, &mut |database| {
                placed = database.declarations_placed(instance);
                StepFound::default()
            })?;
            let mut noted_run = |at: u32, step: &mut dyn FnMut(&Self) -> StepFound| {
                step_run(at, &mut |database| database.scope_noted(instance, step(database)))
            };
            for &placed in &placed {
                Self::declaration_steps_run(placed, &mut noted_run)?;
            }
            noted_run(0, &mut |database| database.instance_diagnostics(instance).into_iter().collect())?;
            noted_run(0, &mut |database| database.constant_diagnostics(instance).into_iter().collect())?;
        }
        if outline.is_none() {
            step_run(0, &mut |database| database.import_scopes_diagnostics(file).into_iter().collect())?;
        }
        // It reads the signatures of every function of the name, so its failure is the file's and not the declaration's.
        for &PlacedDeclaration { declaration, .. } in &declarations {
            step_run(0, &mut |database| database.duplicate_diagnostic(declaration).into_iter().collect())?;
        }
        step_run(0, &mut |database| database.file_fold_diagnostics(file).into_iter().collect())?;
        step_run(0, &mut |database| check::directory_diagnostics(database, file).into_iter().collect())?;
        step_run(0, &mut |database| check::scope_path_diagnostics(database, file).into_iter().collect())?;
        // A cycle may start at another declaration of the file than the one that reports it, R-198.
        let own = file_id(file);
        for diagnostic in &mut diagnostics {
            if diagnostic.primary().is_some_and(|label| label.span.file == own) {
                diagnostic.spans_map(|span| if span.file == own { Span { file: FileId(0), ..span } } else { span });
            }
        }
        diagnostics.sort_by_key(|diagnostic| diagnostic.primary().map_or(0, |label| label.span.start));
        // Each name a scope pattern binds reads the statement's own parts, and the chains of a function in a body stand in
        // its own copy and in that of the function around it, and a body shares the errors of its expansion with its
        // clause, and two bodies that take the SPIR-V of one refused shader share its error: one mistake is one error,
        // R-142.
        let mut distinct: Vec<Diagnostic> = Vec::with_capacity(diagnostics.len());
        for diagnostic in diagnostics {
            let start = diagnostic.primary().map(|label| label.span.start);
            let mut beside =
                distinct.iter().rev().take_while(|other| other.primary().map(|label| label.span.start) == start);
            if !beside.any(|other| other.is_same_mistake(&diagnostic)) {
                distinct.push(diagnostic);
            }
        }
        Ok(distinct)
    }

    /// What a step found in the file under arguments, with a note that names them.
    fn scope_noted(&self, instance: SourceFile, mut found: StepFound) -> StepFound {
        if !found.diagnostics.is_empty() {
            let note = format!("in `{}`", check::scope_name_shown(self, instance));
            let noted = found.diagnostics.into_iter().map(|diagnostic| diagnostic.with_note(note.clone()));
            found.diagnostics = noted.collect();
        }
        found
    }

    /// The errors of the file's imports that only the whole program tells, R-229: those that lead to arguments without
    /// end and those that give a `@single` scope a second set.
    fn import_scopes_diagnostics(&self, file: SourceFile) -> Vec<Diagnostic> {
        if !program_gives_arguments(self) {
            return Vec::new();
        }
        let mut found = check::endless_diagnostics(self, file);
        found.extend(check::single_diagnostics(self, file));
        found.iter().flat_map(|found| self.diagnostics_move(found.declaration, [&found.error].into_iter())).collect()
    }

    /// The error of a root file that builds with a parameter of its scope line that nothing sets, R-238.
    pub fn root_unset_diagnostic(&self, root: SourceFile) -> Option<Diagnostic> {
        let unset = check::root_unset_error(self, root)?;
        self.diagnostics_move(unset.declaration, [&unset.error].into_iter()).into_iter().next()
    }

    /// The functions the program tags with `#test`, R-009, by name, once it checked.
    pub fn test_functions(&self) -> Vec<TestFunction> {
        let _owner = owner_enter(Owner::Check);
        let _span = harness::probe!("test_functions");
        check::test_functions_find(self)
    }

    /// The steps of one declaration's check: its signature, its clause and, unless it has none, its body.
    fn declaration_steps_run<Stop>(placed: PlacedDeclaration, step_run: StepRun<'_, Stop>) -> Result<(), Stop> {
        let PlacedDeclaration { declaration, start, is_bodiless, .. } = placed;
        let mut is_cyclic = false;
        let mut is_refused = true;
        step_run(start, &mut |database| {
            let signature = database.declaration_signature(declaration);
            is_refused = false;
            is_cyclic = signature.is_cyclic;
            let found = database.signature_diagnostics(declaration, &signature);
            found.iter().map(|found| database.diagnostic_moved(found, start)).collect()
        })?;
        // Every other step reads the signature first, and would raise again what stopped it.
        if is_refused {
            return Ok(());
        }
        step_run(start, &mut |database| {
            let clause = database.clause_diagnostics(declaration);
            clause.iter().map(|found| database.diagnostic_moved(found, start)).collect()
        })?;
        // The check of a body reports a signature that needs itself, that of a function without a body too.
        if is_bodiless && !is_cyclic {
            return Ok(());
        }
        step_run(start, &mut |database| {
            let body = database.body_check(declaration);
            let found = database.body_diagnostics(Instance::of(database, declaration), &body);
            let found = found.iter().map(|found| database.diagnostic_moved(found, start)).collect();
            StepFound { diagnostics: found, waits_for: body.waits_for }
        })?;
        step_run(start, &mut |database| {
            let found = database.entry_diagnostics(declaration);
            found.iter().map(|found| database.diagnostic_moved(found, start)).collect()
        })?;
        Ok(())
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
    /// the file's, whose own result says nothing of its neighbours; so is a hidden attachment's, R-185, R-222.
    pub fn duplicate_diagnostic(&self, declaration: Declaration) -> Option<Diagnostic> {
        let found = check::duplicate_error(self, declaration)?;
        self.declaration_start(declaration).map(|at| self.diagnostic_moved(&found, at))
    }

    /// Where the declaration's copy starts in its file.
    pub fn declaration_start(&self, declaration: Declaration) -> Option<u32> {
        declaration_start(self, declaration)
    }

    /// The scope path of a file, R-025.
    pub fn scope_path(&self, file: SourceFile) -> String {
        check::scope_path(self, file).into_owned()
    }

    /// The function's stable symbol, R-025.
    pub fn instance_symbol(&self, instance: Instance) -> String {
        check::instance_symbol(self, instance)
    }

    /// Adds `instance_symbol` to `text`.
    pub fn instance_symbol_write(&self, instance: Instance, text: &mut String) {
        let scope = check::scope_path(self, instance.declaration(self).file(self));
        check::instance_symbol_write(self, &scope, instance, text);
    }

    pub fn function_symbol(&self, declaration: Declaration) -> String {
        check::function_symbol(self, declaration)
    }

    /// The file `id` names in a diagnostic of `own`, its positions absolute.
    pub fn diagnostic_file(&self, own: SourceFile, id: FileId) -> SourceFile {
        assert!(id.0 & DECLARATION_FILE_BIT == 0, "a declaration's place is moved into its file before it is shown");
        match id.0.checked_sub(1) {
            Some(index) => SourceFile::from_index(self, index).written(self),
            None => own,
        }
    }

    /// The scopes whose functions lower: each file with a value for every parameter of its scope line, and it under
    /// each set of arguments that an import gives, R-229.
    pub fn scopes_lowered(&self) -> Vec<SourceFile> {
        let scopes = check::scopes_all(self);
        let mut lowered = Vec::with_capacity(scopes.len());
        lowered.extend(scopes.iter().copied().filter(|&file| check::has_every_parameter(self, file)));
        lowered
    }

    /// The scopes a file is under the arguments that imports give it, in the order of `scopes_lowered`, R-229.
    pub fn file_instances(&self, file: SourceFile) -> Vec<SourceFile> {
        check::file_instances(self, file)
    }

    /// Whether each parameter of the scope has a value: not of a file as written with one that only an import can set.
    pub fn has_every_parameter(&self, file: SourceFile) -> bool {
        check::has_every_parameter(self, file)
    }

    /// The arguments a scope stands under as its symbols write them; empty for a file as written.
    pub fn arguments_symbol(&self, file: SourceFile) -> Arc<str> {
        if file.is_instance() { arguments_symbol(self, file) } else { Arc::default() }
    }

    /// The program's files, sorted by path.
    pub fn files(&self) -> &[SourceFile] {
        Program::get(self).files(self)
    }

    /// The file at `path`, when the program holds it.
    pub fn file(&self, path: &Path) -> Option<SourceFile> {
        let files = self.files();
        files.binary_search_by(|file| path_order(file.path(self), path)).ok().map(|index| files[index])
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
            self.files_set(ProgramFiles { files, ..self.files_held() });
            self.precedence_trim();
        }
        let known: BTreeMap<PathBuf, SourceDirectory> =
            self.directories().iter().map(|&directory| (directory.path(self).clone(), directory)).collect();
        let directories: BTreeMap<&PathBuf, SourceDirectory> = listed
            .keys()
            .map(|path| {
                let added = || {
                    let input = SourceDirectory::builder(path.clone(), Vec::new())
                        .durability(Durability::HIGH)
                        .path_durability(Durability::NEVER_CHANGE);
                    salsa_ask(|| input.new(self))
                };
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
                salsa_ask(|| directory.set_held(self).with_durability(Durability::HIGH).to(held));
            }
        }
        let directories: Vec<SourceDirectory> = directories.into_values().collect();
        if directories != self.directories() {
            Program::get(self).set_directories(self).with_durability(Durability::HIGH).to(directories);
        }
    }

    /// Sets what each path of `file.embed` holds, adding those the program does not hold. A content equal to the held
    /// one writes nothing.
    pub fn embeds_apply(&mut self, contents: BTreeMap<EmbedKey, EmbedContent>) {
        let mut added = Vec::new();
        for (key, content) in contents {
            match embedded_file(self, &key) {
                Some(file) if *file.content(self) == content => {}
                Some(file) => {
                    salsa_ask(|| file.set_content(self).to(content));
                }
                None => {
                    let input = EmbeddedFile::builder(key, content).key_durability(Durability::NEVER_CHANGE);
                    added.push(salsa_ask(|| input.new(self)));
                }
            }
        }
        if added.is_empty() {
            return;
        }
        let mut embedded = Program::get(self).embedded(self).clone();
        embedded.extend(added);
        embedded.sort_by(|left, right| left.key(self).cmp(right.key(self)));
        Program::get(self).set_embedded(self).with_durability(Durability::LOW).to(embedded);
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

    /// A query's answer, counting a cache hit when no query executed on this thread to give it, so one that another
    /// thread executed while this one waited is a hit too.
    pub(crate) fn asked<Answer>(&self, query: impl FnOnce(&Self) -> Answer) -> Answer {
        let executed_before = QUERIES_EXECUTED.with(Cell::get);
        let answer = query(self);
        if QUERIES_EXECUTED.with(Cell::get) == executed_before {
            self.cache_hits.own.set(self.cache_hits.own.get() + 1);
        }
        answer
    }

    /// The answers that this handle's query methods, and those of the handles that ended, gave without executing a query.
    pub fn cache_hits(&self) -> u64 {
        self.cache_hits.total()
    }

    /// The scopes under arguments that the program's imports have made in this revision, R-229.
    pub fn scopes_made(&self) -> usize {
        scope_table(self).scopes_made(self)
    }

    /// The trees `file_parse` holds now, across every handle.
    pub fn trees_held(&self) -> TreesHeld {
        Ledger::get(self).trees(self).now()
    }

    /// The most trees an eviction leaves held, one for each thread.
    pub fn trees_cap(&self) -> u64 {
        Ledger::get(self).trees(self).evicted_cap
    }

    /// The most trees `file_parse` held at once since the database began, and the most bytes.
    pub fn trees_peak(&self) -> TreesHeld {
        Ledger::get(self).trees(self).peak()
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

    /// Whether what this revision answers may follow from the order of what was asked, or from what an earlier revision
    /// was asked: a query met a circle of declarations or an entry without an answer, or the scopes under arguments may
    /// be so many that a bound ends their search, some of them found by queries that no longer run. `Loaded::unasked`
    /// gives the answers then.
    pub fn may_follow_order(&self) -> bool {
        interpret::is_circle_met(self) || scope_table(self).may_have_met_bound(self)
    }

    /// Whether imports in scopes under arguments gave others, so that what every file of the program makes counts
    /// towards one bound.
    pub fn has_scopes_in_scopes(&self) -> bool {
        scope_table(self).has_scopes_in_scopes()
    }

    /// Whether a query met a circle of declarations while several threads asked, and was given up.
    pub fn is_circle_given_up(&self) -> bool {
        interpret::is_circle_given_up(self)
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
    /// the project, the file set's high, and a path is never written again, so a query over `std` alone verifies in O(1)
    /// after a project edit.
    pub fn apply_edit(&mut self, paths: &[PathBuf], texts: Vec<SourceText>) -> Edit {
        let edit = self.texts_write(paths, texts);
        let of_text =
            |&file: &SourceFile| ParameterFile { file, used: ScopeParameterUse::of_text(file.text(self).bytes()) };
        let changed = self.parameter_files_changed(edit.added.iter().map(of_text));
        self.parameter_files_set(changed);
        self.tagged_fields_read(&edit.added);
        edit
    }

    /// `apply_edit` for a load, which says itself what the files it adds do with the parameters of scope lines, once it
    /// has read them and before the program is asked anything.
    pub(crate) fn load_edit(&mut self, paths: &[PathBuf], texts: Vec<SourceText>) {
        self.texts_write(paths, texts);
    }

    fn texts_write(&mut self, paths: &[PathBuf], texts: Vec<SourceText>) -> Edit {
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
            salsa_ask(|| file.input(self).set_text(self).with_durability(durability).to(text.clone()));
        }
        let added: Vec<SourceFile> = added_paths
            .into_iter()
            .map(|(path, text)| {
                let durability = self.durability(path);
                if let Some(file) = Arc::make_mut(&mut self.files_left).remove(path) {
                    if *file.text(self) != text {
                        salsa_ask(|| file.input(self).set_text(self).with_durability(durability).to(text));
                    }
                    return file;
                }
                let scope_path = check::file_path_scope(self.layout(), path).into();
                let input = SourceInput::builder(path.clone(), scope_path, text)
                    .path_durability(Durability::NEVER_CHANGE)
                    .scope_path_durability(Durability::NEVER_CHANGE)
                    .text_durability(durability);
                let input = salsa_ask(|| input.new(self));
                SourceFile::Written(input)
            })
            .collect();
        if !added.is_empty() {
            let mut files = self.files().to_vec();
            files.extend_from_slice(&added);
            files.sort_by(|left, right| left.path(self).cmp(right.path(self)));
            self.files_set(ProgramFiles { files, ..self.files_held() });
        }
        let written: Vec<SourceFile> = changed_files.iter().map(|&(file, ..)| file).collect();
        let changed = self.parameter_files_changed(written.iter().map(|&file| self.parameter_file(file)));
        self.parameter_files_set(changed);
        self.tagged_fields_read(&written);
        self.precedence_refresh(&written);
        // An edit may take the last use of a noted name, which matters once that name has a mistake.
        let mut edited = written.iter().chain(&added).peekable();
        let is_noted = edited.peek().is_some() && !names_noted(self).keys.is_empty();
        if is_noted && (names_noted(self).is_doubted() || edited.any(|&file| check::std_may_mistake(self, file))) {
            self.names_round_begin();
        }
        let mut changed = Vec::new();
        for (file, _, before) in changed_files {
            changed.extend(declarations_changed(self, before, self.declarations_with_syntax(file)));
        }
        Edit { added, changed }
    }

    /// The files that use the parameters of scope lines once those of `read` do what is told of them; `None` where
    /// nothing differs from what is held, as in every program that uses none.
    fn parameter_files_changed<Read>(&self, read: Read) -> Option<Vec<ParameterFile>>
    where
        Read: Iterator<Item = ParameterFile> + Clone,
    {
        let held = parameter_files(self);
        let using = read.clone().filter(|known| known.used != ScopeParameterUse::NONE);
        if held.is_empty() && using.clone().next().is_none() {
            return None;
        }
        let stands = |file: SourceFile| self.file(file.path(self)) == Some(file);
        let is_read = |file: SourceFile| read.clone().any(|known| known.file == file);
        let kept = held.iter().copied().filter(|known| stands(known.file) && !is_read(known.file));
        let mut now: Vec<ParameterFile> = kept.chain(using).collect();
        now.sort_by(|left, right| left.file.path(self).cmp(right.file.path(self)));
        (now != held).then_some(now)
    }

    /// Holds what the files of `read` do with the parameters of scope lines, in place of what is held of them.
    pub(crate) fn parameter_files_update(&mut self, read: &[ParameterFile]) {
        let changed = self.parameter_files_changed(read.iter().copied());
        self.parameter_files_set(changed);
    }

    fn parameter_files_set(&mut self, changed: Option<Vec<ParameterFile>>) {
        if let Some(parameter_files) = changed {
            self.files_set(ProgramFiles { parameter_files, ..self.files_held() });
        }
    }

    /// Holds `found`, each struct of some files that a tag makes a field of the context, in place of what is held of those
    /// files. A program without such a struct writes nothing.
    pub(crate) fn tagged_fields_update(&mut self, found: Vec<TaggedField>) {
        let files: Vec<SourceFile> = found.iter().map(|field| field.declaration.file(self)).collect();
        self.tagged_fields_replace(&files, found);
    }

    /// `tagged_fields_update` of files that an edit wrote.
    fn tagged_fields_read(&mut self, edited: &[SourceFile]) {
        let mut found = Vec::new();
        edited.iter().for_each(|&file| check::tagged_fields_find(self, file, |field| found.push(field)));
        self.tagged_fields_replace(edited, found);
    }

    /// Holds `found` in place of what is held of `read`.
    fn tagged_fields_replace(&mut self, read: &[SourceFile], mut found: Vec<TaggedField>) {
        let held = tagged_fields(self);
        if held.is_empty() && found.is_empty() {
            return;
        }
        let mut read = read.to_vec();
        read.sort_unstable_by(|left, right| left.path(self).cmp(right.path(self)));
        let is_kept = |field: &&TaggedField| {
            let file = field.declaration.file(self);
            let is_read = read.binary_search_by(|other| other.path(self).cmp(file.path(self))).is_ok();
            !is_read && self.file(file.path(self)) == Some(file)
        };
        found.extend(held.iter().filter(is_kept));
        check::tagged_fields_order(self, &mut found);
        if found != held {
            self.files_set(ProgramFiles { tagged_fields: found, ..self.files_held() });
        }
    }

    fn files_held(&self) -> ProgramFiles {
        ProgramFiles::clone(Program::get(self).held(self))
    }

    fn files_set(&mut self, held: ProgramFiles) {
        Program::get(self).set_held(self).with_durability(Durability::HIGH).to(held);
    }

    pub(crate) fn parameter_file(&self, file: SourceFile) -> ParameterFile {
        let used = match file_outline(self, file) {
            Some(outline) => ScopeParameterUse::of_outline(&outline, file.text(self).bytes()),
            None => ScopeParameterUse::of_summary(&file_summary(self, file)),
        };
        ParameterFile { file, used }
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
        if layout.library.is_std(path) {
            Durability::HIGH
        } else if path.strip_prefix(&layout.project).is_ok_and(|own| own.starts_with(crate::loader::VENDOR_DIRECTORY)) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::print;
    use crate::loader::Library;

    fn database() -> Database {
        Database::new(
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") },
            1,
            shaders_refused,
        )
    }

    fn read(text: &str) -> SourceText {
        SourceText::read(text.as_bytes().to_vec())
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

    /// Whose turn it is when several threads ask one query, counted in asks of the thread that waits for the others.
    #[derive(Default)]
    struct Turns {
        /// The asks the waiting thread announced, for each of which another thread runs the query.
        announced: usize,
        /// The runs that began, each held until the waiting thread waits for it.
        begun: usize,
        /// How often the waiting thread was seen to wait.
        blocked: usize,
        /// Whether the waiting thread asks no more.
        is_ended: bool,
    }

    #[derive(Default)]
    struct TurnsShared {
        turns: std::sync::Mutex<Turns>,
        changed: std::sync::Condvar,
    }

    impl TurnsShared {
        /// Changes the turns, then waits until `is_reached`, or until the waiting thread asks no more.
        fn change_and_wait(&self, change: impl FnOnce(&mut Turns), is_reached: impl Fn(&Turns) -> bool) -> bool {
            let mut turns = self.turns.lock().expect("no test thread panicked");
            change(&mut turns);
            self.changed.notify_all();
            let is_waiting = |turns: &mut Turns| !is_reached(turns) && !turns.is_ended;
            is_reached(&self.changed.wait_while(turns, is_waiting).expect("no test thread panicked"))
        }

        /// Holds a run that was announced until the waiting thread waits for it; any other goes on.
        fn event_meet(&self, event: &salsa::Event) {
            match event.kind {
                salsa::EventKind::WillExecute { .. } => {
                    let mut turns = self.turns.lock().expect("no test thread panicked");
                    if turns.begun == turns.announced {
                        return;
                    }
                    turns.begun += 1;
                    let run = turns.begun;
                    drop(turns);
                    self.change_and_wait(|_| {}, |turns| turns.blocked >= run);
                }
                salsa::EventKind::WillBlockOn { .. } => {
                    self.change_and_wait(|turns| turns.blocked += 1, |_| true);
                }
                _ => {}
            }
        }
    }

    /// A thread that waits for another one's run of a query reads the form that stopped it as an answer, at its first
    /// ask. The order is forced: each run is held until the thread waits for it, for more asks than a caller makes.
    #[test]
    fn a_thread_that_waits_for_a_query_reads_the_phase_that_stops_it() {
        const RUNS_MAX: usize = 7;
        let turns: Arc<TurnsShared> = Arc::default();
        let events = turns.clone();
        let layout =
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") };
        let mut database =
            Database::with_events(layout, 8, shaders_refused, Box::new(move |event| events.event_meet(&event)));
        let groups = "scope main;\n\nconst .{ meta } := value;\nconst GROUPS := meta.precedence_groups(.{});\n";
        database.apply_edit(&[MAIN, "/language/core.nl"].map(PathBuf::from), vec![read(groups), read(OPERATORS_CORE)]);

        let waiting = |database: Database, turns: &TurnsShared| {
            let mut asked = 0;
            let part = catch_unwind(AssertUnwindSafe(|| {
                database.part_ask(|| {
                    asked += 1;
                    if asked <= RUNS_MAX {
                        turns.change_and_wait(|turns| turns.announced += 1, |turns| turns.begun == turns.announced);
                    }
                    drop(database.precedence_table());
                })
            }));
            let is_passed = database.form_passed().is_some();
            turns.change_and_wait(|turns| turns.is_ended = true, |_| true);
            assert!(part.is_ok_and(|part| part.is_none()) && is_passed, "the form stops the part and leaves no panic");
            assert_eq!(asked, 1, "the first ask answers");
        };
        let work = move |(turn, database): (usize, Database)| {
            if turn == 0 {
                waiting(database, &turns);
            } else if turns.change_and_wait(|_| {}, |turns| turns.announced == turn) {
                assert!(supported(|| drop(database.precedence_table())).is_err(), "the table meets the form");
            }
        };
        let executor = harness::jobs::ThreadExecutor::new(RUNS_MAX + 1);
        let threads: Vec<(usize, Database)> = (0..=RUNS_MAX).map(|turn| (turn, database.clone())).collect();
        for ended in harness::jobs::map(&executor, threads, Arc::new(work)) {
            assert!(ended.is_ok(), "{:?}", ended.err());
        }
    }

    thread_local! {
        /// Whether the next query this thread runs waits until the other thread runs one too.
        static HOLDS_NEXT_QUERY: Cell<bool> = const { Cell::new(false) };
    }

    /// Where two threads meet, each inside its first query.
    struct CycleMeeting {
        both_run: std::sync::Barrier,
        /// How often one of them waited for the other's query.
        waited: AtomicU64,
    }

    impl CycleMeeting {
        fn event_meet(&self, event: &salsa::Event) {
            if matches!(event.kind, salsa::EventKind::WillExecute { .. }) && HOLDS_NEXT_QUERY.replace(false) {
                self.both_run.wait();
            }
            if matches!(event.kind, salsa::EventKind::WillBlockOn { .. }) {
                self.waited.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    /// A question to a declaration that a cycle holds. The answer is text without ids, which depend on who asked first.
    #[derive(Clone, Copy)]
    struct CycleQuestion {
        name: &'static str,
        ask: fn(&Database, Declaration) -> String,
    }

    fn codes_text(diagnostics: &[Diagnostic]) -> String {
        format!("{:?}", diagnostics.iter().map(|found| found.code).collect::<Vec<_>>())
    }

    const ASK_SIGNATURE: fn(&Database, Declaration) -> String = |database, declaration| {
        let signature = database.declaration_signature(declaration);
        format!("{} {}", signature.is_cyclic, codes_text(&signature.diagnostics))
    };
    const ASK_BODY: fn(&Database, Declaration) -> String = |database, declaration| {
        let body = database.body_check(declaration);
        format!("{} {}", body.is_cyclic, codes_text(&body.diagnostics))
    };
    const ASK_VALUE: fn(&Database, Declaration) -> String = |database, declaration| {
        format!("{}", constant_value(database, Instance::of(database, declaration)).outcome.is_ok())
    };
    const ASK_SHAPE: fn(&Database, Declaration) -> String =
        |database, declaration| format!("{}", shape_requirement(database, declaration).is_some());

    const ASK_STATED: fn(&Database, Declaration) -> String =
        |database, declaration| format!("{}", shape_constant_types(database, declaration).len());

    /// Programs with a cycle, each with two or more questions to members of it.
    const CYCLES: &[(&str, &[CycleQuestion])] = &[
        (
            "const ZULU: u64 = yankee();\nconst yankee := fn() -> u64 { return ALPHA; };\nconst ALPHA: u64 = ZULU;\n",
            &[
                CycleQuestion { name: "ZULU", ask: ASK_VALUE },
                CycleQuestion { name: "ALPHA", ask: ASK_VALUE },
                CycleQuestion { name: "yankee", ask: ASK_BODY },
            ],
        ),
        (
            "const Crate := struct { counts: u64[COUNT]; };\nconst COUNT: u64 = count_of();\n\
             const count_of := fn() -> u64 {\n    let counts := &held().counts;\n    return 1;\n};\n\
             const held := fn() -> *Crate { return held(); };\n",
            &[
                CycleQuestion { name: "Crate", ask: ASK_SIGNATURE },
                CycleQuestion { name: "COUNT", ask: ASK_VALUE },
                CycleQuestion { name: "count_of", ask: ASK_BODY },
            ],
        ),
        (
            "const SIZE: u64 = size_of();\nconst size_of := fn() -> u64 { let held := other(); return held; };\n\
             const other := fn() -> u64 { let sizes: *u64[SIZE] = sizes_of(); return 1; };\n\
             const sizes_of := fn() -> *u64[SIZE] { return sizes_of(); };\n",
            &[
                CycleQuestion { name: "SIZE", ask: ASK_VALUE },
                CycleQuestion { name: "other", ask: ASK_BODY },
                CycleQuestion { name: "sizes_of", ask: ASK_SIGNATURE },
            ],
        ),
        (
            "const Crate := struct { weight: u64; };\n\
             const Crate.sum: fn(value: *Self, counts: u64[COUNT]) -> u64;\nconst COUNT: u64 = count_of();\n\
             const count_of := fn() -> u64 { let crated := Crate.{ weight = 1 }; return 3; };\n",
            &[
                CycleQuestion { name: "Crate", ask: ASK_SHAPE },
                CycleQuestion { name: "Crate.sum", ask: ASK_SIGNATURE },
                CycleQuestion { name: "count_of", ask: ASK_BODY },
            ],
        ),
        (
            "const Wide := struct {};\nconst Wide.bits: u32;\nconst Wide.lanes: u8[WIDTH];\n\
             const Byte := struct { held: u8; };\nconst Byte.bits := 5;\nconst Byte.lanes := 5;\n\
             const WIDTH: u64 = width_of(Byte);\n\
             const width_of := fn(T: type) -> u64 requires T: Wide { let bits := T.bits; return 1; };\n",
            &[
                CycleQuestion { name: "Wide", ask: ASK_STATED },
                CycleQuestion { name: "Wide.lanes", ask: ASK_SIGNATURE },
                CycleQuestion { name: "WIDTH", ask: ASK_VALUE },
            ],
        ),
        (
            "const ring := scope \"ring\"(.{ slots = LENGTH });\nconst LENGTH: u64 = length_of();\n\
             const length_of := fn() -> u64 { return ring.total; };\n",
            &[
                CycleQuestion { name: "ring", ask: ASK_SIGNATURE },
                CycleQuestion { name: "LENGTH", ask: ASK_VALUE },
                CycleQuestion { name: "length_of", ask: ASK_BODY },
            ],
        ),
        (
            "const .{ total } := scope \"ring\"(.{ slots = LENGTH });\nconst LENGTH: u64 = length_of();\n\
             const length_of := fn() -> u64 { return total; };\n",
            &[
                CycleQuestion { name: "total", ask: ASK_SIGNATURE },
                CycleQuestion { name: "LENGTH", ask: ASK_VALUE },
                CycleQuestion { name: "length_of", ask: ASK_BODY },
            ],
        ),
        (
            "const alfa := scope \"ring\"(.{ slots = zulu.total });\n\
             const zulu := scope \"ring\"(.{ slots = alfa.total });\n\
             const READ: u64 = alfa.total;\n",
            &[
                CycleQuestion { name: "alfa", ask: ASK_SIGNATURE },
                CycleQuestion { name: "zulu", ask: ASK_SIGNATURE },
                CycleQuestion { name: "READ", ask: ASK_SIGNATURE },
            ],
        ),
        (
            "const alfa := scope \"ring\"(.{ slots = mike.total });\n\
             const mike := scope \"ring\"(.{ slots = BETWEEN });\n\
             const zulu := scope \"ring\"(.{ slots = alfa.total });\n\
             const BETWEEN: u64 = zulu.total + 1;\n",
            &[
                CycleQuestion { name: "alfa", ask: ASK_SIGNATURE },
                CycleQuestion { name: "BETWEEN", ask: ASK_SIGNATURE },
                CycleQuestion { name: "zulu", ask: ASK_SIGNATURE },
            ],
        ),
        (
            "const alfa := scope \"ring\"(.{ slots = zulu.counted() });\n\
             const zulu := scope \"ring\"(.{ wide = u8.(alfa.total) });\n\
             const reads := fn() -> u64 { return alfa.total + zulu.counted(); };\n",
            &[
                CycleQuestion { name: "alfa", ask: ASK_SIGNATURE },
                CycleQuestion { name: "zulu", ask: ASK_SIGNATURE },
                CycleQuestion { name: "reads", ask: ASK_BODY },
            ],
        ),
    ];

    /// A program whose import leads to 256 scopes, each of which asks as many queries as a whole program of `CYCLES`.
    const GROWING: (&str, &[CycleQuestion]) = (
        "const more := scope \"grow\"(.{ count = 2 });\n\
         const FIRST: u64 = more.total;\n\
         const reads := fn() -> u64 { return more.counted(); };\n",
        &[
            CycleQuestion { name: "more", ask: ASK_SIGNATURE },
            CycleQuestion { name: "FIRST", ask: ASK_SIGNATURE },
            CycleQuestion { name: "reads", ask: ASK_BODY },
        ],
    );

    const RING: &str = "scope ring(slots: u64 = 8, wide: u8 = 1);\n\npub const total: u64 = slots;\n\
        pub const counted := fn() -> u64 { return slots; };\n";
    /// It leads to itself under ever new arguments.
    const GROW: &str = "scope grow(count: u64 = 1);\n\nconst next := scope \"grow\"(.{ count = count + 1 });\n\
        pub const total: u64 = next.total;\npub const counted := fn() -> u64 { return next.counted(); };\n";

    /// The library's files that a literal of a struct needs and the file that `program` imports, in a database that tells
    /// `events` what its queries do.
    fn library_database(program: &str, events: Box<dyn Fn(salsa::Event) + Send + Sync>) -> Database {
        let layout =
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") };
        let mut database = Database::with_events(layout, 2, shaders_refused, events);
        // `grow.nl` leads to its 256 scopes in every program that holds it.
        let (imported_path, imported) = match program.contains("\"grow\"") {
            true => ("/project/grow.nl", GROW),
            false => ("/project/ring.nl", RING),
        };
        let texts = [include_str!("../../../lib/language/core.nl"), include_str!("../../../lib/std/meta.nl"), imported];
        let paths = ["/language/core.nl", "/std/meta.nl", imported_path].map(PathBuf::from);
        database.apply_edit(&paths, texts.map(read).into());
        database
    }

    /// A program in a database that nothing has checked, whose queries tell `meeting`, and its root file.
    fn cycle_database(program: &str, meeting: Arc<CycleMeeting>) -> (Database, SourceFile) {
        let mut database = library_database(program, Box::new(move |event| meeting.event_meet(&event)));
        database.apply_edit(&[PathBuf::from(MAIN)], vec![read(&format!("scope main;\n\n{program}"))]);
        let file = database.file(Path::new(MAIN)).expect("the root file is loaded");
        (database, file)
    }

    fn cycle_question_ask(database: &Database, file: SourceFile, question: CycleQuestion) -> String {
        let declarations = database.declarations(file);
        let named = declarations.into_iter().find(|&found| declaration_name(database, found) == question.name);
        HOLDS_NEXT_QUERY.set(true);
        (question.ask)(database, named.expect("the program declares the name"))
    }

    /// Asks two questions of one program at once, each on a thread that waits inside its first query for the other: both
    /// get the answers of one thread, and so does whoever checks the file next. Gives how often one waited for the
    /// other's query.
    fn cycle_pair_ask(program: &str, pair: [CycleQuestion; 2]) -> u64 {
        let meeting_of = |threads: usize| {
            Arc::new(CycleMeeting { both_run: std::sync::Barrier::new(threads), waited: AtomicU64::new(0) })
        };
        let expected = pair.map(|question| {
            let (database, file) = cycle_database(program, meeting_of(1));
            Ok(cycle_question_ask(&database, file, question))
        });
        let case = format!("{program}asked {} and {}", pair[0].name, pair[1].name);
        let meeting = meeting_of(2);
        let (database, file) = cycle_database(program, meeting.clone());
        // What finds a declaration is no part of the cycle and runs before the two meet.
        database.declarations(file);
        let asks = pair.iter().map(|&question| (database.clone(), question)).collect();
        let work = move |(database, question): (Database, CycleQuestion)| cycle_question_ask(&database, file, question);
        let answers = harness::jobs::map(&harness::jobs::ThreadExecutor::new(2), asks, Arc::new(work));
        assert_eq!(answers, expected, "{case}");
        let waited = meeting.waited.load(Ordering::Relaxed);
        let (alone, alone_file) = cycle_database(program, meeting_of(1));
        let [found, expected] =
            [(&database, file), (&alone, alone_file)].map(|(database, file)| database.file_check_diagnostics(file));
        assert_eq!(found, expected, "the file's check: {case}");
        waited
    }

    /// How often the pairs of a program are asked until one thread waits for the other: nearly always the first round has
    /// one that does.
    const CYCLE_ROUNDS_MAX: usize = 1000;

    /// Two threads each inside a query of one cycle, where one comes to wait for the other and the other closes the
    /// cycle, R-198. The meeting puts both inside, and which of them runs on is the machine's to say: where neither came
    /// to wait, one having ended before the other went on, the program's pairs are asked again.
    #[test]
    fn a_cycle_that_two_threads_are_inside_at_once_gives_what_one_thread_gets() {
        for &(program, questions) in CYCLES.iter().chain([&GROWING]) {
            let pairs_ask = || -> u64 {
                let is_other = |first: &CycleQuestion, second: &CycleQuestion| first.name != second.name;
                let pairs = questions.iter().flat_map(|first| questions.iter().map(move |second| [*first, *second]));
                pairs.filter(|[first, second]| is_other(first, second)).map(|pair| cycle_pair_ask(program, pair)).sum()
            };
            assert!((0..CYCLE_ROUNDS_MAX).any(|_| pairs_ask() > 0), "no thread ever waited for the other: {program}");
        }
    }

    /// Where the edit comes in a check: at its `boundary`th read of a query, which waits until the edit stops it.
    #[derive(Default)]
    struct EditMeeting {
        boundary: u64,
        reads: AtomicU64,
        is_reached: std::sync::Mutex<bool>,
        is_stopped: std::sync::Mutex<bool>,
        changed: std::sync::Condvar,
    }

    impl EditMeeting {
        fn tell(&self, told: &std::sync::Mutex<bool>, is_so: bool) {
            *told.lock().expect("no test thread panicked") = is_so;
            self.changed.notify_all();
        }

        fn wait(&self, told: &std::sync::Mutex<bool>) {
            let told = told.lock().expect("no test thread panicked");
            drop(self.changed.wait_while(told, |told| !*told).expect("no test thread panicked"));
        }

        fn event_meet(&self, event: &salsa::Event) {
            if matches!(event.kind, salsa::EventKind::DidSetCancellationFlag) {
                self.tell(&self.is_stopped, true);
            }
            let is_read = CHECK_IS_EDITED.get() && matches!(event.kind, salsa::EventKind::WillCheckCancellation);
            if is_read && self.reads.fetch_add(1, Ordering::Relaxed) == self.boundary {
                self.tell(&self.is_reached, true);
                self.wait(&self.is_stopped);
            }
        }
    }

    thread_local! {
        /// Whether this thread runs the check that the edit stops.
        static CHECK_IS_EDITED: Cell<bool> = const { Cell::new(false) };
    }

    /// A count whose value a function on a cycle gives, and which is checked before any member of the cycle, so its check
    /// goes on once the cycle has ended.
    const COUNT_BESIDE_A_CYCLE: &str = "const LENGTH: u64 = length_of();\nconst read := fn() -> u64 {\n    \
        const COUNT: u64 = pass();\n    let held: u8[COUNT] = .{};\n    return held.count;\n};\n\
        const pass := fn() -> u64 { return length_of(); };\n\
        const length_of := fn() -> u64 { let held: u8[LENGTH] = .{}; return held.count; };\n";

    /// What one of two threads does with its handle of a database.
    enum Side {
        Check { reader: Database, file: SourceFile },
        Edit { database: Database, texts: Vec<SourceText> },
    }

    impl Side {
        /// Gives the edited database back.
        fn run(self, meeting: &EditMeeting) -> Option<Database> {
            match self {
                Self::Check { reader, file } => {
                    CHECK_IS_EDITED.set(true);
                    let _ = reader.read_catch(|reader| drop(reader.file_check_diagnostics(file)));
                    CHECK_IS_EDITED.set(false);
                    meeting.tell(&meeting.is_reached, true);
                    None
                }
                Self::Edit { mut database, texts } => {
                    meeting.wait(&meeting.is_reached);
                    database.apply_edit(&[PathBuf::from(MAIN)], texts);
                    Some(database)
                }
            }
        }
    }

    const GROWING_READS_APART: usize = 997;

    /// An edit that stops a check at any read of a query leaves nothing behind: the next check gives what a database gives
    /// that never held another text, R-081.
    #[test]
    fn an_edit_at_any_read_of_a_check_leaves_the_next_check_as_a_fresh_one() {
        let executor = harness::jobs::ThreadExecutor::new(2);
        let main_path = [PathBuf::from(MAIN)];
        let main_file = |database: &Database| database.file(Path::new(MAIN)).expect("the root file is loaded");
        // The error of a scope without end stands in the file that it is a scope of.
        let errors_of = |database: &Database| {
            let files = [MAIN, "/project/grow.nl"].map(|path| database.file(Path::new(path)));
            files.into_iter().flatten().map(|file| database.file_check_diagnostics(file)).collect::<Vec<_>>()
        };
        let programs = CYCLES.iter().map(|&(program, _)| program).chain([COUNT_BESIDE_A_CYCLE]);
        // A check of the last one takes as long as all others, so the edit comes at some of its reads.
        for (program, reads_apart) in programs.map(|program| (program, 1)).chain([(GROWING.0, GROWING_READS_APART)]) {
            // Another signature has the check that is stopped run every query again, another value the next check few.
            let texts = |count: u32, value: u32| {
                let edited = format!("const sized := fn(given: *u8[{count}]) {{}};\nconst EDITED: u64 = {value};\n");
                vec![read(&format!("scope main;\n\n{edited}{program}"))]
            };
            let mut fresh = library_database(program, Box::new(|_| {}));
            fresh.apply_edit(&main_path, texts(2, 2));
            let expected = errors_of(&fresh);
            assert!(expected.iter().any(|errors| !errors.is_empty()), "the cycle is an error: {program}");

            for boundary in (0..).step_by(reads_apart) {
                let meeting = Arc::new(EditMeeting { boundary, ..EditMeeting::default() });
                let events = meeting.clone();
                let mut database = library_database(program, Box::new(move |event| events.event_meet(&event)));
                database.apply_edit(&main_path, texts(1, 1));
                let file = main_file(&database);
                assert_eq!(errors_of(&database), expected, "before any edit: {program}");
                database.apply_edit(&main_path, texts(2, 1));

                meeting.tell(&meeting.is_stopped, false);
                let sides =
                    vec![Side::Check { reader: database.clone(), file }, Side::Edit { database, texts: texts(2, 2) }];
                let met = meeting.clone();
                let ended = harness::jobs::map(&executor, sides, Arc::new(move |side: Side| side.run(&met)));
                let database = ended.into_iter().find_map(|side| side.expect("neither thread panics"));
                let found = errors_of(&database.expect("the edit gives it back"));
                assert_eq!(found, expected, "after an edit at read {boundary} of the check: {program}");
                if meeting.reads.load(Ordering::Relaxed) <= boundary {
                    break;
                }
            }
        }
    }

    /// An echo is the crash of another thread and no form of a later phase, so it goes on.
    #[test]
    fn an_echo_is_no_form() {
        let echo = || -> () { resume_unwind(Box::new(salsa::Cancelled::PropagatedPanic)) };
        let ended = catch_unwind(|| answer_or_phase(Owner::Check, echo));
        assert!(ended.is_err_and(|payload| panic_is_echo(payload.as_ref())));
    }

    /// The codes of the file's check beside a prelude that declares `void`, each with its line.
    fn check_codes(text: &str) -> Vec<(Code, usize)> {
        file_codes([CORE, text], MAIN)
    }

    /// The codes of the check of `path`, the prelude or the main file of those two texts, each with its line. It is the
    /// file a command names, so it is read whole.
    fn file_codes(texts: [&str; 2], path: &str) -> Vec<(Code, usize)> {
        let mut database = database();
        database.roots_set(vec![PathBuf::from(path)]);
        let paths = ["/language/core.nl", MAIN];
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
        let codes = |core: &str| file_codes([core, "scope main;\n"], "/language/core.nl");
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
        assert_eq!(
            file_codes([&core, broken], "/language/core.nl"),
            [],
            "the prelude asks no signature of the main file"
        );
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
        assert_eq!(file_codes([&core, "scope main;\n"], "/language/core.nl"), [(Code::NameTaken, 4)]);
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
        let layout =
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") };
        let events = move |event: salsa::Event| {
            if let salsa::EventKind::DidValidateMemoizedValue { database_key }
            | salsa::EventKind::WillExecute { database_key } = event.kind
            {
                log.lock().expect("no test thread panicked").push(database_key);
            }
        };
        let mut database = Database::with_events(layout, 8, shaders_refused, Box::new(events));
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

    /// A form of a later phase keeps each query that meets it from an answer and not from its memo: however many ask, it
    /// runs once. The mark stops the signature of `void`, and `waits` its callers' walk.
    #[test]
    fn a_form_of_a_later_phase_runs_no_query_twice_for_one_input() {
        let core = void_waiting();
        let waits = "\nconst waits := fn(value: $T) {\n    asm(.x86_64) { \"nop\" }\n};\n\nconst main := fn() {\n    waits(true);\n};\n";
        let main = USER.to_owned() + waits;
        for (core, roots) in [(core.as_str(), &["/language/core.nl"][..]), (OPERATORS_CORE, &[])] {
            let ask = |database: &Database| {
                database.files().iter().for_each(|&file| {
                    database.file_check(file);
                });
                assert!(database.form_reached().is_some(), "the program holds a form of a later phase");
            };
            let visited = memos_visited(&[(MAIN, &main), ("/language/core.nl", core)], roots, &main, |_| {}, ask);
            let mut runs: BTreeMap<&String, usize> = BTreeMap::new();
            visited.iter().for_each(|key| *runs.entry(key).or_default() += 1);
            runs.retain(|_, count| *count > 1);
            assert!(runs.is_empty(), "{roots:?}: {runs:?}");
        }
    }

    /// `body` without the `query_run` around its `answer_or_phase`, which reads a table and asks no query.
    fn circle_step_removed(body: &str) -> String {
        let step = body.split_once("    Subject::").and_then(|(traced, step)| {
            let (subject, run) = step.split_once(").query_run(db, ")?;
            let (cyclic, kept) = run.split_once(", || {\n    ")?;
            let is_plain = !subject.contains("db") && !cyclic.contains('(');
            is_plain.then_some(format!("{traced}{}", kept.strip_suffix("\n    })")?))
        });
        step.unwrap_or_else(|| body.to_owned())
    }

    /// Whether a query, given from its attribute on, answers with what it kept and does nothing outside
    /// `answer_or_phase` but trace.
    fn query_keeps_its_phase(query: &str) -> bool {
        let (signature, body) = query.split_once(" {\n").expect("a query has a body");
        let body = body.split("\n}").next().unwrap_or_default();
        let body = &circle_step_removed(body);
        let Some((traced, kept)) = body.split_once("    answer_or_phase(") else { return false };
        // A probe reads at most the program's list of files, an input.
        let only_traces = traced.lines().all(|line| {
            let asks = line.matches("(db").count() - line.matches("program.files(db").count();
            asks == 0
                && ["    let _span = harness::probe!(", "    harness::counter!("]
                    .iter()
                    .any(|start| line.starts_with(start))
        });
        let mut depth = 1;
        let closed = kept.find(|character| {
            depth += match character {
                '(' => 1,
                ')' => -1,
                _ => 0,
            };
            depth == 0
        });
        signature.contains("-> Kept<") && only_traces && closed.is_some_and(|closed| closed + 1 == kept.len())
    }

    /// A file added outside a load is not parsed for it, so its tokens have to tell what its summary will.
    #[test]
    fn the_tokens_of_a_text_tell_what_its_summary_does_with_scope_parameters() {
        for text in [
            "scope main;\nconst ring := scope \"ring\";\nconst sum := fn(scopes: u8) {};\n",
            "scope main(slots: u64 = 8) requires slots > 0;\n",
            "// scope \"ring\"(\nscope main;\nconst ring := scope \"a(b\"/* ; */(.{ slots = 1 });\n",
            "scope main // the ring\n;\nconst .{ total } := scope \"ring\"(.{});\n",
            "scope main;\nconst ring := scope /* it */ \"ring\"(.{});\nconst scoped := (1);\n",
            "scope main;\nconst ring := scope \"ri\\\"ng\"(.{ slots = 1 });\n",
            "scope   main/* it */(slots: u64 = 8);\nconst ring := scope \"ring\"; // a scope (a file)\n",
        ] {
            let source = SourceText::read(text.as_bytes().to_vec());
            let summary = summary_build(&tree_of(Path::new(MAIN), &source), source.bytes(), false);
            let by_summary = ScopeParameterUse::of_summary(&summary);
            assert_eq!(ScopeParameterUse::of_text(source.bytes()), by_summary, "{text}");
            let Some(outline) = outline::outline_read(source.bytes()) else { continue };
            let by_outline = ScopeParameterUse::of_outline(&outline, source.bytes());
            assert_eq!(by_outline.gives_arguments, by_summary.gives_arguments, "the outline of {text}");
        }
    }

    /// Every query keeps the phase that stops it: one that let it pass as a panic would have a thread that waits for it
    /// ask again, and leave salsa without what it read.
    #[test]
    fn every_query_keeps_the_phase_that_stops_it() {
        let source = include_str!("database.rs");
        let (queries, _) = source.split_once("\n#[cfg(test)]\nmod tests").expect("the tests stand last");
        let queries: Vec<&str> = queries.split("\n#[salsa::tracked").skip(1).collect();
        assert!(queries.len() > 50, "{} queries are found", queries.len());
        for query in queries {
            assert!(query_keeps_its_phase(query), "a phase can leave it as a panic: {query}");
        }

        let passes = "]\nfn needs(db: &dyn Db) -> bool {\n    needs_build(db)\n}\n";
        let reads_first =
            "]\nfn needs(db: &dyn Db) -> Kept<bool> {\n    let read = file(db);\n    answer_or_phase(|| read)\n}\n";
        let asks_in_its_probe = "]\nfn needs(db: &dyn Db) -> Kept<bool> {\n    \
                                 let _span = harness::probe!(\"needs\", other(db));\n    answer_or_phase(|| true)\n}\n";
        let asks_after =
            "]\nfn needs(db: &dyn Db) -> Kept<bool> {\n    answer_or_phase(|| true).and_then(|_| other(db))\n}\n";
        let reads_in_its_step = "]\nfn needs(db: &dyn Db) -> Kept<bool> {\n    \
                                 Subject::Body(1).query_run(db, cyclic, || {\n        let read = file(db);\n        \
                                 answer_or_phase(|| read)\n    })\n}\n";
        assert!(!query_keeps_its_phase(passes), "a query that only passes a phase on is refused");
        for asks in [reads_first, asks_in_its_probe, asks_after, reads_in_its_step] {
            assert!(!query_keeps_its_phase(asks), "so is one that asks another outside `answer_or_phase`: {asks}");
        }
    }

    /// `OPERATORS_CORE` whose `void` has a signature that waits: the atomic intrinsics are P9's.
    fn void_waiting() -> String {
        OPERATORS_CORE.replacen("@lang(.void)", "@lang(.void) @intrinsic(\"atomic.load\")", 1)
    }

    /// Inline assembly waits for P8, longer than the other forms a body can hold.
    const WAITS: &str = "\npub const waits := fn(value: u8) {\n    asm(.x86_64) { \"nop\" }\n};\n";

    /// The checks of every file, with the form that stopped each.
    fn checks(database: &Database) -> Vec<(Vec<Diagnostic>, Option<NotSupported>)> {
        let files = database.files().iter();
        files.map(|&file| database.file_check(file)).collect()
    }

    /// An edit of one file checks no body of another that holds a form of a later phase and reads no names of it again:
    /// the phase is kept as an answer is.
    #[test]
    fn an_edit_elsewhere_keeps_the_phase_of_a_body() {
        let core = OPERATORS_CORE.to_owned() + WAITS;
        let edited = USER.replacen("twice(value) + value", "value + twice(value)", 1);
        let ask = |database: &Database| {
            assert!(checks(database).iter().any(|(_, form)| form.is_some()), "a body holds a form of a later phase");
            let core = database.file(Path::new("/language/core.nl")).expect("the program holds the prelude");
            let names = declarations(database, core).into_iter().map(|declared| declaration_names(database, declared));
            assert!(names.filter(|names| names.waits_for.is_some()).count() == 1, "and so do its names");
        };
        let ran: Arc<std::sync::Mutex<Vec<salsa::DatabaseKeyIndex>>> = Arc::default();
        let log = ran.clone();
        let events = move |event: salsa::Event| {
            if let salsa::EventKind::WillExecute { database_key } = event.kind {
                log.lock().expect("no test thread panicked").push(database_key);
            }
        };
        let layout =
            Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") };
        let mut database = Database::with_events(layout, 8, shaders_refused, Box::new(events));
        database.roots_set(vec![PathBuf::from("/language/core.nl")]);
        database.apply_edit(&[MAIN, "/language/core.nl"].map(PathBuf::from), vec![read(USER), read(&core)]);
        ask(&database);
        database.apply_edit(&[PathBuf::from(MAIN)], vec![read(&edited)]);
        ran.lock().expect("no test thread panicked").clear();
        ask(&database);
        let ran = ran.lock().expect("no test thread panicked").clone();
        let ran: Vec<String> =
            salsa::Database::attach(&database, |_| ran.iter().map(|key| format!("{key:?}")).collect());
        let bodies = ran.iter().filter(|key| key.starts_with("body_check_or_phase(")).count();
        assert_eq!(bodies, 1, "the body of the edit alone: {ran:?}");
        let names = ran.iter().filter(|key| key.starts_with("declaration_names_or_phase(")).count();
        assert_eq!(names, 0, "the names of no declaration beside it: {ran:?}");
    }

    /// A body of an outlined file that waits for a later phase is named where its function starts, as one of a file read
    /// whole is, and not at the start of the file.
    #[test]
    fn a_waiting_body_of_an_outlined_file_is_named_at_its_function() {
        let core = OPERATORS_CORE.to_owned() + WAITS + &WAITS.replace("waits", "waits_too");
        let main = "scope main;\n\nconst main := fn() {\n    waits(1);\n    waits_too(1);\n};\n";
        let starts = ["pub const waits :=", "pub const waits_too :="].map(|declared| core.find(declared));
        for roots in [&[][..], &["/language/core.nl"]] {
            let mut database = database();
            database.roots_set(roots.iter().map(PathBuf::from).collect());
            database.apply_edit(&[MAIN, "/language/core.nl"].map(PathBuf::from), vec![read(main), read(&core)]);
            let file = database.file(Path::new("/language/core.nl")).expect("the program holds the prelude");
            assert_eq!(database.is_outlined(file), roots.is_empty(), "a file the command names is read whole");
            let mut waiting = Vec::new();
            let checked = database.file_check_by(file, &mut |at, step| {
                let found = supported(|| step(&database));
                if found.as_ref().map_or(true, |found| found.waits_for.is_some()) {
                    waiting.push(Some(at as usize));
                }
                Ok::<_, NotSupported>(found.ok())
            });
            assert!(checked.is_ok());
            waiting.sort_unstable();
            waiting.dedup();
            assert_eq!(waiting, starts, "{roots:?}");
        }
    }

    /// An edit that takes a form of a later phase away, or brings one, changes the answer of all that read it: in the body
    /// itself, in the signature of `void`, and in the precedence groups.
    #[test]
    fn an_edit_of_a_form_of_a_later_phase_is_noticed_by_all_that_read_it() {
        const OPERATORS: &str = "/project/operators.nl";
        const GROUPS: &str =
            "scope operators;\n\nconst .{ meta } := value;\nconst GROUPS := meta.precedence_groups(.{});\n";
        let cases = [
            (
                "/language/core.nl",
                OPERATORS_CORE.to_owned() + WAITS,
                OPERATORS_CORE.to_owned() + &WAITS.replace("asm(.x86_64) { \"nop\" }", "let low := value;"),
            ),
            ("/language/core.nl", void_waiting(), OPERATORS_CORE.to_owned()),
            (OPERATORS, GROUPS.to_owned(), "scope operators;\n".to_owned()),
        ];
        for (path, waiting, clean) in cases {
            let loaded = |text: &str| {
                let mut database = database();
                database.roots_set(vec![PathBuf::from("/language/core.nl")]);
                let files = [(MAIN, USER), (OPERATORS, "scope operators;\n"), ("/language/core.nl", OPERATORS_CORE)];
                let texts = files.map(|(of, held)| read(if of == path { text } else { held }));
                database.apply_edit(&files.map(|(of, _)| PathBuf::from(of)), texts.into());
                database
            };
            let fresh = [&waiting, &clean].map(|text| checks(&loaded(text)));
            assert!(fresh[0].iter().any(|(_, form)| form.is_some()), "a form of a later phase: {waiting}");
            assert!(fresh[1].iter().all(|(_, form)| form.is_none()), "none: {clean}");
            let mut database = loaded(&waiting);
            assert_eq!(checks(&database), fresh[0], "{waiting}");
            for (text, expected) in [(&clean, &fresh[1]), (&waiting, &fresh[0]), (&clean, &fresh[1])] {
                database.apply_edit(&[PathBuf::from(path)], vec![read(text)]);
                assert_eq!(&checks(&database), expected, "{text}");
            }
        }
    }

    thread_local! {
        /// How many kept phases `answer_or_raise` raised on this thread.
        pub(super) static PHASES_RAISED: Cell<u64> = const { Cell::new(0) };
    }

    /// What reads the parts of a program past a form of a later phase takes the kept phase as a value: neither another
    /// body that holds such a form nor another ask raises one more panic.
    #[test]
    fn the_phases_raised_do_not_grow_with_the_bodies_that_hold_one() {
        let raised = |functions: usize, asks: usize| {
            let declared =
                |index| format!("\nconst waits_{index} := fn(value: $T) {{\n    asm(.x86_64) {{ \"nop\" }}\n}};\n");
            let call = |index| format!("    waits_{index}(true);\n");
            let generics: String = (0..functions).map(declared).collect();
            let calls: String = (0..functions).map(call).collect();
            let main = format!("{USER}{generics}\nconst main := fn() {{\n{calls}}};\n");
            let mut database = database();
            let paths = [MAIN, "/language/core.nl"].map(PathBuf::from);
            database.apply_edit(&paths, vec![read(&main), read(OPERATORS_CORE)]);
            let before = PHASES_RAISED.with(Cell::get);
            for _ in 0..asks {
                database.program_ask();
                let found = database.instances_found();
                // The function of the outlined prelude that the program calls is among them, without arguments.
                let generic = found.reached.iter().filter(|(_, instance)| !instance.arguments(&database).is_empty());
                assert_eq!(generic.count(), functions, "every instance is found past the forms");
                assert!(database.form_passed().is_some(), "the functions hold a form of a later phase");
            }
            PHASES_RAISED.with(Cell::get) - before
        };
        let few = raised(2, 1);
        assert_eq!(raised(20, 1), few, "one more body raises none");
        assert_eq!(raised(2, 5), few, "one more ask raises none");
    }

    /// A signature that waits for a later phase is raised by its own step, and not once more by its clause, its body
    /// and its entry. The check of the file's scope raises the first one again.
    #[test]
    fn the_check_of_a_file_raises_each_refused_signature_once() {
        let raised = |functions: usize| {
            let declared = |index| format!("\nconst refused_{index} := fn(values: ...u8) {{\n}};\n");
            let source = format!("scope main;\n{}", (0..functions).map(declared).collect::<String>());
            let paths = [MAIN, "/language/core.nl"].map(PathBuf::from);
            let mut database = database();
            database.apply_edit(&paths, vec![read(&source), read(OPERATORS_CORE)]);
            let file = database.file(Path::new(MAIN)).expect("the edit loads the file");
            let before = PHASES_RAISED.with(Cell::get);
            let (diagnostics, forms) = database.file_check_alone(file);
            assert_eq!(diagnostics, [], "a form of a later phase is no error");
            assert!(forms.stopped.is_some(), "and stops the check");
            PHASES_RAISED.with(Cell::get) - before
        };
        assert_eq!(raised(9) - raised(1), 8, "one for each signature");
    }

    const USER: &str = "scope main;\n\nconst tripled := fn(value: u8) -> u8 {\n    return twice(value) + value;\n};\n";

    #[test]
    fn a_project_edit_verifies_a_std_memo_without_its_inputs() {
        let edited = USER.replacen("twice(value) + value", "value + twice(value)", 1);
        let files = [(MAIN, USER), ("/language/core.nl", OPERATORS_CORE)];
        let ask = |database: &Database| {
            file_ask(database, "/language/core.nl");
            file_ask(database, MAIN);
        };
        let visited = memos_visited(&files, &["/language/core.nl"], &edited, ask, ask);
        let count = |query: &str| visited.iter().filter(|key| key.starts_with(&format!("{query}_or_phase("))).count();
        assert_eq!(count("file_parse"), 0, "apply_edit parsed main.nl, and nothing reads a std tree: {visited:?}");
        assert_eq!(count("language_item"), 1, "the one item it names, verified by itself: {visited:?}");
        assert_eq!(count("language_items"), 0, "nor all of std's items: {visited:?}");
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
            let mut files = vec![(MAIN, USER), ("/language/core.nl", OPERATORS_CORE)];
            files.extend(texts.iter().map(|(path, text)| (path.as_str(), text.as_str())));
            let before = |database: &Database| files.iter().for_each(|(path, _)| file_ask(database, path));
            memos_visited(&files, &[], &edited, before, |database| file_ask(database, MAIN))
        };
        let (few, many) = (visits(1), visits(20));
        assert_eq!(few.len(), many.len(), "the edit's work grows with the program: {many:?}");
    }
}
