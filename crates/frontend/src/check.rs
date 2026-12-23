//! The checker, COMPILER_SPEC, Pipeline: names, types, signatures and bodies over what week 4 reaches, PROJECT_SPEC,
//! Week 4. `declaration_signature` reads a declaration's signature copy alone and gives its parameter and result types,
//! a struct's fields, an import's file or a constant's value, with the marks of R-401, R-247 and R-057 checked;
//! `body_check` reads its body copy and the signatures it names and gives a `CheckedBody`, flat arrays of typed
//! expressions and statements that the lowering reads and nothing else. Both are plain functions here, called by the
//! queries of `database.rs`, and their diagnostics are positioned in the declaration's copy, which
//! `Database::declaration_diagnostics` moves to the file.
//!
//! A file that did not read or parse is not checked, and a name that finds nothing where such a file could have
//! declared it gives the error type without a diagnostic, so every mistake is one diagnostic, R-380. What a later
//! phase brings ends the run as not supported yet, at the phase that brings it.

use std::collections::BTreeMap;
use std::hash::{Hash as _, Hasher as _};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use crate::database::{
    self as queries, Declaration, DeclarationKind, DeclarationSyntax, DeclarationTable, NameEntry, Program, SourceFile,
    declaration_name, name_intern, name_text,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::lang::{self, Integer, Intrinsic, IntrinsicProblem, NumberProblem, Operation, Scalar, StringProblem};
use crate::loader::{self, Layout};
use crate::syntax::{Fixity, NodeIndex, NodeKind, SyntaxTree};
use harness::intern::NameId;
use harness::log::Level;

/// The database a query body reads.
pub type Db<'database> = &'database dyn salsa::Database;

/// The prelude's file under the toolchain's `std/`, R-258.
pub const PRELUDE_FILE: &str = "core.nl";

/// The library a `@c_import` of a single file names, the platform's C library, R-057.
const C_LIBRARY: &str = "c";

/// The pointer levels a type holds at most, the bits of `Type::mutable`.
const POINTER_LEVELS_MAX: u8 = 8;

// ------------------------------------------------------------------------------------------------------------ types

/// What a type is below its pointers: the error type, a scalar, or a declared type by its declaration.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Base {
    Error,
    Scalar(Scalar),
    Named(Declaration),
}

// temporary(type_key): until P1a
/// A type as week 4 checks it, by value and without a pool: its base under `pointers` levels of pointer, bit `i` of
/// `mutable` set when level `i`, counted from the outermost, is `*mut`. The error type is the type of what a diagnostic
/// already reported, and every operation over it is silent.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Type {
    pub base: Base,
    pub pointers: u8,
    pub mutable: u8,
}

const _: () = assert!(size_of::<Base>() == 8);
const _: () = assert!(size_of::<Type>() == 12);

impl Type {
    pub const ERROR: Type = Type { base: Base::Error, pointers: 0, mutable: 0 };

    pub const fn scalar(scalar: Scalar) -> Self {
        Self { base: Base::Scalar(scalar), pointers: 0, mutable: 0 }
    }

    pub const fn named(declaration: Declaration) -> Self {
        Self { base: Base::Named(declaration), pointers: 0, mutable: 0 }
    }

    /// `*T` or `*mut T` over this type; `None` past the levels a type holds.
    pub fn pointer_to(self, mutable: bool) -> Option<Self> {
        (self.pointers < POINTER_LEVELS_MAX).then(|| Self {
            base: self.base,
            pointers: self.pointers + 1,
            mutable: (self.mutable << 1) | u8::from(mutable),
        })
    }

    /// The type a pointer points to and whether the pointer is `*mut`.
    pub fn pointee(self) -> Option<(Self, bool)> {
        (self.pointers > 0).then(|| {
            (Self { base: self.base, pointers: self.pointers - 1, mutable: self.mutable >> 1 }, self.mutable & 1 == 1)
        })
    }

    pub fn is_error(self) -> bool {
        self.base == Base::Error
    }

    pub fn is_pointer(self) -> bool {
        self.pointers > 0
    }

    pub fn as_scalar(self) -> Option<Scalar> {
        match self.base {
            Base::Scalar(scalar) if self.pointers == 0 => Some(scalar),
            _ => None,
        }
    }

    pub fn as_named(self) -> Option<Declaration> {
        match self.base {
            Base::Named(declaration) if self.pointers == 0 => Some(declaration),
            _ => None,
        }
    }

    /// Whether a value of this type widens into `to` by R-031's integer rule: both integer scalars, `to` the wider.
    /// The checker takes no widening yet; a place that would is P2's, with R-031's join and R-282's second tier.
    pub fn widens_to(self, to: Type) -> bool {
        self.as_scalar().zip(to.as_scalar()).is_some_and(|(from, to)| from.widens_to(to))
    }

    /// The `*` and `*mut ` before the base, outermost first.
    fn pointer_prefix(self) -> String {
        (0..self.pointers).map(|level| if self.mutable >> level & 1 == 1 { "*mut " } else { "*" }).collect()
    }
}

/// The type as a diagnostic writes it: `u8`, `*mut u8`, `String`.
pub fn type_name(db: Db<'_>, written: Type) -> String {
    let base = match written.base {
        Base::Error => "{error}".to_owned(),
        Base::Scalar(scalar) => scalar.name().to_owned(),
        Base::Named(declaration) => declaration_name(db, declaration).to_owned(),
    };
    format!("{}{base}", written.pointer_prefix())
}

/// The type as a stable symbol writes it, R-025: a declared type by its scope path, `std.core.String`.
pub fn type_symbol(db: Db<'_>, written: Type) -> String {
    let base = match written.base {
        Base::Error => "{error}".to_owned(),
        Base::Scalar(scalar) => scalar.name().to_owned(),
        Base::Named(declaration) => {
            format!("{}.{}", scope_path(db, declaration.file(db)), declaration_name(db, declaration))
        }
    };
    format!("{}{base}", written.pointer_prefix())
}

// ----------------------------------------------------------------------------------------------------- the program

fn layout(db: Db<'_>) -> &Layout {
    Program::get(db).layout(db)
}

fn program_files(db: Db<'_>) -> &[SourceFile] {
    Program::get(db).files(db)
}

fn file_at(db: Db<'_>, path: &Path) -> Option<SourceFile> {
    let files = program_files(db);
    files.binary_search_by(|file| file.path(db).as_path().cmp(path)).ok().map(|index| files[index])
}

pub fn file_is_std(db: Db<'_>, file: SourceFile) -> bool {
    file.path(db).starts_with(&layout(db).std)
}

/// The prelude, `std/core.nl`, when the program holds it, through its query.
pub fn prelude(db: Db<'_>) -> Option<SourceFile> {
    queries::prelude(db)
}

/// `prelude`'s body.
pub(crate) fn prelude_find(db: Db<'_>) -> Option<SourceFile> {
    file_at(db, &layout(db).std.join(PRELUDE_FILE))
}

/// Whether a file did not read or parse: it is not checked, and what it would declare is not missed aloud.
pub fn file_broken(db: Db<'_>, file: SourceFile) -> bool {
    queries::scope_declarations(db, file).broken
}

/// Whether the prelude is loaded and did not read or parse: what it declares, its operators and language items, is
/// not missed aloud.
fn prelude_broken(db: Db<'_>) -> bool {
    prelude(db).is_some_and(|core| file_broken(db, core))
}

/// The file's scope path, R-025: its path from the project root or, under `std/`, `std` and its path from there,
/// without the extension, `/` turned into `.`.
pub fn scope_path(db: Db<'_>, file: SourceFile) -> String {
    let path = file.path(db).with_extension("");
    let layout = layout(db);
    let (prefix, relative) = match path.strip_prefix(&layout.std) {
        Ok(relative) => (Some(loader::STD_DIRECTORY), relative),
        Err(_) => (None, path.strip_prefix(&layout.project).unwrap_or(&path)),
    };
    let segments = relative.iter().map(|segment| segment.to_string_lossy().into_owned());
    prefix.map(str::to_owned).into_iter().chain(segments).collect::<Vec<String>>().join(".")
}

/// A declaration's kind, from its scope's declaration table; `None` once its file no longer declares it.
pub fn declaration_kind(db: Db<'_>, declaration: Declaration) -> Option<DeclarationKind> {
    let names = queries::scope_declarations(db, declaration.file(db));
    let found = names.named(declaration_name(db, declaration));
    found.map(|position| names.ordered(position)).find(|entry| entry.declaration == declaration).map(|entry| entry.kind)
}

/// The declarations a name found in one file, in source order: a run of its declaration table, its public ones alone
/// when `public_only`.
#[derive(Clone, PartialEq, Eq, Debug)]
struct Named {
    names: Arc<DeclarationTable>,
    positions: Range<usize>,
    public_only: bool,
}

impl Named {
    /// The declarations of `name` in a file; `None` when it has none.
    fn find(db: Db<'_>, file: SourceFile, name: &str, public_only: bool) -> Option<Self> {
        let names = queries::scope_declarations(db, file);
        let positions = names.named(name);
        let first = positions.clone().find(|&position| names.ordered(position).public || !public_only)?;
        Some(Self { positions: first..positions.end, names, public_only })
    }

    fn entries(&self) -> impl Iterator<Item = &NameEntry> {
        let public_only = self.public_only;
        self.positions
            .clone()
            .map(|position| self.names.ordered(position))
            .filter(move |entry| entry.public || !public_only)
    }

    /// The first declaration in source order, which a type, a value or a scope name means.
    fn first(&self) -> Declaration {
        self.names.ordered(self.positions.start).declaration
    }
}

/// What a name finds.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Found {
    Declarations(Named),
    Scalar(Scalar),
    /// Nothing; `silent` when a file that did not read or parse could have declared it.
    Nothing {
        silent: bool,
    },
}

/// A name in a file, R-258: the file's own declarations, then the prelude's public ones, then the scalars.
fn name_find(db: Db<'_>, file: SourceFile, name: &str) -> Found {
    if let Some(own) = Named::find(db, file, name, false) {
        return Found::Declarations(own);
    }
    let core = prelude(db);
    if let Some(public) = core.filter(|&core| core != file).and_then(|core| Named::find(db, core, name, true)) {
        return Found::Declarations(public);
    }
    if let Some(scalar) = Scalar::from_name(name) {
        return Found::Scalar(scalar);
    }
    Found::Nothing { silent: file_broken(db, file) || core.is_some_and(|core| file_broken(db, core)) }
}

/// A public name of an imported file, `None` when the import names no file of the program.
fn member_find(db: Db<'_>, target: Option<SourceFile>, name: &str) -> Found {
    let Some(target) = target else { return Found::Nothing { silent: true } };
    match Named::find(db, target, name, true) {
        Some(public) => Found::Declarations(public),
        None => Found::Nothing { silent: file_broken(db, target) },
    }
}

// ------------------------------------------------------------------------------------------------- language items

/// The language items, R-401, each the first `std` declaration its `@lang` mark names; later rows land with their
/// phases.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct LanguageItems {
    pub void: Option<Declaration>,
    pub noreturn: Option<Declaration>,
    pub string: Option<Declaration>,
    /// Every marked `std` declaration with its row's name, in file and source order.
    pub marked: Vec<(&'static str, Declaration)>,
}

impl LanguageItems {
    fn first(&self, name: &str) -> Option<Declaration> {
        self.marked.iter().find(|(row, _)| *row == name).map(|(_, declaration)| *declaration)
    }
}

/// The items from the `@lang` marks of `std`'s declarations, syntax alone, so no signature waits on another.
pub(crate) fn language_items_build(db: Db<'_>) -> LanguageItems {
    let mut items = LanguageItems::default();
    for &file in program_files(db).iter().filter(|&&file| file_is_std(db, file)) {
        let names = queries::scope_declarations(db, file);
        for declaration in names.entries.iter().map(|entry| entry.declaration) {
            let Some(syntax) = queries::signature_syntax(db, declaration) else { continue };
            let view = View::new(&syntax);
            for mark in marks(&view) {
                if mark.name != "lang" {
                    continue;
                }
                let row = mark.arguments.first().and_then(|&argument| view.enum_name(argument));
                if let Some(row) = row.and_then(lang::item_row) {
                    items.marked.push((row.name, declaration));
                }
            }
        }
    }
    items.void = items.first("void");
    items.noreturn = items.first("noreturn");
    items.string = items.first("string");
    items
}

// ------------------------------------------------------------------------------------------------- syntax helpers

/// A declaration's copy, read through its tree.
struct View<'syntax> {
    tree: &'syntax SyntaxTree,
    source: &'syntax [u8],
}

impl<'syntax> View<'syntax> {
    fn new(syntax: &'syntax DeclarationSyntax) -> Self {
        Self { tree: &syntax.tree, source: &syntax.source }
    }

    fn kind(&self, node: NodeIndex) -> NodeKind {
        self.tree.kind(node)
    }

    fn slot(&self, node: NodeIndex, slot: usize) -> Option<NodeIndex> {
        self.tree.slot(node, slot)
    }

    fn children(&self, node: NodeIndex) -> Vec<NodeIndex> {
        self.tree.children(node).collect()
    }

    /// The node's main token's text.
    fn token_text(&self, node: NodeIndex) -> &'syntax str {
        std::str::from_utf8(self.tree.tokens.text(self.tree.main_token(node), self.source)).unwrap_or_default()
    }

    fn token_bytes(&self, node: NodeIndex) -> &'syntax [u8] {
        self.tree.tokens.text(self.tree.main_token(node), self.source)
    }

    /// The node's bytes, first token to last.
    fn text(&self, node: NodeIndex) -> &'syntax str {
        let range = self.tree.byte_range(node);
        std::str::from_utf8(self.source.get(range.start as usize..range.end as usize).unwrap_or_default())
            .unwrap_or_default()
    }

    /// The node's whole span in the copy.
    fn span(&self, node: NodeIndex) -> Span {
        let range = self.tree.byte_range(node);
        Span::new(FileId(0), range.start, range.end)
    }

    /// The span of the node's main token, where R-143 points an error about it.
    fn token_span(&self, node: NodeIndex) -> Span {
        let range = self.tree.tokens.range(self.tree.main_token(node));
        Span::new(FileId(0), range.start, range.end)
    }

    /// The name of `.name`.
    fn enum_name(&self, node: NodeIndex) -> Option<&'syntax str> {
        (self.kind(node) == NodeKind::EnumLiteral).then(|| self.text(node).trim_start_matches('.').trim())
    }

    /// Whether the subtree holds a node the parser could not read; its diagnostic is the file's.
    fn has_error_node(&self, node: NodeIndex) -> bool {
        let mut stack = vec![node];
        while let Some(node) = stack.pop() {
            if self.kind(node) == NodeKind::Error {
                return true;
            }
            stack.extend(self.tree.children(node));
        }
        false
    }

    /// The declaration node under the copy's root, `Annotated` unwrapped.
    fn declaration(&self) -> Option<NodeIndex> {
        match self.kind(SyntaxTree::ROOT) {
            NodeKind::Declaration => Some(SyntaxTree::ROOT),
            NodeKind::Annotated => {
                self.slot(SyntaxTree::ROOT, 1).filter(|&item| self.kind(item) == NodeKind::Declaration)
            }
            _ => None,
        }
    }
}

/// A mark of the copy's declaration: its name, its node and its arguments.
struct Mark {
    name: String,
    node: NodeIndex,
    arguments: Vec<NodeIndex>,
}
const _: () = assert!(size_of::<Mark>() == 56);

/// The marks before the copy's declaration, in source order; a tag ends the run, P6's.
fn marks(view: &View<'_>) -> Vec<Mark> {
    if view.kind(SyntaxTree::ROOT) != NodeKind::Annotated {
        return Vec::new();
    }
    let Some(annotations) = view.slot(SyntaxTree::ROOT, 0) else { return Vec::new() };
    let mut found = Vec::new();
    for node in view.children(annotations) {
        if view.kind(node) != NodeKind::Mark {
            harness::not_supported("P6");
        }
        let Some(operand) = view.slot(node, 0) else { continue };
        let (name, arguments) = match view.kind(operand) {
            NodeKind::Identifier => (view.token_text(operand).to_owned(), Vec::new()),
            NodeKind::Call => {
                let name = view.slot(operand, 0).map_or("", |callee| view.token_text(callee)).to_owned();
                let arguments = view.slot(operand, 1).map(|list| view.children(list)).unwrap_or_default();
                (name, arguments)
            }
            _ => (view.text(operand).to_owned(), Vec::new()),
        };
        found.push(Mark { name, node, arguments });
    }
    found
}

// ------------------------------------------------------------------------------------------------------ signatures

/// How a function's calls run: its body, a C function, R-057, or a scalar intrinsic, R-247.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Implementation {
    Body,
    CImport {
        symbol: NameId,
        library: NameId,
    },
    Intrinsic(Intrinsic),
    /// A function without a body or a mark that gives one, its diagnostic reported.
    Missing,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FunctionSignature {
    pub names: Vec<NameId>,
    pub parameters: Vec<Type>,
    pub result: Type,
    pub implementation: Implementation,
}

/// A struct field's name and type.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FieldSignature {
    pub name: NameId,
    pub field_type: Type,
}
const _: () = assert!(size_of::<FieldSignature>() == 16);

/// What an operator declaration declares: `Owner.(_ + _)` or the conversion `Owner.(_)`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OperatorSignature {
    pub owner: Type,
    /// The operator's symbol, `+`; empty for a conversion.
    pub operator: NameId,
    /// The precedence group its `@precedence` mark joins, R-269.
    pub group: Option<NameId>,
    pub function: FunctionSignature,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SignatureKind {
    /// A declaration whose diagnostics say why it has no signature.
    Error,
    Function(FunctionSignature),
    Operator(OperatorSignature),
    Struct(Vec<FieldSignature>),
    /// A union without variants, `noreturn`'s shape; variants land at P1a.
    Union,
    /// An import and the file it names, `None` when its diagnostic is the loader's.
    Import(Option<SourceFile>),
    /// An integer constant: its exact value, untyped unless a type is declared, R-261.
    Integer {
        value: Integer,
        declared: Option<Type>,
    },
    /// A constant whose value the checker never reads, the `precedence` item, R-269.
    Skipped,
}

/// A declaration's signature, its language item row when `std` marks it, and its diagnostics, positioned in its copy.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Signature {
    pub kind: SignatureKind,
    pub item: Option<&'static str>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Signature {
    fn error() -> Self {
        Self { kind: SignatureKind::Error, item: None, diagnostics: Vec::new() }
    }

    pub fn function(&self) -> Option<&FunctionSignature> {
        match &self.kind {
            SignatureKind::Function(function) => Some(function),
            SignatureKind::Operator(operator) => Some(&operator.function),
            _ => None,
        }
    }

    /// One line for `-compiler_dump check`.
    pub fn describe(&self, db: Db<'_>) -> String {
        let function_line = |function: &FunctionSignature| {
            let parameters: Vec<String> = function
                .names
                .iter()
                .zip(&function.parameters)
                .map(|(&name, parameter)| format!("{}: {}", name_text(db, name), type_name(db, *parameter)))
                .collect();
            let how = match &function.implementation {
                Implementation::Body => String::new(),
                Implementation::CImport { symbol, library } => {
                    format!(" c_import {} {}", name_text(db, *library), name_text(db, *symbol))
                }
                Implementation::Intrinsic(intrinsic) => {
                    format!(" intrinsic {} {} {}", intrinsic.operand, intrinsic.operation.name(), intrinsic.target)
                }
                Implementation::Missing => " missing".to_owned(),
            };
            format!("fn({}) -> {}{how}", parameters.join(", "), type_name(db, function.result))
        };
        let kind = match &self.kind {
            SignatureKind::Error => "error".to_owned(),
            SignatureKind::Function(function) => function_line(function),
            SignatureKind::Operator(operator) => {
                let symbol = name_text(db, operator.operator);
                let form = if symbol.is_empty() { "(_)".to_owned() } else { format!("(_ {symbol} _)") };
                format!("{}.{form} {}", type_name(db, operator.owner), function_line(&operator.function))
            }
            SignatureKind::Struct(fields) => {
                let fields: Vec<String> = fields
                    .iter()
                    .map(|field| format!("{}: {}", name_text(db, field.name), type_name(db, field.field_type)))
                    .collect();
                format!("struct {{ {} }}", fields.join("; "))
            }
            SignatureKind::Union => "union {}".to_owned(),
            SignatureKind::Import(file) => {
                format!("scope {}", file.map_or("{missing}".to_owned(), |file| scope_path(db, file)))
            }
            SignatureKind::Integer { value, declared } => match declared {
                Some(declared) => format!("{value}: {}", type_name(db, *declared)),
                None => value.to_string(),
            },
            SignatureKind::Skipped => "skipped".to_owned(),
        };
        match self.item {
            Some(item) => format!("{kind} lang {item}"),
            None => kind,
        }
    }
}

/// Reads types and marks out of a signature copy, collecting its diagnostics.
struct SignatureReader<'reader> {
    db: Db<'reader>,
    file: SourceFile,
    view: View<'reader>,
    diagnostics: Vec<Diagnostic>,
}

impl SignatureReader<'_> {
    fn error(&mut self, code: Code, message: String, span: Span, label: &str) {
        self.diagnostics.push(Diagnostic::error(code, message).with_primary(span, label));
    }

    /// An integer constant, R-261: untyped without a declared type, else a value its declared integer type holds,
    /// R-310, the number's error when it holds none.
    fn integer_constant_read(&mut self, value: Integer, declared: Option<Type>, number: NodeIndex) -> SignatureKind {
        let Some(declared) = declared.filter(|declared| !declared.is_error()) else {
            return match declared {
                Some(_) => SignatureKind::Error,
                None => SignatureKind::Integer { value, declared: None },
            };
        };
        let span = self.view.token_span(number);
        let Some(scalar) = declared.as_scalar().filter(|scalar| scalar.is_integer()) else {
            let message = format!("expected `{}`, found an integer literal", type_name(self.db, declared));
            self.error(Code::TypeMismatch, message, span, "an integer");
            return SignatureKind::Error;
        };
        match lang::integer_literal(scalar, value) {
            Ok(_) => SignatureKind::Integer { value, declared: Some(declared) },
            Err(lang::LiteralError::OutOfRange { minimum, maximum }) => {
                let message = format!("`{value}` is out of the range of `{scalar}`, {minimum} to {maximum}");
                self.error(Code::LiteralInvalid, message, span, "out of range");
                SignatureKind::Error
            }
        }
    }

    /// The type a type expression names, R-030, R-106: a scalar, a declared type, `*T`, `*mut T` or `scope.T`.
    fn type_read(&mut self, node: NodeIndex) -> Type {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Error => Type::ERROR,
            NodeKind::Identifier => {
                let name = view.token_text(node);
                let found = name_find(self.db, self.file, name);
                self.type_of_found(found, name, node)
            }
            NodeKind::Member => {
                let Some(object) = view.slot(node, 0) else { return Type::ERROR };
                let name = self.view.text(node).rsplit('.').next().unwrap_or_default().trim().to_owned();
                match self.import_target(object) {
                    Ok(target) => {
                        let found = member_find(self.db, target, &name);
                        self.type_of_found(found, &name, node)
                    }
                    Err(()) => Type::ERROR,
                }
            }
            NodeKind::Chain => {
                let children = view.children(node);
                let [operator, operand] = children.as_slice() else { harness::not_supported("P1a") };
                if view.kind(*operator) != NodeKind::Operator || view.token_text(*operator) != "*" {
                    harness::not_supported("P1a");
                }
                let (operand, mutable) = match view.kind(*operand) {
                    NodeKind::Mut => match view.slot(*operand, 0) {
                        Some(inner) => (inner, true),
                        None => return Type::ERROR,
                    },
                    _ => (*operand, false),
                };
                let pointee = self.type_read(operand);
                if pointee.is_error() {
                    return Type::ERROR;
                }
                match pointee.pointer_to(mutable) {
                    Some(pointer) => pointer,
                    None => harness::not_supported("P1a"),
                }
            }
            _ => harness::not_supported("P1a"),
        }
    }

    fn type_of_found(&mut self, found: Found, name: &str, node: NodeIndex) -> Type {
        let span = self.view.token_span(node);
        match found {
            Found::Scalar(scalar) if scalar.is_integer() || scalar == Scalar::B8 => Type::scalar(scalar),
            Found::Scalar(_) => harness::not_supported("P3"),
            Found::Nothing { silent: true } => Type::ERROR,
            Found::Nothing { silent: false } => {
                self.error(Code::NameUnknown, format!("no type named `{name}`"), span, "not found");
                Type::ERROR
            }
            Found::Declarations(named) => {
                let declaration = named.first();
                if declaration_kind(self.db, declaration) == Some(DeclarationKind::Type) {
                    Type::named(declaration)
                } else {
                    self.error(Code::KindWrong, format!("`{name}` is no type"), span, "a type goes here");
                    Type::ERROR
                }
            }
        }
    }

    /// The file an object names when it is an import, `Err` after its diagnostic or when nothing is to say.
    fn import_target(&mut self, object: NodeIndex) -> Result<Option<SourceFile>, ()> {
        if self.view.kind(object) != NodeKind::Identifier {
            harness::not_supported("P1a");
        }
        let name = self.view.token_text(object);
        let span = self.view.token_span(object);
        match name_find(self.db, self.file, name) {
            Found::Declarations(named) => {
                let signature = queries::declaration_signature(self.db, named.first());
                match signature.kind {
                    SignatureKind::Import(target) => Ok(target),
                    SignatureKind::Error => Err(()),
                    _ => {
                        self.error(Code::KindWrong, format!("`{name}` is no scope"), span, "a scope goes here");
                        Err(())
                    }
                }
            }
            Found::Nothing { silent: true } => Err(()),
            _ => {
                self.error(Code::NameUnknown, format!("no scope named `{name}`"), span, "not found");
                Err(())
            }
        }
    }

    /// The signature of a function type or literal: its parameters and result, `void` when it names none.
    fn function_read(&mut self, function: NodeIndex, implementation: Implementation) -> FunctionSignature {
        for slot in [0, 3, 4] {
            if self.view.slot(function, slot).is_some() {
                harness::not_supported("P1a");
            }
        }
        let mut names = Vec::new();
        let mut parameters = Vec::new();
        if let Some(list) = self.view.slot(function, 1) {
            for parameter in self.view.children(list) {
                if self.view.kind(parameter) != NodeKind::Parameter {
                    harness::not_supported("P1a");
                }
                let name =
                    name_intern(self.db, self.view.slot(parameter, 0).map_or("", |name| self.view.token_text(name)));
                if self.view.slot(parameter, 2).is_some() {
                    harness::not_supported("P2");
                }
                let parameter_type = match self.view.slot(parameter, 1) {
                    Some(node) => self.type_read(node),
                    None => harness::not_supported("P5"),
                };
                names.push(name);
                parameters.push(parameter_type);
            }
        }
        let result = match self.view.slot(function, 2) {
            Some(node) => self.type_read(node),
            None => self.void_type(function),
        };
        if matches!(implementation, Implementation::CImport { .. }) {
            self.c_import_types_check(&parameters, result);
        }
        FunctionSignature { names, parameters, result, implementation }
    }

    /// A `@c_import` crosses the C boundary with scalars and pointers alone at P0, R-057, and returns them, `void` or
    /// `noreturn`; an aggregate argument or result needs R-303's classification, P8's.
    fn c_import_types_check(&self, parameters: &[Type], result: Type) {
        let items = queries::language_items(self.db);
        let crosses = |written: Type| written.is_error() || written.is_pointer() || written.as_scalar().is_some();
        let returns = |written: Type| {
            crosses(written)
                || written.as_named().is_some_and(|named| Some(named) == items.void || Some(named) == items.noreturn)
        };
        if !parameters.iter().all(|&parameter| crosses(parameter)) || !returns(result) {
            harness::not_supported("P8");
        }
    }

    /// `void`, the result of a function that names none, R-401.
    fn void_type(&mut self, at: NodeIndex) -> Type {
        match queries::language_items(self.db).void {
            Some(void) => Type::named(void),
            None if prelude_broken(self.db) => Type::ERROR,
            None => {
                let span = self.view.token_span(at);
                let message = "a function without a result returns `void`, and `std/core.nl` marks no `@lang(.void)`";
                self.error(Code::LanguageItemInvalid, message.to_owned(), span, "returns `void`");
                Type::ERROR
            }
        }
    }
}

/// The marks a declaration may carry at week 4 and what they gave.
#[derive(Default)]
struct MarksRead {
    item: Option<(&'static lang::ItemRow, NodeIndex)>,
    intrinsic: Option<(Intrinsic, NodeIndex)>,
    c_import: Option<(String, String)>,
    /// The group of `@precedence(.group)`, R-269.
    precedence: Option<String>,
    /// The last `@intrinsic` or `@c_import` mark, read or refused, so a refused one is not also a missing body.
    implementation_mark: Option<NodeIndex>,
}

/// The value of `name = "text"` items of a mark's literal argument.
fn mark_items(view: &View<'_>, argument: NodeIndex) -> Option<Vec<(String, NodeIndex)>> {
    if view.kind(argument) != NodeKind::Literal || view.slot(argument, 0).is_some() {
        return None;
    }
    let Some(items) = view.slot(argument, 1) else { return Some(Vec::new()) };
    let mut pairs = Vec::new();
    for item in view.children(items) {
        let children = view.children(item);
        let [key, operator, value] = children.as_slice() else { return None };
        let assigns = view.kind(item) == NodeKind::Chain && view.token_text(*operator) == "=";
        if !assigns || view.kind(*key) != NodeKind::Identifier {
            return None;
        }
        pairs.push((view.token_text(*key).to_owned(), *value));
    }
    Some(pairs)
}

/// A string literal's decoded text, `None` when it is no string or does not decode.
fn string_value(view: &View<'_>, node: NodeIndex) -> Option<String> {
    if view.kind(node) != NodeKind::String {
        return None;
    }
    lang::string_decode(view.token_bytes(node)).ok().and_then(|bytes| String::from_utf8(bytes).ok())
}

impl SignatureReader<'_> {
    /// Reads the marks of R-401, R-247 and R-057; any other mark is an error at it.
    fn marks_read(&mut self, std: bool) -> MarksRead {
        let mut read = MarksRead::default();
        let view_marks = marks(&self.view);
        for mark in view_marks {
            let span = self.view.token_span(mark.node);
            let argument = mark.arguments.first().copied();
            let one = mark.arguments.len() == 1;
            match mark.name.as_str() {
                "lang" => {
                    if !std {
                        let message = "`@lang` marks a declaration of the toolchain's `std/` only".to_owned();
                        self.error(Code::MarkInvalid, message, span, "outside `std/`");
                        continue;
                    }
                    let name = argument.filter(|_| one).and_then(|argument| self.view.enum_name(argument));
                    match name.map(|name| (name, lang::item_row(name))) {
                        Some((_, Some(row))) => read.item = Some((row, mark.node)),
                        Some((name, None)) => {
                            let message = format!("no language item is named `{name}`");
                            self.error(Code::MarkInvalid, message, span, "unknown item");
                        }
                        None => {
                            let message = "`@lang` takes one item name, `@lang(.void)`".to_owned();
                            self.error(Code::MarkInvalid, message, span, "no item named");
                        }
                    }
                }
                "intrinsic" => {
                    read.implementation_mark = Some(mark.node);
                    if !std {
                        let message = "only `std` declares intrinsics, R-247".to_owned();
                        self.error(Code::MarkInvalid, message, span, "outside `std/`");
                        continue;
                    }
                    let name = argument.filter(|_| one).and_then(|argument| string_value(&self.view, argument));
                    let Some(name) = name else {
                        let message = "`@intrinsic` takes one name, `@intrinsic(\"u8.add\")`".to_owned();
                        self.error(Code::MarkInvalid, message, span, "no intrinsic named");
                        continue;
                    };
                    match lang::intrinsic_parse(&name) {
                        Ok(intrinsic) => read.intrinsic = Some((intrinsic, mark.node)),
                        Err(IntrinsicProblem::Later(phase)) => harness::not_supported(phase),
                        Err(IntrinsicProblem::Unknown) => {
                            let message = format!("no intrinsic is named `{name}`");
                            self.error(Code::MarkInvalid, message, span, "unknown intrinsic");
                        }
                    }
                }
                "precedence" => {
                    let group = argument.filter(|_| one).and_then(|argument| self.view.enum_name(argument));
                    match group {
                        Some(group) => read.precedence = Some(group.to_owned()),
                        None => {
                            let message = "`@precedence` takes one group name, `@precedence(.add)`".to_owned();
                            self.error(Code::MarkInvalid, message, span, "no group named");
                        }
                    }
                }
                "c_import" => {
                    read.implementation_mark = Some(mark.node);
                    let mut library = C_LIBRARY.to_owned();
                    let mut symbol = None;
                    let items = match argument {
                        None => Some(Vec::new()),
                        Some(argument) if one => mark_items(&self.view, argument),
                        Some(_) => None,
                    };
                    let mut valid = items.is_some();
                    for (key, value) in items.unwrap_or_default() {
                        match (key.as_str(), string_value(&self.view, value)) {
                            ("library", Some(text)) => library = text,
                            ("symbol", Some(text)) => symbol = Some(text),
                            _ => valid = false,
                        }
                    }
                    if !valid {
                        let message =
                            "`@c_import` takes `.{ library = \"...\", symbol = \"...\" }`, each optional".to_owned();
                        self.error(Code::MarkInvalid, message, span, "not read");
                        continue;
                    }
                    if library != C_LIBRARY {
                        let message = format!(
                            "a single file links the platform's C library alone, `{C_LIBRARY}`; `{library}` is a \
                             library a `build.nl` links, R-057"
                        );
                        self.error(Code::MarkInvalid, message, span, "another library");
                        continue;
                    }
                    let name = self.declared_name();
                    read.c_import = Some((symbol.unwrap_or(name), library));
                }
                other => {
                    let message = format!("no mark is named `@{other}`");
                    self.error(Code::MarkInvalid, message, span, "unknown mark");
                }
            }
        }
        read
    }

    fn declared_name(&self) -> String {
        let name = self.view.declaration().and_then(|declaration| self.view.slot(declaration, 0));
        name.map_or(String::new(), |name| self.view.token_text(name).to_owned())
    }
}

/// `declaration_signature`'s body.
pub(crate) fn signature_build(db: Db<'_>, declaration: Declaration) -> Signature {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return Signature::error() };
    let file = declaration.file(db);
    let view = View::new(&syntax);
    let Some(node) = view.declaration() else { return Signature::error() };
    if view.has_error_node(SyntaxTree::ROOT) {
        return Signature::error();
    }
    let mut reader = SignatureReader { db, file, view, diagnostics: Vec::new() };
    if reader.view.token_text(node) == "let" {
        harness::not_supported("P1a");
    }
    for slot in [3, 4] {
        if reader.view.slot(node, slot).is_some() {
            harness::not_supported("P1a");
        }
    }
    let std = file_is_std(db, file);
    let marks = reader.marks_read(std);
    let name_node = reader.view.slot(node, 0);
    let declared_type = reader.view.slot(node, 1);
    let value = reader.view.slot(node, 2);
    let implementation = match (&marks.c_import, &marks.intrinsic) {
        (Some((symbol, library)), _) => {
            Implementation::CImport { symbol: name_intern(db, symbol), library: name_intern(db, library) }
        }
        (None, Some((intrinsic, _))) => Implementation::Intrinsic(*intrinsic),
        (None, None) => Implementation::Missing,
    };
    let function_type = declared_type.filter(|&node| reader.view.kind(node) == NodeKind::Function);
    let kind = match (function_type, value.map(|value| (value, reader.view.kind(value)))) {
        (Some(function), None) => {
            if implementation == Implementation::Missing && marks.implementation_mark.is_none() {
                let span = name_node.map_or(reader.view.token_span(node), |name| reader.view.token_span(name));
                let message = "a function without a body is `@c_import` or `@intrinsic`".to_owned();
                reader.error(Code::BodyMissing, message, span, "no body");
            }
            SignatureKind::Function(reader.function_read(function, implementation))
        }
        (None, Some((function, NodeKind::Function))) => {
            if implementation != Implementation::Missing {
                let mark = marks.implementation_mark.unwrap_or(node);
                let span = reader.view.token_span(mark);
                let message = "a function with a body is neither `@c_import` nor `@intrinsic`, which name what runs \
                               in its place, R-057, R-247"
                    .to_owned();
                reader.error(Code::MarkInvalid, message, span, "beside a body");
            }
            SignatureKind::Function(reader.function_read(function, Implementation::Body))
        }
        (None, Some((members, NodeKind::Struct))) => {
            for slot in [0, 1, 3] {
                if reader.view.slot(members, slot).is_some() {
                    harness::not_supported("P5");
                }
            }
            let mut fields = Vec::new();
            if let Some(list) = reader.view.slot(members, 2) {
                for field in reader.view.children(list) {
                    if reader.view.kind(field) != NodeKind::Field || reader.view.slot(field, 2).is_some() {
                        harness::not_supported("P1a");
                    }
                    let name =
                        name_intern(db, reader.view.slot(field, 0).map_or("", |name| reader.view.token_text(name)));
                    let field_type = match reader.view.slot(field, 1) {
                        Some(node) => reader.type_read(node),
                        None => harness::not_supported("P1a"),
                    };
                    fields.push(FieldSignature { name, field_type });
                }
            }
            SignatureKind::Struct(fields)
        }
        (None, Some((members, NodeKind::Union))) => {
            let empty = reader.view.slot(members, 2).is_none_or(|list| reader.view.children(list).is_empty());
            if !empty || reader.view.children(members).len() > 1 {
                harness::not_supported("P1a");
            }
            SignatureKind::Union
        }
        (None, Some((import, NodeKind::ScopeImport))) => {
            if reader.view.slot(import, 1).is_some() {
                harness::not_supported("P5");
            }
            let path = reader.view.slot(import, 0).and_then(|path| string_value(&reader.view, path));
            let target = path.and_then(|path| loader::import_resolve(layout(db), &path).ok());
            SignatureKind::Import(target.and_then(|target| file_at(db, &target)))
        }
        (_, Some((number, NodeKind::Number))) => {
            let declared = declared_type.map(|node| reader.type_read(node));
            match lang::integer_parse(reader.view.token_bytes(number)) {
                Ok(value) => reader.integer_constant_read(value, declared, number),
                Err(NumberProblem::Float) => harness::not_supported("P3"),
                Err(problem) => {
                    let literal = reader.view.token_text(number).to_owned();
                    let (message, label) = number_problem_text(&problem, &literal, declared);
                    reader.error(Code::LiteralInvalid, message, reader.view.token_span(number), label);
                    SignatureKind::Error
                }
            }
        }
        (None, Some(_)) if marks.item.is_some_and(|(row, _)| row.name == "precedence") => SignatureKind::Skipped,
        (Some(_), Some((_, NodeKind::Function))) => harness::not_supported("P1a"),
        (_, Some((_, NodeKind::Enum | NodeKind::Tuple))) => harness::not_supported("P6"),
        (_, Some((_, NodeKind::Distinct))) => harness::not_supported("P2"),
        // Every other value is a constant the interpreter evaluates at compile time, R-070.
        (_, Some(_)) => harness::not_supported("P3"),
        (_, None) => {
            let span = name_node.map_or(reader.view.token_span(node), |name| reader.view.token_span(name));
            match marks.implementation_mark {
                Some(mark) => {
                    let message = "`@c_import` and `@intrinsic` declare a function, `fn(...)` its type".to_owned();
                    reader.error(Code::MarkInvalid, message, reader.view.token_span(mark), "on no function");
                }
                None => {
                    let message = "a constant takes a value, or is a function type marked `@c_import`".to_owned();
                    reader.error(Code::BodyMissing, message, span, "no value");
                }
            }
            SignatureKind::Error
        }
    };
    let kind = match name_node.map(|name| (name, reader.view.kind(name))) {
        Some((_, NodeKind::Identifier)) => kind,
        Some((name, NodeKind::MemberOperator | NodeKind::Convert)) => {
            reader.operator_read(name, kind, marks.precedence.as_deref().map(|group| name_intern(db, group)))
        }
        _ => harness::not_supported("P6"),
    };
    let kind = match marks.intrinsic {
        Some((intrinsic, mark)) => reader.intrinsic_check(intrinsic, mark, kind),
        None => kind,
    };
    let item = marks.item.and_then(|(row, mark)| reader.item_check(row, mark, declaration, &kind));
    Signature { kind, item, diagnostics: reader.diagnostics }
}

impl SignatureReader<'_> {
    /// `Owner.(_ + _)` or `Owner.(_)`: the owner's type and the operator over the declared function.
    fn operator_read(&mut self, name: NodeIndex, kind: SignatureKind, group: Option<NameId>) -> SignatureKind {
        let SignatureKind::Function(function) = kind else { harness::not_supported("P1a") };
        let Some(owner_node) = self.view.slot(name, 0) else { return SignatureKind::Error };
        let owner = self.type_read(owner_node);
        let operator = match self.view.kind(name) {
            NodeKind::Convert => {
                let blank = self.view.slot(name, 1).is_some_and(|value| self.view.token_text(value) == "_");
                if !blank || function.parameters.len() != 1 {
                    harness::not_supported("P1a");
                }
                let source = function.parameters[0];
                if !self.owns(owner) && !self.owns(source) {
                    let message = format!(
                        "only the scope declaring `{}` or `{}` declares a conversion between them, R-044",
                        type_name(self.db, owner),
                        type_name(self.db, source)
                    );
                    self.error(Code::ConversionInvalid, message, self.view.span(name), "owns neither type");
                    return SignatureKind::Error;
                }
                name_intern(self.db, "")
            }
            // A declaration already in error is reported, not claimed for the phase of user operators, R-192.
            _ if prelude(self.db) != Some(self.file) && !self.diagnostics.is_empty() => return SignatureKind::Error,
            _ if prelude(self.db) != Some(self.file) => harness::not_supported("P2"),
            _ => {
                let operator_name = self.view.slot(name, 1).map_or("", |node| self.view.text(node));
                let inner = operator_name.trim().trim_start_matches('(').trim_end_matches(')');
                let words: Vec<&str> = inner.split_whitespace().collect();
                match words.as_slice() {
                    ["_", operator, "_"] if function.parameters.len() == 2 => name_intern(self.db, operator),
                    _ => harness::not_supported("P1b"),
                }
            }
        };
        SignatureKind::Operator(OperatorSignature { owner, operator, group, function })
    }

    /// Whether this file declares a type, R-044: a declared type by its declaration, the scalars by `std/core`; the
    /// error type passes silently.
    fn owns(&self, written: Type) -> bool {
        match written.base {
            Base::Error => true,
            Base::Scalar(_) => prelude(self.db) == Some(self.file),
            Base::Named(declaration) => declaration.file(self.db) == self.file,
        }
    }

    /// An `@intrinsic` declaration's types are its row's, R-247, a conversion's owner is its target, and a `T.(_)`
    /// widens, R-031: a `convert` that narrows or changes sign is a `std/convert` function, never `T.(x)`.
    fn intrinsic_check(&mut self, intrinsic: Intrinsic, mark: NodeIndex, kind: SignatureKind) -> SignatureKind {
        let (parameters, result) = intrinsic.signature();
        let function = match &kind {
            SignatureKind::Function(function) => function,
            SignatureKind::Operator(operator) => &operator.function,
            _ => return kind,
        };
        let wanted: Vec<Type> = parameters.iter().map(|scalar| Type::scalar(*scalar)).collect();
        let owner_fits = match &kind {
            SignatureKind::Operator(operator) if intrinsic.operation == Operation::Convert => {
                name_text(self.db, operator.operator).is_empty() && operator.owner == Type::scalar(intrinsic.target)
            }
            SignatureKind::Operator(operator) => {
                !name_text(self.db, operator.operator).is_empty() && operator.owner == Type::scalar(intrinsic.operand)
            }
            _ => true,
        };
        let typed = function.parameters.iter().chain([&function.result]).any(|written| written.is_error());
        if !typed && (function.parameters != wanted || function.result != Type::scalar(result) || !owner_fits) {
            let names: Vec<&str> = parameters.iter().map(|scalar| scalar.name()).collect();
            let message = format!(
                "this intrinsic takes ({}) -> {}{}",
                names.join(", "),
                result,
                if intrinsic.operation == Operation::Convert {
                    format!(", declared as `{}.(_)`", intrinsic.target)
                } else {
                    format!(", declared on `{}`", intrinsic.operand)
                }
            );
            self.error(Code::MarkInvalid, message, self.view.token_span(mark), "its row's types differ");
            return kind;
        }
        let conversion =
            matches!(&kind, SignatureKind::Operator(operator) if name_text(self.db, operator.operator).is_empty());
        if conversion && intrinsic.operation == Operation::Convert && !intrinsic.operand.widens_to(intrinsic.target) {
            let message = format!(
                "`{}.(_)` takes the integer types that widen into it, R-031, and `{}` does not; a narrowing or \
                 sign-changing `convert` is a `std/convert` function",
                intrinsic.target, intrinsic.operand
            );
            self.error(Code::MarkInvalid, message, self.view.token_span(mark), "does not widen");
        }
        kind
    }

    /// The declaration against its item's row, R-401: each row week 4 reaches checked, a later row not supported yet,
    /// and a second declaration of one item an error at its mark.
    fn item_check(
        &mut self,
        row: &'static lang::ItemRow,
        mark: NodeIndex,
        declaration: Declaration,
        kind: &SignatureKind,
    ) -> Option<&'static str> {
        if row.phase != "P0" {
            harness::not_supported(row.phase);
        }
        let span = self.view.token_span(mark);
        let first = queries::language_items(self.db).first(row.name);
        if first.is_some_and(|first| first != declaration) {
            let message = format!("a second declaration of the language item `{}`", row.name);
            self.error(Code::LanguageItemInvalid, message, span, "the first one stands");
            return None;
        }
        let fits = match (row.name, kind) {
            ("void", SignatureKind::Struct(fields)) => fields.is_empty(),
            ("noreturn", SignatureKind::Union) => true,
            ("string", SignatureKind::Struct(fields)) => {
                let byte_pointer = Type::scalar(Scalar::U8).pointer_to(false);
                let wanted = [("start", byte_pointer), ("count", Some(Type::scalar(Scalar::U64)))];
                fields.len() == 2
                    && fields.iter().zip(wanted).all(|(field, (name, written))| {
                        name_text(self.db, field.name) == name && Some(field.field_type) == written
                    })
            }
            ("precedence", SignatureKind::Skipped) => true,
            (_, SignatureKind::Error) => return None,
            _ => false,
        };
        if !fits {
            let message = format!("the language item `{}` is {}", row.name, row.contract);
            self.error(Code::LanguageItemInvalid, message, span, "its declaration differs");
            return None;
        }
        Some(row.name)
    }
}

/// A number's problem as its diagnostic writes it. A literal past 128 bits is out of the range of every integer type, so
/// with its place's integer type, `target`, known it names that type's range, R-310.
fn number_problem_text(problem: &NumberProblem, literal: &str, target: Option<Type>) -> (String, &'static str) {
    let scalar = target.and_then(Type::as_scalar).filter(|scalar| scalar.is_integer());
    let bounds = scalar.and_then(|scalar| {
        lang::integer_literal(scalar, Integer::negative(u128::MAX)).err().map(|error| (scalar, error))
    });
    if let (NumberProblem::TooWide, Some((scalar, lang::LiteralError::OutOfRange { minimum, maximum }))) =
        (problem, bounds)
    {
        return (format!("`{literal}` is out of the range of `{scalar}`, {minimum} to {maximum}"), "out of range");
    }
    match problem {
        NumberProblem::Malformed(offset) => {
            (format!("this number is no integer literal of R-262: byte {offset} is wrong"), "malformed")
        }
        NumberProblem::TooWide => ("this integer passes 128 bits, which no integer type holds".to_owned(), "too wide"),
        NumberProblem::Float => ("this number is a float".to_owned(), "a float"),
    }
}

// ------------------------------------------------------------------------------------------------------- operators

/// How a precedence group's chain of one operator folds, R-269: from the left by default, from the right, or not at
/// all, so a second operator of the group is an error.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Associativity {
    Left,
    Right,
    None,
}

/// The group a symbol's operators join, R-269.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SymbolGroup {
    /// No operator declaration has the symbol.
    Undeclared,
    /// Its declarations name no group, or one the precedence item does not hold.
    Ungrouped,
    Grouped(Associativity),
}

/// An operator declaration of the program, `T.(_ + _)` or `T.(_)`, for the checker's overload choice: its symbol and
/// parameter types as ranges of `Operators::text` and `Operators::types`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct OperatorEntry {
    pub declaration: Declaration,
    pub owner: Type,
    pub result: Type,
    symbol: [u32; 2],
    parameters: [u32; 2],
}
const _: () = assert!(size_of::<OperatorEntry>() == 44);

/// Every operator declaration of the program, in file and source order, and two indexes: by key, a binary
/// operator's symbol and operand types, a conversion's target and source, so the checker finds an operator use's
/// candidates by binary search, and by symbol, its group's associativity.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Operators {
    pub entries: Vec<OperatorEntry>,
    /// The symbols, one after another.
    text: String,
    /// The parameter types, one list after another.
    types: Vec<Type>,
    /// Each entry's key hash and index, sorted, so the entries of one key come in file and source order.
    keys: Vec<(u64, u32)>,
    /// Each symbol once, a range of `text`, with its group, sorted by symbol.
    symbols: Vec<([u32; 2], SymbolGroup)>,
}

/// The operators of a key: the first in file and source order and how many there are.
#[derive(Clone, Copy, Debug)]
pub struct OperatorMatches {
    pub first: Option<OperatorEntry>,
    pub count: usize,
}

/// The hash of an operator's key; a conversion's symbol is empty, its operands its target and source.
fn operator_key(symbol: &str, first: Type, second: Type) -> u64 {
    let mut hasher = xxhash_rust::xxh3::Xxh3::new();
    (symbol, first, second).hash(&mut hasher);
    hasher.finish()
}

impl Operators {
    pub fn symbol(&self, entry: &OperatorEntry) -> &str {
        &self.text[entry.symbol[0] as usize..entry.symbol[1] as usize]
    }

    pub fn parameters(&self, entry: &OperatorEntry) -> &[Type] {
        &self.types[entry.parameters[0] as usize..entry.parameters[1] as usize]
    }

    /// The entry's key: `(left, right)` for a binary operator, `(target, source)` for a conversion.
    fn key(&self, entry: &OperatorEntry) -> (Type, Type) {
        match self.parameters(entry) {
            [source] => (entry.owner, *source),
            [left, right] => (*left, *right),
            _ => (Type::ERROR, Type::ERROR),
        }
    }

    /// The operators `symbol` over `left` and `right`, or with an empty symbol the conversions into `left` from
    /// `right`.
    pub fn find(&self, symbol: &str, left: Type, right: Type) -> OperatorMatches {
        let key = operator_key(symbol, left, right);
        let start = self.keys.partition_point(|&(hash, _)| hash < key);
        let mut matches = OperatorMatches { first: None, count: 0 };
        for &(_, index) in self.keys[start..].iter().take_while(|&&(hash, _)| hash == key) {
            let entry = &self.entries[index as usize];
            if self.symbol(entry) == symbol && self.key(entry) == (left, right) {
                matches.count += 1;
                matches.first = matches.first.or(Some(*entry));
            }
        }
        matches
    }

    /// The group of `symbol`'s operators.
    pub fn group(&self, symbol: &str) -> SymbolGroup {
        let text = |range: [u32; 2]| &self.text[range[0] as usize..range[1] as usize];
        match self.symbols.binary_search_by(|&(range, _)| text(range).cmp(symbol)) {
            Ok(index) => self.symbols[index].1,
            Err(_) => SymbolGroup::Undeclared,
        }
    }
}

/// Each group's name and associativity, from the precedence item's literal, R-269: `.name = .{ ..., associativity =
/// .none }`, `.left` without one. The checker reads only the associativity of a chain of one operator; the graph
/// between groups is the syntax pass's fold.
fn precedence_groups(db: Db<'_>) -> Vec<(String, Associativity)> {
    let mut groups = Vec::new();
    let Some(item) = queries::language_items(db).first("precedence") else { return groups };
    let Some(syntax) = queries::declaration_syntax(db, item) else { return groups };
    let view = View::new(&syntax);
    let value = view.declaration().and_then(|node| view.slot(node, 2));
    let Some(call) = value.filter(|&value| view.kind(value) == NodeKind::Call) else { return groups };
    let arguments = view.slot(call, 1).map(|list| view.children(list)).unwrap_or_default();
    let [literal] = arguments.as_slice() else { return groups };
    for (name, group) in literal_pairs(&view, *literal) {
        let Some(name) = view.enum_name(name) else { continue };
        let mut associativity = Associativity::Left;
        for (key, value) in literal_pairs(&view, group) {
            if view.kind(key) == NodeKind::Identifier && view.token_text(key) == "associativity" {
                associativity = match view.enum_name(value) {
                    Some("right") => Associativity::Right,
                    Some("none") => Associativity::None,
                    _ => Associativity::Left,
                };
            }
        }
        groups.push((name.to_owned(), associativity));
    }
    groups
}

/// The `key = value` items of a literal `.{ ... }`, each a key node and a value node.
fn literal_pairs(view: &View<'_>, literal: NodeIndex) -> Vec<(NodeIndex, NodeIndex)> {
    if view.kind(literal) != NodeKind::Literal {
        return Vec::new();
    }
    let items = view.slot(literal, 1).map(|list| view.children(list)).unwrap_or_default();
    items
        .into_iter()
        .filter_map(|item| match view.children(item).as_slice() {
            [key, operator, value] if view.kind(item) == NodeKind::Chain && view.token_text(*operator) == "=" => {
                Some((*key, *value))
            }
            _ => None,
        })
        .collect()
}

/// Every operator declaration of the program, in file and source order, with each symbol's group.
pub(crate) fn operators_build(db: Db<'_>) -> Operators {
    let groups = precedence_groups(db);
    let mut operators = Operators::default();
    let mut symbol_groups: Vec<(String, SymbolGroup)> = Vec::new();
    for &file in program_files(db) {
        let names = queries::scope_declarations(db, file);
        for entry in &names.entries {
            if entry.kind != DeclarationKind::Function || entry.name[0] != entry.name[1] {
                continue;
            }
            let signature = queries::declaration_signature(db, entry.declaration);
            let SignatureKind::Operator(operator) = &signature.kind else { continue };
            let symbol = name_text(db, operator.operator);
            let symbol_start = operators.text.len() as u32;
            operators.text.push_str(symbol);
            let parameters_start = operators.types.len() as u32;
            operators.types.extend_from_slice(&operator.function.parameters);
            operators.entries.push(OperatorEntry {
                declaration: entry.declaration,
                owner: operator.owner,
                result: operator.function.result,
                symbol: [symbol_start, operators.text.len() as u32],
                parameters: [parameters_start, operators.types.len() as u32],
            });
            if symbol.is_empty() {
                continue;
            }
            let associativity = operator
                .group
                .and_then(|group| groups.iter().find(|(name, _)| name == name_text(db, group)))
                .map(|&(_, associativity)| associativity);
            let group = associativity.map_or(SymbolGroup::Ungrouped, SymbolGroup::Grouped);
            match symbol_groups.iter_mut().find(|(known, _)| known == symbol) {
                // A further overload keeps the symbol's group, R-269, and a symbol in a second group is P1b's error.
                Some((_, known)) => {
                    if *known == SymbolGroup::Ungrouped {
                        *known = group;
                    }
                }
                None => symbol_groups.push((symbol.to_owned(), group)),
            }
        }
    }
    let mut keys: Vec<(u64, u32)> = operators
        .entries
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let (first, second) = operators.key(entry);
            (operator_key(operators.symbol(entry), first, second), index as u32)
        })
        .collect();
    keys.sort_unstable();
    operators.keys = keys;
    symbol_groups.sort_by(|left, right| left.0.cmp(&right.0));
    for (symbol, group) in symbol_groups {
        let start = operators.text.len() as u32;
        operators.text.push_str(&symbol);
        operators.symbols.push(([start, operators.text.len() as u32], group));
    }
    operators
}

// ----------------------------------------------------------------------------------------------------------- bodies

/// A checked expression, its type in `CheckedBody::types` at the same index. Lists are ranges of
/// `CheckedBody::arguments`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Expression {
    /// What a diagnostic reported; a body holding one is not lowered.
    Error,
    /// An integer of its type: the index of its bits in `CheckedBody::integers`.
    Integer(u32),
    /// A string literal, `String` or `*u8` by its type: its bytes in `CheckedBody::text`, without the zero after them.
    Text { start: u32, end: u32 },
    /// A parameter or `let`, by its index in `CheckedBody::locals`.
    Local(u32),
    /// A struct value's field by its index.
    Field { object: u32, index: u32 },
    /// A call of the callee at its index in `CheckedBody::callees`.
    Call { callee: u32, arguments: [u32; 2] },
    /// A scalar intrinsic over its operands.
    Intrinsic { intrinsic: Intrinsic, arguments: [u32; 2] },
}

/// A checked statement.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Statement {
    Let {
        local: u32,
        value: u32,
    },
    Expression(u32),
    /// `return`, with its value's expression when it has one.
    Return(Option<u32>),
}

const _: () = assert!(size_of::<Expression>() == 16);
const _: () = assert!(size_of::<Statement>() == 12);

/// A function's checked body, position-free: its expressions and their types, its statements in order, its locals'
/// types, parameters first, the functions it calls and the literals' bits and bytes, and its diagnostics, positioned
/// in its copy.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct CheckedBody {
    pub expressions: Vec<Expression>,
    pub types: Vec<Type>,
    pub arguments: Vec<u32>,
    pub statements: Vec<Statement>,
    pub locals: Vec<Type>,
    pub callees: Vec<Declaration>,
    pub integers: Vec<u128>,
    pub text: Vec<u8>,
    pub diagnostics: Vec<Diagnostic>,
}

impl CheckedBody {
    /// The argument list of a call or intrinsic.
    pub fn list(&self, range: [u32; 2]) -> &[u32] {
        self.arguments.get(range[0] as usize..range[1] as usize).unwrap_or_default()
    }

    /// Whether every expression checked, so the body lowers.
    pub fn is_clean(&self) -> bool {
        self.diagnostics.is_empty() && !self.expressions.contains(&Expression::Error)
    }
}

/// A chain's operand being folded: checked, a node not yet checked, or a literal not yet typed, R-261.
#[derive(Clone, Copy)]
enum Operand {
    Checked(u32),
    Node(NodeIndex),
    Literal(NodeIndex),
}

/// What a callee names: functions to choose among, or nothing to say.
enum Callees {
    Functions(Vec<Declaration>),
    Silent,
}

struct BodyChecker<'checker> {
    db: Db<'checker>,
    file: SourceFile,
    view: View<'checker>,
    body: CheckedBody,
    /// The names in scope, innermost last, with their locals.
    names: Vec<(&'checker str, u32)>,
    result: Type,
    /// Each callee's index in `CheckedBody::callees`, by its declaration's index.
    callee_indices: BTreeMap<u32, u32>,
}

/// `body_check`'s body: the declaration's function body, when it has one.
pub(crate) fn body_build(db: Db<'_>, declaration: Declaration) -> CheckedBody {
    let signature = queries::declaration_signature(db, declaration);
    let Some(function) = signature.function() else { return CheckedBody::default() };
    if function.implementation != Implementation::Body {
        return CheckedBody::default();
    }
    let Some(syntax) = queries::declaration_syntax(db, declaration) else { return CheckedBody::default() };
    let view = View::new(&syntax);
    let Some(node) = view.declaration() else { return CheckedBody::default() };
    let Some(literal) = view.slot(node, 2) else { return CheckedBody::default() };
    let Some(block) = view.slot(literal, 5) else { return CheckedBody::default() };
    if view.has_error_node(block) {
        return CheckedBody::default();
    }
    let mut checker = BodyChecker {
        db,
        file: declaration.file(db),
        view,
        body: CheckedBody::default(),
        names: Vec::new(),
        result: function.result,
        callee_indices: BTreeMap::new(),
    };
    let parameter_nodes = checker.view.slot(literal, 1).map(|list| checker.view.children(list)).unwrap_or_default();
    for (index, parameter_type) in function.parameters.iter().enumerate() {
        checker.body.locals.push(*parameter_type);
        let name = parameter_nodes.get(index).and_then(|&parameter| checker.view.slot(parameter, 0));
        if let Some(name) = name {
            let text = checker.view.token_text(name);
            checker.names.push((text, index as u32));
        }
    }
    checker.block_check(block);
    let returns = matches!(checker.body.statements.last(), Some(Statement::Return(_)));
    let void = queries::language_items(db).void.map(Type::named);
    if !returns && Some(function.result) != void && !function.result.is_error() {
        let span = checker.view.token_span(literal);
        let message =
            format!("this function returns `{}` and its body ends without `return`", type_name(db, function.result));
        checker.error(Code::ReturnInvalid, message, span, "ends without returning");
    }
    checker.body
}

impl<'checker> BodyChecker<'checker> {
    fn error(&mut self, code: Code, message: String, span: Span, label: &str) {
        self.body.diagnostics.push(Diagnostic::error(code, message).with_primary(span, label));
    }

    fn name(&self, written: Type) -> String {
        type_name(self.db, written)
    }

    fn push(&mut self, expression: Expression, written: Type) -> u32 {
        self.body.expressions.push(expression);
        self.body.types.push(written);
        (self.body.expressions.len() - 1) as u32
    }

    fn error_expression(&mut self) -> u32 {
        self.push(Expression::Error, Type::ERROR)
    }

    fn type_of(&self, expression: u32) -> Type {
        self.body.types[expression as usize]
    }

    fn void(&self) -> Option<Type> {
        queries::language_items(self.db).void.map(Type::named)
    }

    fn block_check(&mut self, block: NodeIndex) {
        let depth = self.names.len();
        for statement in self.view.children(block) {
            self.statement_check(statement);
        }
        self.names.truncate(depth);
    }

    fn statement_check(&mut self, statement: NodeIndex) {
        match self.view.kind(statement) {
            NodeKind::ExpressionStatement => {
                let Some(expression) = self.view.slot(statement, 0) else { return };
                if self.view.kind(expression) == NodeKind::Block {
                    self.block_check(expression);
                    return;
                }
                let checked = self.expression_check(expression, None);
                self.body.statements.push(Statement::Expression(checked));
            }
            NodeKind::Return => {
                let value = self.view.slot(statement, 0);
                let void = self.void();
                let checked = match value {
                    Some(value) if Some(self.result) == void => {
                        let message = "this function returns `void`, so its `return` takes no value".to_owned();
                        let span = self.view.token_span(value);
                        self.error(Code::ReturnInvalid, message, span, "a value");
                        None
                    }
                    Some(value) => Some(self.expression_check(value, Some(self.result))),
                    None if Some(self.result) != void && !self.result.is_error() => {
                        let message = format!(
                            "this function returns `{}`, so its `return` takes a value",
                            self.name(self.result)
                        );
                        let span = self.view.token_span(statement);
                        self.error(Code::ReturnInvalid, message, span, "no value");
                        None
                    }
                    None => None,
                };
                self.body.statements.push(Statement::Return(checked));
            }
            NodeKind::Declaration => self.let_check(statement),
            _ => harness::not_supported("P1a"),
        }
    }

    fn let_check(&mut self, statement: NodeIndex) {
        if self.view.token_text(statement) != "let" {
            harness::not_supported("P1a");
        }
        for slot in [3, 4] {
            if self.view.slot(statement, slot).is_some() {
                harness::not_supported("P1a");
            }
        }
        let Some(name) = self.view.slot(statement, 0).filter(|&name| self.view.kind(name) == NodeKind::Identifier)
        else {
            harness::not_supported("P6")
        };
        let Some(value) = self.view.slot(statement, 2) else { harness::not_supported("P1a") };
        let declared = self.view.slot(statement, 1).map(|node| {
            let syntax_view = View { tree: self.view.tree, source: self.view.source };
            let mut reader =
                SignatureReader { db: self.db, file: self.file, view: syntax_view, diagnostics: Vec::new() };
            let declared = reader.type_read(node);
            self.body.diagnostics.append(&mut reader.diagnostics);
            declared
        });
        let checked = self.expression_check(value, declared);
        let local_type = declared.unwrap_or(self.type_of(checked));
        self.body.locals.push(local_type);
        let local = (self.body.locals.len() - 1) as u32;
        let text = self.view.token_text(name);
        self.names.push((text, local));
        self.body.statements.push(Statement::Let { local, value: checked });
    }

    /// Checks an expression against the type its place wants, when it wants one: a literal takes that type, R-261,
    /// and any other value must have it, a string literal alone also passing as `*u8`, R-106.
    fn expression_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        if self.is_literal(node) {
            return self.literal_check(node, expected);
        }
        let checked = self.value_check(node);
        if let Some(expected) = expected {
            self.coerce(checked, node, expected);
        }
        checked
    }

    /// Whether a node is untyped, R-261: a number, a negated number, a string, or a name of an integer constant
    /// declared without a type, which takes its place's type as a literal does.
    fn is_literal(&self, node: NodeIndex) -> bool {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::Number | NodeKind::String => true,
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| self.is_literal(inner)),
            NodeKind::Chain => {
                let children = view.children(node);
                matches!(children.as_slice(), [operator, operand]
                    if view.kind(*operator) == NodeKind::Operator
                        && view.token_text(*operator) == "-"
                        && view.kind(*operand) == NodeKind::Number)
            }
            NodeKind::Identifier | NodeKind::Member => self.untyped_constant(node).is_some(),
            _ => false,
        }
    }

    /// The value of the integer constant declared without a type that `name` or `scope.name` names, R-261; `None`
    /// for a local, a typed constant or anything else.
    fn untyped_constant(&self, node: NodeIndex) -> Option<Integer> {
        let found = match self.view.kind(node) {
            NodeKind::Identifier => {
                let name = self.view.token_text(node);
                if self.local_find(name).is_some() {
                    return None;
                }
                name_find(self.db, self.file, name)
            }
            NodeKind::Member => {
                let target = self.scope_of(self.view.slot(node, 0)?)?;
                member_find(self.db, target, self.member_name(node).0)
            }
            _ => return None,
        };
        let Found::Declarations(named) = found else { return None };
        match queries::declaration_signature(self.db, named.first()).kind {
            SignatureKind::Integer { value, declared: None } => Some(value),
            _ => None,
        }
    }

    /// A value of `expected` where it is wanted; the error type and a matching type pass silently.
    fn coerce(&mut self, checked: u32, node: NodeIndex, expected: Type) {
        let found = self.type_of(checked);
        if found == expected || found.is_error() || expected.is_error() {
            return;
        }
        // A value widening into its place is R-031's implicit widening, P2's; a `*mut` passing as a `*` of the same
        // pointee is R-047's, P1a's.
        if found.widens_to(expected) {
            harness::not_supported("P2");
        }
        if found.base == expected.base && found.pointers == expected.pointers && expected.mutable & !found.mutable == 0
        {
            harness::not_supported("P1a");
        }
        let byte_pointer = Type::scalar(Scalar::U8).pointer_to(false);
        let mut message = format!("expected `{}`, found `{}`", self.name(expected), self.name(found));
        if Some(expected) == byte_pointer && found.as_named() == queries::language_items(self.db).string {
            message.push_str("; only a string literal passes as `*u8`, R-106");
        }
        let span = self.view.span(node);
        self.error(Code::TypeMismatch, message, span, "of another type");
    }

    fn literal_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        match self.view.kind(node) {
            NodeKind::Paren => match self.view.slot(node, 0) {
                Some(inner) => self.literal_check(inner, expected),
                None => self.error_expression(),
            },
            NodeKind::String => self.string_check(node, expected),
            NodeKind::Number => self.integer_check(node, false, expected),
            NodeKind::Identifier | NodeKind::Member => match self.untyped_constant(node) {
                Some(value) => self.integer_into(value, node, expected),
                None => panic!("a literal name names an integer constant without a type"),
            },
            _ => match self.view.children(node).last() {
                Some(&number) => self.integer_check(number, true, expected),
                None => self.error_expression(),
            },
        }
    }

    /// A string literal, R-106: valid UTF-8 after its escapes, a `String` of the `string` item, or `*u8` where one is
    /// wanted.
    fn string_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let span = self.view.token_span(node);
        let bytes = match lang::string_decode(self.view.token_bytes(node)) {
            Ok(bytes) => bytes,
            Err(problem) => {
                let (offset, length, message) = match problem {
                    StringProblem::UnknownEscape(offset, length) => (
                        offset,
                        length,
                        "no escape of R-106: `\\n`, `\\t`, `\\0`, `\\\\`, `\\\"`, `\\'` and `\\u{...}`",
                    ),
                    StringProblem::InvalidScalar(offset, length) => {
                        (offset, length, "`\\u{...}` takes a Unicode scalar value")
                    }
                    StringProblem::InvalidUtf8(offset) => (offset, 1, "a string literal is valid UTF-8, R-106"),
                };
                let at = Span::new(FileId(0), span.start + offset, span.start + offset + length);
                self.error(Code::LiteralInvalid, message.to_owned(), at, "here");
                return self.error_expression();
            }
        };
        let start = self.body.text.len() as u32;
        self.body.text.extend_from_slice(&bytes);
        let expression = Expression::Text { start, end: self.body.text.len() as u32 };
        let byte_pointer = Type::scalar(Scalar::U8).pointer_to(false);
        if expected.is_some() && expected == byte_pointer {
            return self.push(expression, Type::scalar(Scalar::U8).pointer_to(false).unwrap_or(Type::ERROR));
        }
        let Some(string) = queries::language_items(self.db).string else {
            if prelude_broken(self.db) {
                return self.error_expression();
            }
            let message = "a string literal is a `String`, and `std/core.nl` marks no `@lang(.string)`".to_owned();
            self.error(Code::LanguageItemInvalid, message, span, "a string literal");
            return self.error_expression();
        };
        let checked = self.push(expression, Type::named(string));
        if let Some(expected) = expected {
            self.coerce(checked, node, expected);
        }
        checked
    }

    /// An integer literal into the type its place wants, `s32` where it wants none, R-261, through the scalar's
    /// literal hook, R-310.
    fn integer_check(&mut self, number: NodeIndex, negative: bool, expected: Option<Type>) -> u32 {
        let span = self.view.token_span(number);
        let magnitude = match lang::integer_parse(self.view.token_bytes(number)) {
            Ok(value) => value.magnitude,
            Err(NumberProblem::Float) => harness::not_supported("P3"),
            Err(problem) => {
                // Only a place's own type has a range to name; with none, no candidate or default decided one.
                let target = expected;
                let literal = format!("{}{}", if negative { "-" } else { "" }, self.view.token_text(number));
                let (message, label) = number_problem_text(&problem, &literal, target);
                self.error(Code::LiteralInvalid, message, span, label);
                return self.error_expression();
            }
        };
        let value = if negative { Integer::negative(magnitude) } else { Integer::positive(magnitude) };
        self.integer_into(value, number, expected)
    }

    fn integer_into(&mut self, value: Integer, at: NodeIndex, expected: Option<Type>) -> u32 {
        let target = expected.unwrap_or(Type::scalar(Scalar::S32));
        if target.is_error() {
            return self.error_expression();
        }
        let span = self.view.span(at);
        let Some(scalar) = target.as_scalar().filter(|scalar| scalar.is_integer()) else {
            let message = format!("expected `{}`, found an integer literal", self.name(target));
            self.error(Code::TypeMismatch, message, span, "an integer");
            return self.error_expression();
        };
        match lang::integer_literal(scalar, value) {
            Ok(bits) => {
                self.body.integers.push(bits);
                let index = (self.body.integers.len() - 1) as u32;
                self.push(Expression::Integer(index), target)
            }
            Err(lang::LiteralError::OutOfRange { minimum, maximum }) => {
                let message = format!("`{value}` is out of the range of `{scalar}`, {minimum} to {maximum}");
                self.error(Code::LiteralInvalid, message, span, "out of range");
                self.error_expression()
            }
        }
    }

    /// A value that is no literal.
    fn value_check(&mut self, node: NodeIndex) -> u32 {
        match self.view.kind(node) {
            NodeKind::Error => self.error_expression(),
            NodeKind::Paren => match self.view.slot(node, 0) {
                Some(inner) => self.expression_check(inner, None),
                None => self.error_expression(),
            },
            NodeKind::Identifier => self.identifier_check(node),
            NodeKind::Member => self.member_check(node),
            NodeKind::Call => self.call_check(node),
            NodeKind::Convert => self.convert_check(node),
            NodeKind::Chain => self.chain_check(node),
            NodeKind::Boolean
            | NodeKind::Switch
            | NodeKind::Loop
            | NodeKind::Block
            | NodeKind::LabeledBlock
            | NodeKind::Mut
            | NodeKind::EnumLiteral
            | NodeKind::Function => harness::not_supported("P1a"),
            NodeKind::Index | NodeKind::Form => harness::not_supported("P1b"),
            NodeKind::OperatorName | NodeKind::MemberOperator | NodeKind::Distinct => harness::not_supported("P2"),
            NodeKind::Literal | NodeKind::Character => harness::not_supported("P3"),
            NodeKind::Quote
            | NodeKind::CompileTime
            | NodeKind::Struct
            | NodeKind::Union
            | NodeKind::ScopeBlock
            | NodeKind::ScopeImport
            | NodeKind::CaptureBlock => harness::not_supported("P5"),
            NodeKind::Tuple | NodeKind::Postfix | NodeKind::PrefixedString | NodeKind::Enum => {
                harness::not_supported("P6")
            }
            NodeKind::Asm => harness::not_supported("P8"),
            kind => panic!("the parser puts no `{}` node where a value stands", kind.name()),
        }
    }

    fn local_find(&self, name: &str) -> Option<u32> {
        self.names.iter().rev().find(|(local_name, _)| *local_name == name).map(|(_, local)| *local)
    }

    fn identifier_check(&mut self, node: NodeIndex) -> u32 {
        let name = self.view.token_text(node);
        if let Some(local) = self.local_find(name) {
            let local_type = self.body.locals[local as usize];
            return self.push(Expression::Local(local), local_type);
        }
        let found = name_find(self.db, self.file, name);
        self.declaration_value(found, name, node)
    }

    /// The value a declaration a name found gives: an integer constant's value; anything else is no value at week 4.
    fn declaration_value(&mut self, found: Found, name: &str, node: NodeIndex) -> u32 {
        let span = self.view.token_span(node);
        let named = match found {
            Found::Declarations(named) => named,
            Found::Scalar(_) => {
                let message = format!("`{name}` is a type, used as a value");
                self.error(Code::KindWrong, message, span, "a value goes here");
                return self.error_expression();
            }
            Found::Nothing { silent: true } => return self.error_expression(),
            Found::Nothing { silent: false } => {
                self.error(Code::NameUnknown, format!("no value named `{name}`"), span, "not found");
                return self.error_expression();
            }
        };
        let signature = queries::declaration_signature(self.db, named.first());
        match &signature.kind {
            SignatureKind::Error => self.error_expression(),
            SignatureKind::Integer { value, declared } => self.integer_into(*value, node, *declared),
            SignatureKind::Function(_) | SignatureKind::Operator(_) => harness::not_supported("P1a"),
            SignatureKind::Struct(_) | SignatureKind::Union | SignatureKind::Skipped => {
                let message = format!("`{name}` is a type, used as a value");
                self.error(Code::KindWrong, message, span, "a value goes here");
                self.error_expression()
            }
            SignatureKind::Import(_) => {
                let message = format!("`{name}` is a scope, used as a value");
                self.error(Code::KindWrong, message, span, "a value goes here");
                self.error_expression()
            }
        }
    }

    /// The file an object names when it is an import; `None` when it is a value.
    fn scope_of(&self, object: NodeIndex) -> Option<Option<SourceFile>> {
        if self.view.kind(object) != NodeKind::Identifier {
            return None;
        }
        let name = self.view.token_text(object);
        if self.local_find(name).is_some() {
            return None;
        }
        let Found::Declarations(named) = name_find(self.db, self.file, name) else { return None };
        match queries::declaration_signature(self.db, named.first()).kind {
            SignatureKind::Import(target) => Some(target),
            _ => None,
        }
    }

    /// The name after a member's `.`, which R-143 points at, and its span.
    fn member_name(&self, node: NodeIndex) -> (&'checker str, Span) {
        let last = self.view.tree.last_token(node);
        let range = self.view.tree.tokens.range(last);
        let text = std::str::from_utf8(self.view.tree.tokens.text(last, self.view.source)).unwrap_or_default();
        (text, Span::new(FileId(0), range.start, range.end))
    }

    fn member_check(&mut self, node: NodeIndex) -> u32 {
        let Some(object) = self.view.slot(node, 0) else { return self.error_expression() };
        let (name, span) = self.member_name(node);
        if let Some(target) = self.scope_of(object) {
            let found = member_find(self.db, target, name);
            return self.declaration_value(found, name, node);
        }
        let checked = self.expression_check(object, None);
        let object_type = self.type_of(checked);
        if object_type.is_error() {
            return self.error_expression();
        }
        if object_type.is_pointer() {
            harness::not_supported("P1a");
        }
        let fields =
            match object_type.as_named().map(|declaration| queries::declaration_signature(self.db, declaration)) {
                Some(signature) => match &signature.kind {
                    SignatureKind::Struct(fields) => Some(fields.clone()),
                    SignatureKind::Error => return self.error_expression(),
                    _ => None,
                },
                None => None,
            };
        let Some(fields) = fields else {
            let message = format!("`{}` has no fields", self.name(object_type));
            self.error(Code::FieldUnknown, message, span, "no field");
            return self.error_expression();
        };
        match fields.iter().position(|field| name_text(self.db, field.name) == name) {
            Some(index) => {
                let field_type = fields[index].field_type;
                self.push(Expression::Field { object: checked, index: index as u32 }, field_type)
            }
            None => {
                let message = format!("`{}` has no field `{name}`", self.name(object_type));
                self.error(Code::FieldUnknown, message, span, "no such field");
                self.error_expression()
            }
        }
    }

    /// The functions a callee names: `name` or `scope.name`.
    fn callees_find(&mut self, callee: NodeIndex) -> Callees {
        let (found, name, span) = match self.view.kind(callee) {
            NodeKind::Identifier => {
                let name = self.view.token_text(callee);
                if self.local_find(name).is_some() {
                    harness::not_supported("P1a");
                }
                (name_find(self.db, self.file, name), name, self.view.token_span(callee))
            }
            NodeKind::Member => {
                let Some(object) = self.view.slot(callee, 0) else { return Callees::Silent };
                let (name, span) = self.member_name(callee);
                match self.scope_of(object) {
                    Some(target) => (member_find(self.db, target, name), name, span),
                    None => harness::not_supported("P5"),
                }
            }
            _ => harness::not_supported("P1a"),
        };
        match found {
            Found::Declarations(named) => {
                let functions: Vec<Declaration> = named
                    .entries()
                    .filter(|entry| entry.kind == DeclarationKind::Function)
                    .map(|entry| entry.declaration)
                    .collect();
                if functions.is_empty() {
                    self.error(Code::KindWrong, format!("`{name}` is no function"), span, "called here");
                    return Callees::Silent;
                }
                Callees::Functions(functions)
            }
            Found::Scalar(_) => {
                let message = format!("`{name}` is a type; a conversion is written `{name}.(value)`, R-044");
                self.error(Code::KindWrong, message, span, "called here");
                Callees::Silent
            }
            Found::Nothing { silent: true } => Callees::Silent,
            Found::Nothing { silent: false } => {
                self.error(Code::NameUnknown, format!("no function named `{name}`"), span, "not found");
                Callees::Silent
            }
        }
    }

    fn call_check(&mut self, node: NodeIndex) -> u32 {
        let Some(callee) = self.view.slot(node, 0) else { return self.error_expression() };
        let arguments = self.view.slot(node, 1).map(|list| self.view.children(list)).unwrap_or_default();
        let candidates = match self.callees_find(callee) {
            Callees::Functions(functions) => functions,
            Callees::Silent => return self.arguments_alone(&arguments),
        };
        let signatures: Vec<(Declaration, FunctionSignature)> = candidates
            .iter()
            .filter_map(|&declaration| {
                let signature = queries::declaration_signature(self.db, declaration);
                signature.function().cloned().map(|function| (declaration, function))
            })
            .collect();
        if signatures.len() != candidates.len() {
            return self.arguments_alone(&arguments);
        }
        let span = self.callee_span(callee);
        if let [(declaration, function)] = signatures.as_slice() {
            if function.parameters.len() != arguments.len() {
                let message =
                    format!("this function takes {} arguments, given {}", function.parameters.len(), arguments.len());
                self.error(Code::ArgumentsInvalid, message, span, "called here");
                return self.arguments_alone(&arguments);
            }
            let checked: Vec<u32> = arguments
                .iter()
                .zip(&function.parameters)
                .map(|(&argument, &parameter)| self.expression_check(argument, Some(parameter)))
                .collect();
            return self.call_push(*declaration, function, checked);
        }
        self.overload_call(&signatures, &arguments, span)
    }

    /// The arguments of a call that chose no function, each checked alone so its own mistakes are reported once: a
    /// value by itself, a literal only when its text is malformed, since its type was the call's to give.
    fn arguments_alone(&mut self, arguments: &[NodeIndex]) -> u32 {
        for &argument in arguments {
            if !self.is_literal(argument) {
                self.expression_check(argument, None);
            } else if !Self::literal_reads(&self.view, argument) {
                self.literal_check(argument, None);
            }
        }
        self.error_expression()
    }

    /// Whether a literal's text reads as R-262's integer or R-106's string, before any type is given it; an untyped
    /// constant's value was read at its declaration.
    fn literal_reads(view: &View<'_>, node: NodeIndex) -> bool {
        match view.kind(node) {
            NodeKind::String => lang::string_decode(view.token_bytes(node)).is_ok(),
            NodeKind::Number => lang::integer_parse(view.token_bytes(node)).is_ok(),
            NodeKind::Identifier | NodeKind::Member => true,
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| Self::literal_reads(view, inner)),
            _ => view.children(node).last().is_some_and(|&number| Self::literal_reads(view, number)),
        }
    }

    /// A call of the one overload whose parameters take the arguments, R-186: each value of its parameter's type,
    /// each literal of a type it fits. Every value is checked once, into the body, before the choice; the literals
    /// take the chosen parameters' types after it.
    fn overload_call(
        &mut self,
        signatures: &[(Declaration, FunctionSignature)],
        arguments: &[NodeIndex],
        span: Span,
    ) -> u32 {
        let values: Vec<Option<u32>> = arguments
            .iter()
            .map(|&argument| (!self.is_literal(argument)).then(|| self.expression_check(argument, None)))
            .collect();
        let literals_read =
            arguments.iter().all(|&argument| !self.is_literal(argument) || Self::literal_reads(&self.view, argument));
        if !literals_read || values.iter().flatten().any(|&value| self.type_of(value).is_error()) {
            for (&argument, value) in arguments.iter().zip(&values) {
                if value.is_none() && !Self::literal_reads(&self.view, argument) {
                    self.literal_check(argument, None);
                }
            }
            return self.error_expression();
        }
        let fits = |checker: &Self, function: &FunctionSignature| {
            function.parameters.len() == arguments.len()
                && function.parameters.iter().zip(&values).zip(arguments).all(
                    |((&parameter, value), &node)| match value {
                        Some(value) => checker.type_of(*value) == parameter,
                        None => checker.literal_fits(node, parameter),
                    },
                )
        };
        let mut fitting = signatures.iter().filter(|(_, function)| fits(self, function));
        let (chosen, more) = (fitting.next(), fitting.count());
        match (chosen, more) {
            (Some((declaration, function)), 0) => {
                let checked: Vec<u32> = arguments
                    .iter()
                    .zip(&values)
                    .zip(&function.parameters)
                    .map(|((&argument, value), &parameter)| match value {
                        Some(value) => *value,
                        None => self.literal_check(argument, Some(parameter)),
                    })
                    .collect();
                self.call_push(*declaration, function, checked)
            }
            // A candidate that takes the arguments once a value widens into its parameter is R-282's second tier,
            // P2's.
            (None, _)
                if signatures.iter().any(|(_, function)| {
                    function.parameters.len() == arguments.len()
                        && function.parameters.iter().zip(&values).zip(arguments).all(|((&parameter, value), &node)| {
                            match value {
                                Some(value) => {
                                    let found = self.type_of(*value);
                                    found == parameter || found.widens_to(parameter)
                                }
                                None => self.literal_fits(node, parameter),
                            }
                        })
                }) =>
            {
                harness::not_supported("P2")
            }
            (None, _) => {
                let given: Vec<String> = values
                    .iter()
                    .map(|value| value.map_or("a literal".to_owned(), |value| self.name(self.type_of(value))))
                    .collect();
                let message = format!("no overload of this function takes ({})", given.join(", "));
                self.error(Code::ArgumentsInvalid, message, span, "called here");
                self.error_expression()
            }
            // Several fit only through a literal's class, R-261, or only the result type could decide between
            // them: R-186's choice among parameter overloads, P2's.
            (Some(_), _) => harness::not_supported("P2"),
        }
    }

    /// Whether a literal takes a type: a string `String` or `*u8` alone, R-106, an integer or an untyped constant any
    /// integer scalar that holds it, R-261, R-310.
    fn literal_fits(&self, node: NodeIndex, parameter: Type) -> bool {
        let view = &self.view;
        match view.kind(node) {
            NodeKind::String => {
                let string = queries::language_items(self.db).string.map(Type::named);
                Some(parameter) == Type::scalar(Scalar::U8).pointer_to(false) || Some(parameter) == string
            }
            NodeKind::Paren => view.slot(node, 0).is_some_and(|inner| self.literal_fits(inner, parameter)),
            NodeKind::Identifier | NodeKind::Member => match (self.untyped_constant(node), parameter.as_scalar()) {
                (Some(value), Some(scalar)) => lang::integer_literal(scalar, value).is_ok(),
                _ => false,
            },
            _ => {
                let negative = view.kind(node) == NodeKind::Chain;
                let number = if negative { view.children(node).last().copied() } else { Some(node) };
                let value = number.and_then(|number| lang::integer_parse(view.token_bytes(number)).ok());
                match (value, parameter.as_scalar()) {
                    (Some(value), Some(scalar)) => {
                        let value = if negative { Integer::negative(value.magnitude) } else { value };
                        lang::integer_literal(scalar, value).is_ok()
                    }
                    _ => false,
                }
            }
        }
    }

    fn callee_span(&self, callee: NodeIndex) -> Span {
        match self.view.kind(callee) {
            NodeKind::Member => self.member_name(callee).1,
            _ => self.view.token_span(callee),
        }
    }

    /// The call of a chosen function over its checked arguments: an intrinsic's row or a call.
    fn call_push(&mut self, declaration: Declaration, function: &FunctionSignature, checked: Vec<u32>) -> u32 {
        if function.implementation == Implementation::Missing
            || checked.iter().any(|&argument| self.body.expressions[argument as usize] == Expression::Error)
        {
            return self.error_expression();
        }
        let start = self.body.arguments.len() as u32;
        self.body.arguments.extend(checked);
        let arguments = [start, self.body.arguments.len() as u32];
        if let Implementation::Intrinsic(intrinsic) = function.implementation {
            return self.push(Expression::Intrinsic { intrinsic, arguments }, function.result);
        }
        let next = self.body.callees.len() as u32;
        let callee = *self.callee_indices.entry(queries::declaration_index(declaration)).or_insert(next);
        if callee == next {
            self.body.callees.push(declaration);
        }
        self.push(Expression::Call { callee, arguments }, function.result)
    }

    /// `T.(x)`, R-044: a literal into `T`, or a call of the one conversion `T.(_)` declared over `x`'s type, which
    /// `std/core` declares for the integers that widen into `T`; every other integer conversion is a `std/convert`
    /// call, R-031.
    fn convert_check(&mut self, node: NodeIndex) -> u32 {
        let (Some(type_node), Some(value)) = (self.view.slot(node, 0), self.view.slot(node, 1)) else {
            return self.error_expression();
        };
        let mut reader = SignatureReader {
            db: self.db,
            file: self.file,
            view: View { tree: self.view.tree, source: self.view.source },
            diagnostics: Vec::new(),
        };
        let target = reader.type_read(type_node);
        self.body.diagnostics.append(&mut reader.diagnostics);
        if self.is_literal(value) {
            return self.literal_check(value, Some(target));
        }
        let checked = self.expression_check(value, None);
        let source = self.type_of(checked);
        if target.is_error() || source.is_error() {
            return self.error_expression();
        }
        let operators = queries::operators(self.db);
        let found = operators.find("", target, source);
        let span = self.view.token_span(node);
        match (found.first, found.count) {
            (Some(entry), 1) => self.operator_call(entry.declaration, vec![checked]),
            (None, _) if prelude_broken(self.db) => self.error_expression(),
            (None, _) => {
                let integers = source
                    .as_scalar()
                    .zip(target.as_scalar())
                    .filter(|(from, to)| from.is_integer() && to.is_integer());
                let message = match integers {
                    _ if source == target => format!(
                        "no conversion `{0}.(_)` takes `{0}`: the value is one already, and `T.(x)` calls a declared \
                         `T.(_)`, R-044",
                        self.name(target)
                    ),
                    Some((from, to)) => format!(
                        "`{to}.(_)` takes the integer types that widen into `{to}`, and `{from}` does not; \
                         a narrowing or sign-changing conversion is a `std/convert` call, R-031"
                    ),
                    None => format!("no conversion `{}.(_)` takes `{}`", self.name(target), self.name(source)),
                };
                self.error(Code::ConversionInvalid, message, span, "converted here");
                self.error_expression()
            }
            (Some(_), count) => {
                let message = format!("{count} conversions `{}.(_)` take `{}`", self.name(target), self.name(source));
                self.error(Code::OverloadAmbiguous, message, span, "converted here");
                self.error_expression()
            }
        }
    }

    /// The call of an operator or conversion declaration over its checked operands.
    fn operator_call(&mut self, declaration: Declaration, operands: Vec<u32>) -> u32 {
        let signature = queries::declaration_signature(self.db, declaration);
        match signature.function() {
            Some(function) => self.call_push(declaration, function, operands),
            None => self.error_expression(),
        }
    }

    /// A chain, R-269: a negated literal, or one binary operator repeated, folded as its group associates, so a
    /// second operator of a group of `associativity = .none` is an error; chains of several operators wait for P1b's
    /// precedence pass.
    fn chain_check(&mut self, node: NodeIndex) -> u32 {
        let children = self.view.children(node);
        let is_operator = |view: &View<'_>, child: NodeIndex| view.kind(child) == NodeKind::Operator;
        if children.len() < 3 || children.len().is_multiple_of(2) {
            harness::not_supported("P1a");
        }
        let operators: Vec<NodeIndex> = children.iter().copied().skip(1).step_by(2).collect();
        let operands: Vec<NodeIndex> = children.iter().copied().step_by(2).collect();
        if operands.iter().any(|&operand| is_operator(&self.view, operand))
            || operators.iter().any(|&operator| !is_operator(&self.view, operator))
        {
            harness::not_supported("P1a");
        }
        let symbol = self.view.token_text(operators[0]);
        if operators.iter().any(|&operator| {
            self.view.token_text(operator) != symbol
                || Fixity::from_word(self.view.tree.data(operator)[0]) != Fixity::Infix
        }) {
            harness::not_supported("P1b");
        }
        if symbol == "=" || symbol.ends_with('=') && !matches!(symbol, "==" | "!=" | "<=" | ">=") {
            harness::not_supported("P1a");
        }
        let associativity = match queries::operators(self.db).group(symbol) {
            _ if operators.len() == 1 => Associativity::Left,
            SymbolGroup::Grouped(associativity) => associativity,
            // The first operator already has no declaration, its one error whichever way the chain folds.
            SymbolGroup::Undeclared => Associativity::Left,
            SymbolGroup::Ungrouped => harness::not_supported("P1b"),
        };
        let folded = match associativity {
            Associativity::Left => {
                let mut left = self.operand_of(operands[0]);
                for (index, &right) in operands.iter().enumerate().skip(1) {
                    left = Operand::Checked(self.binary_check(left, self.operand_of(right), operators[index - 1]));
                }
                left
            }
            Associativity::Right => {
                let mut right = self.operand_of(operands[operands.len() - 1]);
                for index in (0..operands.len() - 1).rev() {
                    right =
                        Operand::Checked(self.binary_check(self.operand_of(operands[index]), right, operators[index]));
                }
                right
            }
            Associativity::None => {
                let message = format!(
                    "`{symbol}` does not chain: its precedence group is `associativity = .none`, R-269; parenthesize \
                     one pair"
                );
                self.error(Code::ChainInvalid, message, self.view.token_span(operators[1]), "a second operator");
                for &operand in &operands {
                    self.operand_alone(operand);
                }
                return self.error_expression();
            }
        };
        match folded {
            Operand::Checked(checked) => checked,
            Operand::Node(_) | Operand::Literal(_) => self.error_expression(),
        }
    }

    /// An operand of a chain that folds to no value, checked alone so its own mistakes are reported once.
    fn operand_alone(&mut self, node: NodeIndex) {
        match self.operand_of(node) {
            Operand::Literal(literal) if !Self::literal_reads(&self.view, literal) => {
                self.literal_check(literal, None);
            }
            Operand::Literal(_) | Operand::Checked(_) => {}
            Operand::Node(node) => {
                self.expression_check(node, None);
            }
        }
    }

    fn operand_of(&self, node: NodeIndex) -> Operand {
        if self.is_literal(node) && self.view.kind(node) != NodeKind::String {
            Operand::Literal(node)
        } else {
            Operand::Node(node)
        }
    }

    /// `left op right` through the one operator declaration over the operands' types, a literal taking the other
    /// operand's type, both `s32` when both are literals, R-261.
    fn binary_check(&mut self, left: Operand, right: Operand, operator: NodeIndex) -> u32 {
        let literal_first = matches!(left, Operand::Literal(_)) && !matches!(right, Operand::Literal(_));
        let (left, right) = if literal_first {
            let right = self.operand_value(right, None);
            let left = self.operand_value(left, Some(self.type_of(right)));
            (left, right)
        } else {
            let left = self.operand_value(left, None);
            let right = self.operand_value(right, Some(self.type_of(left)));
            (left, right)
        };
        let (left_type, right_type) = (self.type_of(left), self.type_of(right));
        if left_type.is_error() || right_type.is_error() {
            return self.error_expression();
        }
        let symbol = self.view.token_text(operator);
        let operators = queries::operators(self.db);
        let found = operators.find(symbol, left_type, right_type);
        let span = self.view.token_span(operator);
        match (found.first, found.count) {
            (Some(entry), 1) => self.operator_call(entry.declaration, vec![left, right]),
            (None, _) if prelude_broken(self.db) => self.error_expression(),
            // R-031's operand join takes the wider of two integer types when one widens into the other, P2's.
            (None, _) if left_type.widens_to(right_type) || right_type.widens_to(left_type) => {
                harness::not_supported("P2")
            }
            (None, _) => {
                let message =
                    format!("no operator `{symbol}` takes `{}` and `{}`", self.name(left_type), self.name(right_type));
                self.error(Code::OperatorUnknown, message, span, "this operator");
                self.error_expression()
            }
            (Some(_), count) => {
                let message = format!("{count} operators `{symbol}` take these operands");
                self.error(Code::OverloadAmbiguous, message, span, "this operator");
                self.error_expression()
            }
        }
    }

    /// An operand checked: a literal into the integer type the other operand has, `s32` without one, R-261.
    fn operand_value(&mut self, operand: Operand, other: Option<Type>) -> u32 {
        match operand {
            Operand::Checked(checked) => checked,
            Operand::Node(node) => self.expression_check(node, None),
            Operand::Literal(node) => {
                let into = other.filter(|other| other.as_scalar().is_some_and(Scalar::is_integer));
                self.literal_check(node, into)
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------- lowering input

/// How the lowering lays out a type, the checker's answer so the lowering reads no type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    /// No bytes: `void` and `noreturn`.
    Void,
    Scalar(Scalar),
    Pointer,
    /// A struct by its index in `FunctionInput::structs`.
    Struct(u32),
}
const _: () = assert!(size_of::<Shape>() == 8);

/// A struct's layout: its size, alignment and its fields, a range of `FunctionInput::fields` in declaration order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct StructLayout {
    pub declaration: Declaration,
    pub align: u32,
    pub size: u64,
    pub fields: [u32; 2],
}
const _: () = assert!(size_of::<StructLayout>() == 24);

/// A function a body calls: its symbol, a range of `FunctionInput::text`, whether it is a C function, and the shape
/// of its result.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CalleeInput {
    pub symbol: [u32; 2],
    pub c: bool,
    pub result: Shape,
}
const _: () = assert!(size_of::<CalleeInput>() == 20);

/// What the lowering reads for one function, position-free: its stable symbol, the shapes of its parameters, its
/// result and each expression, its checked body, each callee by the body's callee index, and the layout of every
/// struct it touches, a struct after the structs it holds.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FunctionInput {
    pub symbol: String,
    pub parameters: Vec<Shape>,
    pub result: Shape,
    pub body: Arc<CheckedBody>,
    /// Each expression's shape, at its index in the body.
    pub shapes: Vec<Shape>,
    pub callees: Vec<CalleeInput>,
    pub structs: Vec<StructLayout>,
    /// Each field's offset and shape, one struct's after another.
    pub fields: Vec<(u64, Shape)>,
    /// The callees' symbols, one after another.
    pub text: String,
}

impl FunctionInput {
    pub fn callee_symbol(&self, callee: &CalleeInput) -> &str {
        &self.text[callee.symbol[0] as usize..callee.symbol[1] as usize]
    }

    pub fn struct_fields(&self, layout: &StructLayout) -> &[(u64, Shape)] {
        &self.fields[layout.fields[0] as usize..layout.fields[1] as usize]
    }
}

/// The function's stable symbol, R-025: `<scope path>.<name>(<parameter types>) -> <result type>`, a C function's
/// its C symbol, R-057.
pub fn function_symbol(db: Db<'_>, declaration: Declaration) -> String {
    let signature = queries::declaration_signature(db, declaration);
    let scope = scope_path(db, declaration.file(db));
    let name = match &signature.kind {
        SignatureKind::Operator(operator) if name_text(db, operator.operator).is_empty() => {
            format!("{}.(_)", type_symbol(db, operator.owner))
        }
        SignatureKind::Operator(operator) => {
            format!("{}.(_ {} _)", type_symbol(db, operator.owner), name_text(db, operator.operator))
        }
        _ => declaration_name(db, declaration).to_owned(),
    };
    let Some(function) = signature.function() else { return format!("{scope}.{name}") };
    if let Implementation::CImport { symbol, .. } = &function.implementation {
        return name_text(db, *symbol).to_owned();
    }
    let parameters: Vec<String> = function.parameters.iter().map(|parameter| type_symbol(db, *parameter)).collect();
    format!("{scope}.{name}({}) -> {}", parameters.join(", "), type_symbol(db, function.result))
}

/// The input of a function whose body checked clean, `None` for any other declaration.
pub(crate) fn function_input_build(db: Db<'_>, declaration: Declaration) -> Option<FunctionInput> {
    let signature = queries::declaration_signature(db, declaration);
    let function = signature.function()?;
    if function.implementation != Implementation::Body || !signature.diagnostics.is_empty() {
        return None;
    }
    let body = queries::body_check(db, declaration);
    if !body.is_clean() {
        return None;
    }
    let items = queries::language_items(db);
    let mut shapes =
        Shapes { db, empty: [items.void, items.noreturn], structs: Vec::new(), fields: Vec::new(), open: Vec::new() };
    let mut text = String::new();
    let mut callees = Vec::with_capacity(body.callees.len());
    for &callee in &body.callees {
        let callee_signature = queries::declaration_signature(db, callee);
        let callee_function = callee_signature.function()?;
        let start = text.len() as u32;
        text.push_str(&function_symbol(db, callee));
        callees.push(CalleeInput {
            symbol: [start, text.len() as u32],
            c: matches!(callee_function.implementation, Implementation::CImport { .. }),
            result: shapes.shape(callee_function.result).2,
        });
    }
    let parameters: Vec<Shape> = function.parameters.iter().map(|&parameter| shapes.shape(parameter).2).collect();
    let result = shapes.shape(function.result).2;
    let expression_shapes: Vec<Shape> = body.types.iter().map(|&written| shapes.shape(written).2).collect();
    let symbol = function_symbol(db, declaration);
    harness::log!(Level::Debug, "check.input", text = &symbol);
    harness::counter!("check.inputs", 1);
    Some(FunctionInput {
        symbol,
        parameters,
        result,
        body,
        shapes: expression_shapes,
        callees,
        structs: shapes.structs,
        fields: shapes.fields,
        text,
    })
}

/// The shapes of one function's types and the layouts of the structs among them.
struct Shapes<'shapes> {
    db: Db<'shapes>,
    /// The declarations of `void` and `noreturn`, which lay out as nothing.
    empty: [Option<Declaration>; 2],
    structs: Vec<StructLayout>,
    fields: Vec<(u64, Shape)>,
    /// The structs being laid out, outermost first.
    open: Vec<Declaration>,
}

impl Shapes<'_> {
    /// A type's size, alignment and shape, adding the layout of a struct it is to `structs`.
    fn shape(&mut self, written: Type) -> (u64, u32, Shape) {
        if written.is_pointer() {
            return (8, 8, Shape::Pointer);
        }
        match written.base {
            Base::Scalar(scalar) => {
                let bytes = u64::from(scalar.bits() / 8);
                (bytes, bytes as u32, Shape::Scalar(scalar))
            }
            Base::Named(declaration) if self.empty.contains(&Some(declaration)) => (0, 1, Shape::Void),
            Base::Named(declaration) => self.struct_layout(declaration),
            Base::Error => (0, 1, Shape::Void),
        }
    }

    /// A struct's layout, C's rule of each field at its alignment and the size rounded to the largest; a struct that
    /// holds itself by value is P1a's `type_layout` to refuse.
    fn struct_layout(&mut self, declaration: Declaration) -> (u64, u32, Shape) {
        if let Some(index) = self.structs.iter().position(|layout| layout.declaration == declaration) {
            let layout = &self.structs[index];
            return (layout.size, layout.align, Shape::Struct(index as u32));
        }
        if self.open.contains(&declaration) {
            harness::not_supported("P1a");
        }
        let signature = queries::declaration_signature(self.db, declaration);
        let SignatureKind::Struct(fields) = &signature.kind else { return (0, 1, Shape::Void) };
        self.open.push(declaration);
        let mut offset = 0u64;
        let mut align = 1u32;
        let placed: Vec<(u64, Shape)> = fields
            .iter()
            .map(|field| {
                let (size, field_align, shape) = self.shape(field.field_type);
                offset = offset.next_multiple_of(u64::from(field_align));
                let at = offset;
                offset += size;
                align = align.max(field_align);
                (at, shape)
            })
            .collect();
        self.open.pop();
        let size = offset.next_multiple_of(u64::from(align));
        let start = self.fields.len() as u32;
        self.fields.extend(placed);
        self.structs.push(StructLayout { declaration, align, size, fields: [start, self.fields.len() as u32] });
        (size, align, Shape::Struct((self.structs.len() - 1) as u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pointer_prefix_names_the_outermost_level_first() {
        let byte = Type::scalar(Scalar::U8);
        let outer_mut = byte.pointer_to(false).and_then(|pointer| pointer.pointer_to(true));
        let inner_mut = byte.pointer_to(true).and_then(|pointer| pointer.pointer_to(false));
        assert_eq!(outer_mut.map(Type::pointer_prefix).as_deref(), Some("*mut *"));
        assert_eq!(inner_mut.map(Type::pointer_prefix).as_deref(), Some("**mut "));
    }
}
