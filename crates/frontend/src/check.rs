//! The checker, COMPILER_SPEC, Pipeline: names, types, signatures and bodies. For a declaration:
//!
//! 1. `declaration_signature` reads its signature copy alone and gives its parameter and result types, a struct's
//!    fields, an import's file or a constant's value, with the marks of R-401, R-247 and R-057 checked.
//! 2. `body_check` reads its body copy and the signatures it names and gives a `CheckedBody`, flat arrays of typed
//!    expressions and statements that the lowering reads and nothing else.
//!
//! Both are plain functions here, called by the queries of `database.rs`, and their diagnostics are positioned in the
//! declaration's copy, which `Database::file_check` moves to the file.
//!
//! A declaration with a syntax error is not checked past it, its body alone when the error stands there, and a name
//! that finds nothing where a file that did not read, or a statement with a syntax error, could have declared it gives
//! the error type without a diagnostic, so every mistake is one diagnostic, R-380, and every independent one is
//! reported, R-142. What a later phase brings ends the run as not supported yet, at the phase that brings it.
//!
//! This file holds the program, the syntax helpers, the rows of a `CheckedBody` and the choice of the check a node
//! takes; `check/` holds the rest.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::path::Path;
use std::sync::Arc;

use harness::meter::{self, owner_enter};

use self::names::{Binding, Scope};
use self::range_variables::{RangeVariables, range_types_settle};
use crate::database::{
    self as queries, BodySummary, Declaration, DeclarationKind, DeclarationSyntax, DeclarationTable, Instance, Program,
    SourceFile, SyntaxFault, TAG_NAME_START, declaration_name,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::expand::{self, Expanded, Expansion};
use crate::instances::HeldBy;
use crate::interpret::{EntryRefusal, Value, refusal_take};
use crate::lang::{self, Intrinsic, Scalar, TrapKind};
use crate::layout::{self, LayoutKind};
use crate::loader::Layout;
use crate::meta;
use crate::outline::OutlineEntry;
use crate::precedence::{self, FoldRef, FoldedChains};
use crate::query::{LocalInScope, Seen};
use crate::syntax::{Fixity, NodeIndex, NodeKind, SyntaxTree, TokenIndex, TokenKind};

mod c_interop;
mod calls;
mod candidates;
mod captures;
mod characters;
mod clauses;
mod contexts;
mod control;
mod coverage;
mod dead_arms;
mod depth;
mod dump;
mod early_return;
mod embed;
mod entry;
mod enums;
mod folding;
mod forms;
mod function_values;
mod generics;
mod input;
mod integers;
mod literals;
mod names;
mod niches;
mod open_values;
mod operator_uses;
mod operators;
mod patterns;
mod places;
mod range_variables;
mod scope_parameters;
mod scopes;
mod shaders;
mod shapes;
mod shifts;
mod show;
mod signatures;
mod slices;
mod string_switch;
mod tags;
mod tail_calls;
mod test_functions;
mod tuples;
mod types;
mod union_conversions;
mod uses;
mod values;
mod vectors;

pub use clauses::Requirement;
pub(crate) use clauses::clause_diagnostics;
pub(crate) use contexts::{
    TaggedField, field_type_of, tagged_field_copy, tagged_field_declaration, tagged_fields_find, tagged_fields_order,
};
use contexts::{context_start_body, is_context};
pub(crate) use dead_arms::live_body_build;
pub(crate) use depth::{callees_own, deep_calls_diagnostic, is_row_reported};
pub(crate) use dump::declaration_item;
pub use entry::{ENTRY_NAME, Entry};
pub(crate) use entry::{entry_error, entry_find};
pub use enums::{EnumSignature, EnumValue};
pub(crate) use enums::{enum_value_names_build, has_enum_value};
pub use forms::form_find;
pub(crate) use forms::kept_form_raised;
pub use generics::{CompileTimeKind, CompileTimeParameter, TypeParameters};
pub(crate) use generics::{
    INSTANCE_DEPTH_MAX, Members, declared_parameters_named, inherited_signature_build, members_of,
    type_parameters_build,
};
pub use input::{
    AggregateLayout, CalleeInput, Convention, Conversion, FunctionInput, InputMissing, NicheLayout, ParameterRole,
    ShaderFunction, ShaderInput, ShaderParameter, Shape, SharedImport, StructNames, declaration_path,
    declaration_path_within, function_input_of, function_symbol, instance_symbol,
};
pub(crate) use input::{
    attached_scope, error_origin, function_input_build, function_input_lowered, imports_shared, index_input_build,
    index_reaches_trap, input_missing, instance_symbol_write, name_last, named_symbol_write, shader_input_build,
    written_as,
};
pub(crate) use names::{
    Found, MacroNames, alias_as_written_build, alias_target_build, are_names_as_written, compile_time_names_build,
    duplicate_error, function_duplicated, macro_as_written, macro_at_build, macro_names_build, names_as_written,
    scope_bound,
};
pub use niches::{Niche, NicheBits};
pub use operators::{Attached, Attachments, OperatorEntry, OperatorMatches, Operators};
pub(crate) use operators::{
    attached_anywhere, attached_named, attachments_build, form_unreached, operator_name_key, operators_build,
    outlined_attached_build, shape_functions_build, takes_waiting_type,
};
pub(crate) use patterns::variant_order_build;
pub use scope_parameters::{
    ImportInstance, ProgramScopes, ScopeHead, ScopeParameter, ScopeTable, SingleBroken, SingleSet,
};
pub(crate) use scope_parameters::{
    argument_given, arguments_symbol_build, endless_diagnostics, file_instances, has_every_parameter, holds_arguments,
    import_instance_build, import_prefix_build, is_import_endless, is_parameter_of_scope, program_scopes_build,
    root_unset_error, scope_head_build, scope_name_shown, scopes_all, single_diagnostics, singles_broken_build,
};
pub(crate) use scopes::{
    Cycles, GenericsHeld, ImportedFile, Needs, ScopePaths, arguments_key, cycles_build, declaration_needs_build,
    directory_diagnostics, directory_scopes_build, generics_held_build, held_parameters, import_scope,
    import_scope_find, imported_files, imported_files_shared, instance_cycle_diagnostic, is_clause_circular,
    is_name_of_every_file, is_signature_of_scalars, name_diagnostics, names_told_apart, needs_past_build,
    needs_too_long_build, outlined_cycles_build, scope_diagnostics_build, scope_path_diagnostics, scope_paths_build,
    stable_key,
};
pub use shaders::{
    SampledTexture, ShaderMark, ShaderPlace, ShaderPlaces, ShaderRefusal, ShaderSignature, ShaderStage, texture_of,
};
pub(crate) use shaders::{ShaderCode, shader_code_build, shader_diagnostics_build, unlowered_place_find};
pub(crate) use shapes::{StatedConstant, shape_constant_types_build, shape_requirement_build};
pub use signatures::{
    AttachedSignature, FieldSignature, FunctionSignature, Implementation, OperatorSignature, Owner, Signature,
    SignatureKind, TypeArgument, VariantSignature,
};
pub(crate) use signatures::{c_symbol_written, field_type_read, import_literal_error, signature_build};
pub(crate) use tags::{NamedMark, NamedTag, declaration_tags, named_marks, named_tags};
pub(crate) use test_functions::test_functions_find;
pub use test_functions::{TestFunction, TestResult};
pub(crate) use types::{NameWriting, levels_shown, type_text};
pub use types::{Type, TypeKey, TypeList, type_name, type_pool_new, type_symbol};

/// The database a query body reads.
pub type Db<'database> = &'database dyn salsa::Database;

/// The prelude's file under the toolchain's `lib/language/`, R-258.
pub const PRELUDE_FILE: &str = "core.nl";
/// The file of `scope "std/meta"`.
const META_FILE: &str = "meta.nl";
/// The file of `scope "std/context"`, which a program that names `context` holds without an import, R-200.
pub(crate) const CONTEXT_FILE: &str = "context.nl";
/// What every function calls the context of its thread, and the language item that is its type.
pub(crate) const CONTEXT_NAME: &str = "context";

/// The library a `@c_import` of a single file names, the platform's C library, R-057.
pub const C_LIBRARY: &str = "c";

/// How many constants, aliases and types may need each other in a row, R-198, the parser's `NESTING_MAX`: a query asks
/// the next one's on the same stack, first when it runs and again when a later revision verifies it, so the depth has a
/// bound that no program passes by its size.
pub const NEEDS_MAX: usize = 256;

// ----------------------------------------------------------------------------------------------------- the program

fn layout(db: Db<'_>) -> &Layout {
    Program::get(db).layout(db)
}

pub(crate) fn program_files(db: Db<'_>) -> &[SourceFile] {
    Program::get(db).files(db)
}

fn file_at(db: Db<'_>, path: &Path) -> Option<SourceFile> {
    let files = program_files(db);
    files.binary_search_by(|file| file.path(db).as_path().cmp(path)).ok().map(|index| files[index])
}

pub fn file_is_std(db: Db<'_>, file: SourceFile) -> bool {
    layout(db).library.is_std(file.path(db))
}

/// Whether an edit of the file may give a clean name of an outlined file a mistake: the file is the toolchain's, or the
/// program holds a file of another place whose declarations may take the symbol of a type's member there,
/// `ScopePaths::takes_members`, since then the edited file may hold what one of them is made of. A file of `std` that
/// imports one of the project would bring a mistake too. None shipped names one, but those that wait for a binding not
/// shipped yet, as `scope "tomcrypt"`, find the project's file of that name.
pub(crate) fn std_may_mistake(db: Db<'_>, file: SourceFile) -> bool {
    file_is_std(db, file) || queries::scope_paths(db).takes_members
}

/// Whether a file is the binding of a shipped C library, R-403.
pub(crate) fn file_is_binding(db: Db<'_>, file: SourceFile) -> bool {
    layout(db).library.is_binding(file.path(db))
}

/// The prelude, `language/core.nl`, when the program holds it, through its query.
pub fn prelude(db: Db<'_>) -> Option<SourceFile> {
    queries::prelude(db)
}

/// `prelude`'s body.
pub(crate) fn prelude_find(db: Db<'_>) -> Option<SourceFile> {
    file_at(db, &layout(db).library.language_file(PRELUDE_FILE))
}

/// Whether the file is `std/meta.nl`, whose names type a template's operands, R-268.
pub(crate) fn is_meta(db: Db<'_>, file: SourceFile) -> bool {
    *file.path(db) == layout(db).library.std_file(META_FILE)
}

/// The type `std/meta` declares as `name`, whose values the compiler writes or reads.
pub(crate) fn meta_type_find(db: Db<'_>, name: &str) -> Option<Declaration> {
    let meta = file_at(db, &layout(db).library.std_file(META_FILE))?;
    let Found::Declarations(named) = names::name_declared(db, Scope::whole(db, meta), name) else { return None };
    (named.kind() == DeclarationKind::Type).then(|| named.first())
}

/// Whether a type is an `@opaque` one of `std/meta`, `meta.Declaration`, whose members code that runs at compile time
/// reads, R-160, from P5 on.
fn is_meta_handle(db: Db<'_>, written: Type) -> bool {
    let Some(declaration) = written.as_named(db) else { return false };
    queries::declaration_signature(db, declaration).is_opaque && is_meta(db, declaration.file(db))
}

/// Whether a file did not read or parse whole: no function of it is lowered and no chain of it folded, whose text a
/// recovery may have guessed.
pub fn file_broken(db: Db<'_>, file: SourceFile) -> bool {
    !queries::is_outlined(db, file) && !queries::file_diagnostics(db, file).is_empty()
}

/// Whether a syntax error or a failed read could have lost a declaration of `name` in the file, `_` for an operator, or
/// a pattern that waits for a later phase binds it: it is not missed aloud.
pub(crate) fn name_lost(db: Db<'_>, file: SourceFile, name: &str) -> bool {
    queries::names_lost(db, file).holds(name)
}

/// Whether the prelude is loaded and lost anything to a syntax error, a failed read or a pattern, an outlined one a
/// language item or an operator on types: neither is missed aloud, since a mark or a type names it and no name does.
fn prelude_broken(db: Db<'_>) -> bool {
    let Some(core) = prelude(db) else { return false };
    let Some(outline) = queries::file_outline(db, core) else {
        return !queries::names_lost(db, core).is_empty();
    };
    let is_of_types =
        |entry: &&OutlineEntry| queries::outline_text(db, core, [entry.name[0], entry.owner_end]) == "type";
    let marked = outline.marked.iter().map(|&index| &outline.entries[index as usize]);
    marked
        .chain(outline.entries.iter().filter(is_of_types))
        .any(|entry| queries::declaration_syntax(db, queries::outline_declaration(db, core, entry)).is_none())
}

/// The file's scope path, R-025, with the arguments it stands under, R-229.
pub fn scope_path(db: Db<'_>, file: SourceFile) -> Cow<'_, str> {
    let path = file.input(db).scope_path(db);
    if file.is_instance() {
        Cow::Owned(format!("{path}{}", queries::arguments_symbol(db, file)))
    } else {
        Cow::Borrowed(path)
    }
}

/// The scope path of a file in the program's layout, R-025, that of its path without its extension.
pub(crate) fn file_path_scope(layout: &Layout, path: &Path) -> String {
    let extension = path.extension().and_then(OsStr::to_str);
    let stripped = extension.and_then(|extension| path.to_str()?.strip_suffix(extension)?.strip_suffix('.'));
    match stripped {
        Some(stripped) => path_scope(layout, Path::new(stripped)),
        None => path_scope(layout, &path.with_extension("")),
    }
}

/// The scope path of a file's path without its extension or of a directory's: its path from the project root, a shipped
/// binding's from `bindings/` or, in a scope of the toolchain's `lib/`, its path from there, `/` turned into `.`.
fn path_scope(layout: &Layout, path: &Path) -> String {
    let (prefix, relative) = match layout.library.scope_path(path) {
        Some(shipped) => (shipped.scope, shipped.relative),
        None => {
            let own = path.strip_prefix(&layout.project).or_else(|_| path.strip_prefix(layout.library.bindings()));
            ("", own.unwrap_or(path))
        }
    };
    // The load asks this of every file, so the text is made once, at its length.
    let dot = usize::from(!prefix.is_empty());
    let mut scope = String::with_capacity(prefix.len() + dot + relative.as_os_str().len());
    scope.push_str(prefix);
    for segment in relative {
        if !scope.is_empty() {
            scope.push('.');
        }
        scope.push_str(&segment.to_string_lossy());
    }
    scope
}

/// The name a message gives a file's scope: the one it states, R-238, or its path when it states none.
fn scope_name(db: Db<'_>, file: SourceFile) -> String {
    match queries::file_head(db, file).scope_name {
        name if name.is_empty() => scope_path(db, file).into_owned(),
        name => name,
    }
}

/// A declaration's own path, R-025: its scope path and name or, for a constant of a body, the symbol of the function
/// that holds it and its name, with its place among the body's of that name when it is not the first, R-065.
fn path_named(db: Db<'_>, declaration: Declaration, name: &str) -> String {
    path_within(db, &scope_path(db, declaration.file(db)), declaration, name)
}

/// The bytes a symbol has room for before its text grows.
const SYMBOL_BYTES: usize = 96;

/// `path_named` with the scope path of the declaration's file at hand.
fn path_within(db: Db<'_>, scope: &str, declaration: Declaration, name: &str) -> String {
    let mut path = String::with_capacity(SYMBOL_BYTES);
    path_write(db, scope, declaration, name, &mut path);
    path
}

/// Adds `path_within` to `text`. A function that waits for a later phase has no symbol yet, so what its body declares
/// stands under its path.
fn path_write(db: Db<'_>, scope: &str, declaration: Declaration, name: &str, text: &mut String) {
    let member = names::member_name(db, declaration).filter(|_| name == declaration_name(db, declaration));
    let name = member.as_deref().unwrap_or(name);
    let Some(owner) = declaration.owner(db) else {
        text.extend([scope, ".", name]);
        return;
    };
    match queries::signature_kept(db, owner) {
        Ok(_) => instance_symbol_write(db, scope, Instance::of(db, owner), text),
        Err(_) => text.push_str(&declaration_path(db, owner)),
    }
    text.extend([".", name]);
    let names = queries::body_declarations(db, owner).names.clone();
    let mut named = names.named(declaration_name(db, declaration));
    if let Some(place @ 1..) = named.position(|position| names.ordered(position).declaration == declaration) {
        text.push_str(&format!("#{place}"));
    }
}

/// The names of the scope a declaration stands in, its file's or a body's, or its own name's in an outlined file.
fn declaration_table(db: Db<'_>, declaration: Declaration) -> Arc<DeclarationTable> {
    match declaration.owner(db) {
        Some(owner) => queries::body_declarations(db, owner).names.clone(),
        None if queries::is_outlined(db, declaration.file(db)) => {
            queries::outline_named(db, declaration.file(db), declaration.signature(db) as u64)
        }
        None => queries::scope_declarations(db, declaration.file(db)),
    }
}

/// A declaration's kind, from its scope's declaration table; `None` once its scope no longer declares it.
pub fn declaration_kind(db: Db<'_>, declaration: Declaration) -> Option<DeclarationKind> {
    let names = declaration_table(db, declaration);
    let found = names.named(declaration_name(db, declaration));
    found.map(|position| names.ordered(position)).find(|entry| entry.declaration == declaration).map(|entry| entry.kind)
}

// ------------------------------------------------------------------------------------------------- language items

/// The language items, R-401; later rows land with their phases.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct LanguageItems {
    /// Every marked `std` declaration with its row's name, in file and source order.
    pub marked: Vec<(&'static str, Declaration)>,
}

impl LanguageItems {
    /// The item of a row: the first `std` declaration its `@lang` mark names.
    pub(crate) fn first(&self, name: &str) -> Option<Declaration> {
        self.marked.iter().find(|(row, _)| *row == name).map(|(_, declaration)| *declaration)
    }

    pub(crate) fn holds(&self, declaration: Declaration) -> bool {
        self.marked.iter().any(|&(_, marked)| marked == declaration)
    }
}

/// The items from the `@lang` marks of `std`'s declarations, syntax alone, so no signature waits on another.
pub(crate) fn language_items_build(db: Db<'_>) -> LanguageItems {
    let mut items = LanguageItems::default();
    for &file in program_files(db).iter().filter(|&&file| file_is_std(db, file)) {
        let declarations: Vec<Declaration> = match queries::file_outline(db, file) {
            Some(outline) => {
                let marked = outline.marked.iter().map(|&index| &outline.entries[index as usize]);
                marked.map(|entry| queries::outline_declaration(db, file, entry)).collect()
            }
            None => queries::scope_declarations(db, file).entries.iter().map(|entry| entry.declaration).collect(),
        };
        for declaration in declarations {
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
    items
}

// ------------------------------------------------------------------------------------------------- syntax helpers

/// A declaration read through its tree: its copy as written, or in core forms, whose positions are still the copy's.
#[derive(Clone, Copy)]
struct View<'syntax> {
    tree: &'syntax SyntaxTree,
    source: &'syntax [u8],
    expanded: Option<&'syntax Expanded>,
    fault: SyntaxFault,
}

impl<'syntax> View<'syntax> {
    fn new(syntax: &'syntax DeclarationSyntax) -> Self {
        Self { tree: &syntax.tree, source: &syntax.source, expanded: None, fault: syntax.fault }
    }

    fn core(expanded: &'syntax Expanded) -> Self {
        Self { expanded: Some(expanded), ..Self::new(&expanded.syntax) }
    }

    /// Where a token stands in the copy, the word of the template's use for one a template wrote, R-272.
    fn place(&self, token: TokenIndex) -> Span {
        match self.expanded {
            Some(expanded) => expanded.place(token),
            None => {
                let range = self.tree.tokens.range(token);
                Span::new(FileId(0), range.start, range.end)
            }
        }
    }

    /// The expansion that wrote the node's first token, 0 for the user: two names are one when their texts and marks
    /// are, R-271.
    fn mark(&self, node: NodeIndex) -> u32 {
        self.expanded.map_or(0, |expanded| expanded.mark(node))
    }

    /// Whether the user wrote the node, its first token and its last, and no template did.
    fn is_written(&self, node: NodeIndex) -> bool {
        self.expanded.is_none_or(|expanded| {
            let ends = [self.tree.main_token(node), self.tree.last_token(node)];
            ends.into_iter().all(|token| expanded.origins[token.0 as usize].expansion == 0)
        })
    }

    /// Whether a form or operator stays as written, for a diagnostic given elsewhere.
    fn is_incomplete(&self) -> bool {
        self.expanded.is_some_and(|expanded| expanded.incomplete)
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
        self.text_at(self.tree.main_token(node))
    }

    fn text_at(&self, token: TokenIndex) -> &'syntax str {
        std::str::from_utf8(self.tree.tokens.text(token, self.source)).unwrap_or_default()
    }

    fn token_bytes(&self, node: NodeIndex) -> &'syntax [u8] {
        self.tree.tokens.text(self.tree.main_token(node), self.source)
    }

    /// A number's text, under its `-` when `negative`.
    fn number_text(&self, number: NodeIndex, negative: bool) -> String {
        format!("{}{}", if negative { "-" } else { "" }, self.token_text(number))
    }

    /// The node's bytes, first token to last.
    fn text(&self, node: NodeIndex) -> &'syntax str {
        let bytes = self.tree.tokens.text_between(self.tree.byte_range(node), self.source);
        std::str::from_utf8(bytes).unwrap_or_default()
    }

    /// The node's whole span in the copy.
    fn span(&self, node: NodeIndex) -> Span {
        self.place(self.tree.main_token(node)).joined(self.place(self.tree.last_token(node)))
    }

    /// The span of the node's main token, where R-143 points an error about it.
    fn token_span(&self, node: NodeIndex) -> Span {
        self.place(self.tree.main_token(node))
    }

    /// The span of the node's last token, a block's closing `}`.
    fn last_token_span(&self, node: NodeIndex) -> Span {
        self.place(self.tree.last_token(node))
    }

    /// The byte where the node starts in the copy.
    fn start(&self, node: NodeIndex) -> u32 {
        self.token_span(node).start
    }

    /// The byte where the first significant token after the node starts, the `.` of a conversion's `.(` after its type.
    fn start_after(&self, node: NodeIndex) -> u32 {
        let tokens = &self.tree.tokens;
        let after = (self.tree.last_token(node).0 + 1..tokens.kinds.len() as u32).map(TokenIndex);
        let next = after.into_iter().find(|&token| !tokens.kind(token).is_trivia());
        next.map_or_else(|| self.span(node).end, |token| self.place(token).start)
    }

    /// The byte where the first significant token after the node that the user wrote starts, past those of a template.
    fn written_start_after(&self, node: NodeIndex) -> Option<u32> {
        let tokens = &self.tree.tokens;
        let is_written =
            |token: TokenIndex| self.expanded.is_none_or(|expanded| expanded.origins[token.0 as usize].expansion == 0);
        let mut after = (self.tree.last_token(node).0 + 1..tokens.count()).map(TokenIndex);
        let next = after.find(|&token| !tokens.kind(token).is_trivia() && is_written(token))?;
        Some(self.place(next).start)
    }

    /// Whether `mut` stands before the node, as in `let mut name`.
    fn follows_mut(&self, node: NodeIndex) -> bool {
        let tokens = &self.tree.tokens;
        let before = (0..self.tree.main_token(node).0).rev().map(|token| tokens.kind(TokenIndex(token)));
        before.into_iter().find(|kind| !kind.is_trivia()) == Some(TokenKind::Mut)
    }

    /// Whether `open` stands after an enum's `enum`.
    fn is_open_enum(&self, node: NodeIndex) -> bool {
        let tokens = &self.tree.tokens;
        let after = (self.tree.main_token(node).0 + 1..tokens.count()).map(TokenIndex);
        let next = after.into_iter().find(|&token| !tokens.kind(token).is_trivia());
        next.is_some_and(|token| tokens.text(token, self.source) == b"open")
    }

    /// The name of `.name`.
    fn enum_name(&self, node: NodeIndex) -> Option<&'syntax str> {
        (self.kind(node) == NodeKind::EnumLiteral).then(|| self.text(node).trim_start_matches('.').trim())
    }

    /// Whether a node is the type of a type, `type`, a name no declaration takes, in parentheses or not.
    fn names_type_of_types(&self, node: NodeIndex) -> bool {
        if self.kind(node) == NodeKind::Paren {
            return self.slot(node, 0).is_some_and(|inner| self.names_type_of_types(inner));
        }
        self.kind(node) == NodeKind::Identifier && self.token_text(node) == lang::TYPE_OF_TYPES
    }

    /// Where an operator node stands among its operands.
    fn fixity(&self, operator: NodeIndex) -> Fixity {
        Fixity::from_word(self.tree.data(operator)[0])
    }

    /// Whether a node of a chain is an operator between two operands.
    fn is_infix(&self, node: NodeIndex) -> bool {
        self.kind(node) == NodeKind::Operator && self.fixity(node) == Fixity::Infix
    }

    /// A parameter or member without the marks before it.
    fn unmarked(&self, node: NodeIndex) -> Option<NodeIndex> {
        if self.kind(node) == NodeKind::Annotated { self.slot(node, 1) } else { Some(node) }
    }

    /// What stands behind a node's tags alone, itself without any; a mark there is a later phase's.
    fn without_tags(&self, node: NodeIndex) -> NodeIndex {
        if self.kind(node) != NodeKind::Annotated {
            return node;
        }
        if self.annotations(node).iter().any(|&annotation| self.kind(annotation) != NodeKind::Tag) {
            harness::not_supported("P5");
        }
        self.unmarked(node).unwrap_or(node)
    }

    /// Whether a tag stands before what the node declares.
    fn is_tagged(&self, node: NodeIndex) -> bool {
        self.kind(node) == NodeKind::Annotated
            && self.annotations(node).iter().any(|&annotation| self.kind(annotation) == NodeKind::Tag)
    }

    /// The marks and tags of an `Annotated` node.
    fn annotations(&self, node: NodeIndex) -> Vec<NodeIndex> {
        self.slot(node, 0).map(|list| self.children(list)).unwrap_or_default()
    }

    /// The value of a tag's copy, `None` for any other declaration's.
    fn tag_value_node(&self) -> Option<NodeIndex> {
        self.slot(SyntaxTree::ROOT, 0).filter(|_| self.kind(SyntaxTree::ROOT) == NodeKind::Tag)
    }

    /// The type a declaration states, after its `:` or before its literal, `const a := T.{ ... };`, so that it is known
    /// without the value.
    fn constant_type_written(&self, declaration: NodeIndex) -> Option<NodeIndex> {
        let of_literal = || {
            let value = self.slot(declaration, 2).filter(|&value| self.kind(value) == NodeKind::Literal)?;
            self.slot(value, 0)
        };
        self.slot(declaration, 1).or_else(of_literal)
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

/// A span in another declaration's signature copy, `read` picking it from the declaration's node, named by that
/// declaration so the result holding it stays position-free, R-381.
fn declaration_span(
    db: Db<'_>,
    declaration: Declaration,
    read: impl FnOnce(&View<'_>, NodeIndex) -> Option<Span>,
) -> Option<Span> {
    let syntax = queries::signature_syntax(db, declaration)?;
    let view = View::new(&syntax);
    let span = read(&view, view.declaration()?)?;
    Some(Span { file: queries::declaration_file_id(declaration), ..span })
}

/// The name another declaration declares; an operator's or a conversion's is its whole name, `u8.(_ + _)`, and a
/// function literal's the `fn` it starts with.
pub(crate) fn declaration_name_span(db: Db<'_>, declaration: Declaration) -> Option<Span> {
    declaration_span(db, declaration, |view, node| {
        if declaration_name(db, declaration) == queries::LITERAL_NAME {
            return Some(view.token_span(node));
        }
        binding_spans(db, view, node, declaration).map(|binding| binding.name)
    })
}

/// Whether a scope pattern brings the declaration by the name it has in the scope, `const .{ twice } := scope
/// "shapes";`, so that one text is the name of both.
pub(crate) fn is_brought_by_name(db: Db<'_>, declaration: Declaration) -> bool {
    let shared = declaration_span(db, declaration, |view, node| {
        let binding = binding_spans(db, view, node, declaration)?;
        (binding.path.last() == Some(&binding.name)).then_some(binding.name)
    });
    shared.is_some()
}

/// The token of a declaration's copy that starts at `start`, `None` where none does.
fn token_span_from(db: Db<'_>, declaration: Declaration, start: u32) -> Option<Span> {
    let syntax = queries::declaration_syntax(db, declaration)?;
    let tokens = &syntax.tree.tokens;
    let mut ranges = (0..tokens.count()).map(|index| tokens.range(TokenIndex(index)));
    let range = ranges.find(|range| range.start == start)?;
    Some(Span::new(FileId(0), start, range.end))
}

/// What a declaration declares, `enum { first; }`, or the name of a function, whose value is its whole body.
pub(crate) fn declared_form_span(db: Db<'_>, declaration: Declaration) -> Option<Span> {
    let value = declaration_span(db, declaration, |view, node| {
        let value = view.slot(node, 2).filter(|&value| view.kind(value) != NodeKind::Function)?;
        Some(view.span(value))
    });
    value.or_else(|| declaration_name_span(db, declaration))
}

/// Where a declaration binds its name and the names of the path it stands for, none for one that is no alias.
struct BindingSpans {
    name: Span,
    path: Vec<Span>,
}

/// The spans of the declaration's own name in its copy, among a scope pattern's names that of its own, R-021.
fn binding_spans(db: Db<'_>, view: &View<'_>, node: NodeIndex, declaration: Declaration) -> Option<BindingSpans> {
    let name = view.slot(node, 0)?;
    let base: Vec<Span> = match view.slot(node, 2).and_then(|value| names::path_names(view, value)) {
        Some(path) => path.iter().map(|name| name.span).collect(),
        None => Vec::new(),
    };
    if !matches!(view.kind(name), NodeKind::Literal | NodeKind::WholePattern) {
        return Some(BindingSpans { name: view.span(name), path: base });
    }
    let bindings = queries::pattern_bindings(view.tree, view.source, name)?;
    let names = declaration_table(db, declaration);
    let binding = bindings.get(names.entry(declaration_name(db, declaration), declaration)?.binding as usize)?;
    let path = base.into_iter().chain(binding.path.iter().map(|&key| view.token_span(key))).collect();
    Some(BindingSpans { name: view.token_span(binding.name), path })
}

/// A mark of a declaration, a member or a parameter: its name as written, `gpu.position` of a scope's, its node, the
/// node of the name and its arguments.
struct Mark<'syntax> {
    name: &'syntax str,
    node: NodeIndex,
    path: Option<NodeIndex>,
    arguments: Vec<NodeIndex>,
}
const _: () = assert!(size_of::<Mark<'_>>() == 56);

/// The marks before the copy's declaration, in source order; a tag is a declaration of its own, `body_summary`'s.
fn marks<'syntax>(view: &View<'syntax>) -> Vec<Mark<'syntax>> {
    marks_before(view, SyntaxTree::ROOT)
}

/// The marks before a declaration or a member, in source order.
fn marks_before<'syntax>(view: &View<'syntax>, item: NodeIndex) -> Vec<Mark<'syntax>> {
    if view.kind(item) != NodeKind::Annotated {
        return Vec::new();
    }
    let Some(annotations) = view.slot(item, 0) else { return Vec::new() };
    let mut found = Vec::new();
    for node in view.children(annotations) {
        if view.kind(node) == NodeKind::Tag {
            continue;
        }
        found.extend(mark_read(view, node));
    }
    found
}

/// The mark at a node of the annotations, `None` for an `@` without a name.
fn mark_read<'syntax>(view: &View<'syntax>, node: NodeIndex) -> Option<Mark<'syntax>> {
    let operand = view.slot(node, 0)?;
    let is_applied = view.kind(operand) == NodeKind::Call;
    let path = if is_applied { view.slot(operand, 0) } else { Some(operand) };
    let argument_list = view.slot(operand, 1).filter(|_| is_applied);
    let arguments = argument_list.map(|list| view.children(list)).unwrap_or_default();
    let name = path.map_or("", |path| match view.kind(path) {
        NodeKind::Identifier => view.token_text(path),
        _ => view.text(path),
    });
    Some(Mark { name, node, path, arguments })
}

// ----------------------------------------------------------------------------------------------------------- bodies

/// The offset of an expression without a trap site.
pub const SITE_NONE: u32 = u32::MAX;

/// A checked expression, its type in `CheckedBody::types` at the same index, beside the type its place wants and its
/// trap site. An expression is the operand of one row, so the rows are a tree; its operands come before it. Lists are
/// ranges of `CheckedBody::arguments`. `Bytes` is the `*u8` to the bytes of a file or a shader, R-105, R-093, which lie
/// in `CheckedBody::text` and need not be text. `Recast` is an enum value's integer or an integer's enum value, the
/// same bits as another type, R-037, or a pointer's `meta.address`, R-327, and `FromC` a value that C wrote, each `b8` it
/// holds checked to be 0 or 1, else a trap of the kind `tag`, R-329.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Expression {
    /// What a diagnostic reported; a body holding one is not lowered.
    Error,
    /// An integer of its type: the index of its bits in `CheckedBody::integers`.
    Integer(u32),
    /// A float of its type: the index of its IEEE 754 bits in `CheckedBody::integers`.
    Float(u32),
    Boolean(bool),
    /// A string literal, `String` or `*u8` by its type: its bytes in `CheckedBody::text`, without the zero after them.
    Text {
        start: u32,
        end: u32,
    },
    Bytes {
        start: u32,
        end: u32,
    },
    /// The value a place holds, by its index in `CheckedBody::places`.
    Read(u32),
    /// `&place` or `&mut place`, which its type says.
    Address(u32),
    /// A struct built from its fields' values: pairs of a field's index and its value, in written order, R-326, then
    /// the fields left to their defaults in declaration order.
    Struct {
        fields: [u32; 2],
    },
    /// A union's variant by its index, with its payload's value when it carries one.
    Variant {
        index: u32,
        payload: Option<u32>,
    },
    Recast(u32),
    FromC(u32),
    /// `meta.values`: a slice over the enum values whose bits, of the type `backing`, are a range of
    /// `CheckedBody::integers`, R-037.
    EnumValues {
        backing: Scalar,
        values: [u32; 2],
    },
    /// A function used as a value, by its index in `CheckedBody::callees`.
    Function(u32),
    /// A literal with captures used as a value: the callee and the address of its environment, R-053.
    Closure {
        callee: u32,
        environment: u32,
    },
    /// A call of the callee at its index in `CheckedBody::callees`.
    Call {
        callee: u32,
        arguments: [u32; 2],
    },
    /// A call through a function value, evaluated before the arguments, R-326.
    CallValue {
        callee: u32,
        arguments: [u32; 2],
    },
    /// A scalar intrinsic over its operands, or over each lane of vectors and matrices, where a scalar beside them
    /// stands for every lane, R-045: `==` over whole values is true when it is of every lane, `!=` when it is of any.
    Intrinsic {
        intrinsic: Intrinsic,
        arguments: [u32; 2],
    },
    /// `meta.element`: the pointer `index`, a `u64`, whole pointees on from `pointer`, R-247.
    Element {
        pointer: u32,
        index: u32,
    },
    /// `meta.storage_bit`: the bit at `index` of the packed storage a pointer reaches, R-277.
    Bit {
        storage: u32,
        index: u32,
    },
    /// `meta.storage_bit_set`, over the arguments of the call.
    BitSet {
        arguments: [u32; 2],
    },
    /// `meta.storage_literal` over a `meta.storage`: its elements in order, R-280.
    Elements {
        elements: [u32; 2],
    },
    /// A vector or matrix from its lanes: scalars and vectors laid out one after another, a matrix's column by column,
    /// R-045.
    Lanes {
        parts: [u32; 2],
    },
    /// An index of any integer type as a `u64` below `count`, trapping `bounds` where it is none, R-045.
    LaneIndex {
        index: u32,
        count: u32,
    },
    /// `*` between two matrices or a matrix and a vector, R-045.
    Product {
        left: u32,
        right: u32,
    },
    /// `meta.dangling`: an aligned pointer nothing reads through, R-277.
    Dangling,
    /// `meta.zero`: the value whose bytes are all zero, R-117.
    Zero,
    /// A `meta.storage` of as many copies of a value, evaluated once, as the integer at `count` says, R-280.
    Fill {
        value: u32,
        count: u32,
    },
    /// `meta.trap`: its kind and its message in `CheckedBody::text`, R-121.
    Trap {
        kind: TrapKind,
        start: u32,
        end: u32,
    },
    /// A `switch`: its arms, a range of `CheckedBody::arms`, the first whose pattern matches taken.
    Switch {
        scrutinee: u32,
        arms: [u32; 2],
    },
    /// A `loop` over a block, by its target in `CheckedBody::targets`.
    Loop {
        block: u32,
        target: u32,
    },
    /// A block by its index in `CheckedBody::blocks`, with its target when it has a label, R-284.
    Block {
        block: u32,
        target: Option<u32>,
    },
}

/// Storage an expression names, its type in `CheckedBody::place_types` at the same index, R-113. Rows sharing one
/// place's index evaluate its operands once, at the first of them, so a compound assignment is an `Assign` whose
/// value reads the place it writes, R-116.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// A parameter or `let`, by its index in `CheckedBody::locals`.
    Local(u32),
    /// What the pointer an expression gives points to.
    Pointee(u32),
    /// A struct place's field by its index.
    Field { place: u32, index: u32 },
    /// A vector's lane or a matrix's column, by the `u64` an expression below their count gives, R-045.
    Lane { place: u32, index: u32 },
    /// The lanes a swizzle names, as many as its type has, R-045.
    Swizzle { place: u32, lanes: [u8; 4] },
    /// The value of an expression that names no storage, held for as long as the place is used.
    Value(u32),
    /// A typed integer constant's bytes in read-only memory, whose address lasts for the whole run, R-113: the index
    /// of its bits in `CheckedBody::integers`, its type the place's.
    Constant(u32),
    /// A constant whose value its own body gives, `SignatureKind::Constant`, by its index in `CheckedBody::callees`:
    /// read-only memory that lasts for the whole run, R-113. A `Read` or `Address` of it or of a part of it has the
    /// byte of its name as its site.
    Named(u32),
}

/// A checked statement; one that names an expression alone evaluates it and drops its value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Statement {
    Let {
        local: u32,
        value: u32,
    },
    Expression(u32),
    /// `place = value`, the place's operands evaluated before the value, R-326.
    Assign {
        place: u32,
        value: u32,
    },
    /// `return`, with its value's expression when it has one.
    Return(Option<u32>),
    /// `break` out of a target, with the value a labelled block takes, R-284.
    Break {
        target: u32,
        value: Option<u32>,
    },
    /// `continue` at a loop's next iteration.
    Continue {
        target: u32,
    },
    /// `defer`: a block that runs where the enclosing one exits, on every path but a trap, last in, first out, R-056.
    Defer {
        block: u32,
        when: DeferWhen,
    },
}

/// The exits a deferred block runs at, R-056.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DeferWhen {
    Always,
    /// `defer(.error)`: a `return` of a value whose `is_failure` is `true`.
    Error,
    /// `defer(.success)`: every other exit.
    Success,
}

/// Whether a returned value is a failure, for `defer(.error)` and `defer(.success)`: the expression `value`, a `b8`,
/// once the local holds the value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Failure {
    pub local: u32,
    pub value: u32,
}

/// A block: its statements, a range of `CheckedBody::statements` after the ranges of the blocks inside it, and the
/// expression whose value it has when it is used as one, evaluated last.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Block {
    pub statements: [u32; 2],
    pub value: Option<u32>,
}

/// What a value is matched against, R-212. The type of the value is `CheckedBody::pattern_types`'. A `Whole` is a
/// `name @ pattern`: a `Bind` or a `Point`, and the pattern, both of the same value.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pattern {
    /// `_`.
    Any,
    /// A name for the value, a local.
    Bind(u32),
    /// A name for the value behind a pointer the pattern looked through, a local that points to it.
    Point(u32),
    /// An integer of the scrutinee's type, by its bits' index in `CheckedBody::integers`.
    Integer(u32),
    Boolean(bool),
    /// A variant of the scrutinee's union by its index, whatever its payload, or a payload the pattern matches.
    Variant {
        index: u32,
        payload: Option<u32>,
    },
    /// A tuple's parts, each by the pattern at its place in this list.
    Parts([u32; 2]),
    /// A pointer, by a pattern of what it points to.
    Pointee(u32),
    Whole {
        name: u32,
        pattern: u32,
    },
}

/// A `case`: its patterns, a range of `CheckedBody::patterns`, all of which bind the same locals, its guard, a range of
/// `CheckedBody::guards`, empty without one, and its block. The first pattern that matches gives the locals their
/// values, and the guard is asked once.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Arm {
    pub patterns: [u32; 2],
    pub guards: [u32; 2],
    pub block: u32,
}

/// An entry of a guard, R-276: the arm is taken when each holds, evaluated in order after its patterns match, and the
/// arms after it are tried once one does not.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Guard {
    /// A `b8`.
    Condition(u32),
    /// `let pattern := value`.
    Let { value: u32, pattern: u32 },
}

/// What a `break` or `continue` leaves or repeats.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Block,
    /// A loop, with the bound of its `limit iterations`, evaluated once before the first iteration, R-067.
    Loop {
        limit: Option<u32>,
    },
}

/// A parameter or `let`: its type, whether `let mut` declares it, R-047, whether a pointer to it is taken, so it keeps
/// storage of its own, and whether a template's quote declares it, so the temporaries of its value last as long as the
/// block it stands in, R-185: the quote is within one statement of its user.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Local {
    pub local_type: Type,
    pub mutable: bool,
    pub addressed: bool,
    pub keeps_temporaries: bool,
}

impl Local {
    pub fn new(local_type: Type, mutable: bool) -> Self {
        Self { local_type, mutable, addressed: false, keeps_temporaries: false }
    }
}

const _: () = assert!(size_of::<Expression>() == 16);
const _: () = assert!(size_of::<Place>() == 12);
const _: () = assert!(size_of::<Statement>() == 12);
const _: () = assert!(size_of::<Block>() == 16);
const _: () = assert!(size_of::<Pattern>() == 12);
const _: () = assert!(size_of::<Arm>() == 20);
const _: () = assert!(size_of::<Guard>() == 12);
const _: () = assert!(size_of::<Target>() == 8);
const _: () = assert!(size_of::<Local>() == 8);

/// A function's checked body, position-free: its expressions and places with their types, its blocks, its locals,
/// parameters first, the functions it names and the literals' bits and bytes, and its diagnostics, positioned in its
/// copy as its trap sites are. It calls none of `shader_entries`, whose SPIR-V it takes, R-093, and reads what they
/// reach. In one that names `context`, R-200, `context_local` holds the pointer to it from the function's start.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct CheckedBody {
    pub expressions: Vec<Expression>,
    pub types: Vec<Type>,
    /// The type each expression's place wants, its own where nothing converts it: a pointer read as its pointee or
    /// passed as a reading one, R-283, or an integer widened, R-031.
    pub converted: Vec<Type>,
    /// Where a trap of each expression's own check is reported, R-121: the byte in the copy of an operator's token, a
    /// conversion's `.(` or a call's first byte; `SITE_NONE` for an expression that checks nothing.
    pub sites: Vec<u32>,
    pub places: Vec<Place>,
    pub place_types: Vec<Type>,
    pub arguments: Vec<u32>,
    pub statements: Vec<Statement>,
    /// The function's own block is the last.
    pub blocks: Vec<Block>,
    /// Asked at each `return` where a deferred block runs by its answer.
    pub failure: Option<Failure>,
    pub arms: Vec<Arm>,
    /// The patterns inside one lie before it.
    pub patterns: Vec<Pattern>,
    /// The type each pattern matches, at its index.
    pub pattern_types: Vec<Type>,
    pub guards: Vec<Guard>,
    pub targets: Vec<Target>,
    pub locals: Vec<Local>,
    pub context_local: Option<u32>,
    pub callees: Vec<Instance>,
    pub shader_entries: Vec<Instance>,
    /// The bodies of the constants that the lists standing for a slice are, R-280, each a callee of this body.
    pub list_constants: Vec<Arc<CheckedBody>>,
    pub integers: Vec<u128>,
    pub text: Vec<u8>,
    pub diagnostics: Vec<Diagnostic>,
    /// The phase of the first value the body cannot check yet, each such value an `Expression::Error`, so the body
    /// never lowers: the driver refuses a program without an error with it, `Database::phase_awaited`.
    pub waits_for: Option<&'static str>,
    /// Whether the check of the body or of its signature met itself, `scopes::instance_cycle_diagnostic`.
    pub is_cyclic: bool,
    pub refused_entry: Option<EntryRefusal>,
}

impl CheckedBody {
    /// The argument list of a call or intrinsic.
    pub fn list(&self, range: [u32; 2]) -> &[u32] {
        self.arguments.get(range[0] as usize..range[1] as usize).unwrap_or_default()
    }

    /// The local, constant or value a place is a part of, or the pointee it is a part of.
    pub(crate) fn place_root(&self, mut place: u32) -> Place {
        loop {
            let root = self.places[place as usize];
            let (Place::Field { place: object, .. }
            | Place::Lane { place: object, .. }
            | Place::Swizzle { place: object, .. }) = root
            else {
                return root;
            };
            place = object;
        }
    }

    /// What a value that a pattern matches is told by itself, its bits, its truth or its variant's index; `None` for a
    /// pattern that takes every value or tells them by their parts.
    pub fn pattern_value(&self, pattern: Pattern) -> Option<u128> {
        match pattern {
            Pattern::Any | Pattern::Bind(_) | Pattern::Point(_) | Pattern::Parts(_) | Pattern::Pointee(_) => None,
            Pattern::Integer(index) => Some(self.integers[index as usize]),
            Pattern::Boolean(value) => Some(u128::from(value)),
            Pattern::Variant { index, .. } => Some(u128::from(index)),
            Pattern::Whole { pattern, .. } => self.pattern_value(self.patterns[pattern as usize]),
        }
    }

    /// The bytes of the values an `Expression::EnumValues` lists, one after the other, little endian.
    pub fn enum_values_bytes(&self, backing: Scalar, values: [u32; 2]) -> Vec<u8> {
        let width = backing.bytes() as usize;
        let bits = &self.integers[values[0] as usize..values[1] as usize];
        bits.iter().flat_map(|bits| bits.to_le_bytes().into_iter().take(width)).collect()
    }

    /// The body of a function whose body did not parse or is missing, which never counts as clean.
    pub(crate) fn refused(diagnostics: Vec<Diagnostic>) -> Self {
        Self {
            expressions: vec![Expression::Error],
            types: vec![Type::ERROR],
            converted: vec![Type::ERROR],
            sites: vec![SITE_NONE],
            diagnostics,
            ..Self::default()
        }
    }

    /// The type of the value a constant's body ends in; the error type for one that was refused.
    fn result(&self) -> Type {
        let value = self.blocks.last().and_then(|block| block.value);
        value.map_or(Type::ERROR, |value| self.types[value as usize])
    }

    /// Gives the rows from an expression and a list's constant on the site `site`, in place of theirs in another copy.
    fn sites_replace(&mut self, first_expression: usize, first_list_constant: usize, site: u32) {
        for own_site in &mut self.sites[first_expression..] {
            if *own_site != SITE_NONE {
                *own_site = site;
            }
        }
        for constant_body in &mut self.list_constants[first_list_constant..] {
            Arc::make_mut(constant_body).sites_replace(0, 0, site);
        }
    }

    /// Whether every expression checked and has a type, so the body lowers.
    pub fn is_clean(&self) -> bool {
        self.diagnostics.is_empty() && !self.types.contains(&Type::ERROR)
    }

    /// The first row without a type, for the internal error of a body that is not clean and reports nothing.
    pub(crate) fn row_in_error(&self) -> String {
        let row = self.types.iter().position(|written| written.is_error()).unwrap_or_default();
        format!("row {row}, {:?}, at its byte {}, has no type", self.expressions[row], self.sites[row])
    }
}

/// The checker of one body. Its `uses` are the calls and operators that wait for the type of their place, R-282; those
/// of one function whose arguments hold an error have their type known and are chosen over by none. `operators_attached`
/// holds what the last uses found attached beside `language/core`, `scope_attached` whether the file and what it
/// imports attach anything else, asked of the first operator, and `function_block` the block whose operator uses may
/// apply their own shape to itself, R-270. `sees_context` is set for the body of a function, R-200.
struct BodyChecker<'checker> {
    db: Db<'checker>,
    /// The function or constant whose body is being checked.
    holder: Instance,
    /// Where the names of the block being checked are looked up past its locals.
    scope: Scope,
    /// The body's constants and function literals, when it declares any.
    constants: Option<&'checker BodyConstants>,
    /// The declaration in core forms, so no form of a template and no lazy operator reaches the checker.
    view: View<'checker>,
    /// The view's operator chains as trees, R-269.
    folded: &'checker FoldedChains,
    body: CheckedBody,
    /// The names in scope, innermost last, with their locals.
    names: Vec<names::Bound<'checker>>,
    /// The operands of the templates expanded so far, which their names in the quotes stand for.
    operands: Vec<names::HeldOperand>,
    /// How many of `names` belong to the body around a list's constant, in which they have no value, R-280.
    enclosing_names: usize,
    /// The reads of those names.
    enclosing_reads: Vec<Span>,
    /// Where the names of the block being checked start in `names`; the parameters are the function's own block's.
    block_names: usize,
    inner_blocks_open: u32,
    /// What each capture block around the statement being checked hides of `names`, innermost last, R-066.
    hidden_names: Vec<captures::HiddenNames>,
    result: Type,
    /// Whether this is a constant's value, which no function is around to return from.
    in_constant: bool,
    sees_context: bool,
    /// Where the paths out of each block, `switch` and `loop` around the statement being checked meet, innermost last.
    joins: Vec<control::Join>,
    /// The loops and labelled blocks around the statement being checked, innermost last.
    open_targets: Vec<control::OpenTarget>,
    /// Inside a deferred statement, how many targets were open before it, which no jump in it leaves, R-056.
    deferred_from: Option<usize>,
    /// The conversions this body asked for.
    conversions: union_conversions::UnionConversions,
    /// What the patterns met so far match, by their types' indices.
    matched: BTreeMap<u32, patterns::Matched>,
    /// The working arrays of the coverage check.
    coverage: coverage::Coverage,
    /// The values of operators over untyped operands alone, R-261, each with the tree it folded.
    untyped: Vec<folding::FoldedOperator>,
    open_values: open_values::OpenValues,
    ranges: RangeVariables,
    integer_default: Type,
    uses: Vec<uses::Use>,
    calls_mistaken: BTreeSet<u32>,
    /// Whether a statement or an expression of `noreturn` ended the path being checked, R-060: nothing after it runs.
    /// A call in error that may have been one ends it too, so a missing `return` is no second mistake.
    path_ended: bool,
    /// The checked expressions no row uses: an operand before them never returns, or a constant's place stands for the
    /// value its name gave.
    unreached: Vec<u32>,
    /// The receivers whose call writes them, by node, so that one checked again is reached to be written at once.
    receivers_written: BTreeSet<NodeIndex>,
    operators_attached: operator_uses::OwnersAsked,
    scope_attached: Option<bool>,
    function_block: Option<NodeIndex>,
    /// The rows beside those the syntax asks for: a field's default, what a literal kept of a part it dropped, a receiver
    /// reached a second time, and one statement less for a `let` of the core tree that only names a place.
    rows_extra: control::RowCount,
    seen: Seen<'checker>,
    /// The compile time parameters of the instance being checked and its arguments, R-051.
    parameters: Vec<CompileTimeParameter>,
    arguments: Vec<Type>,
    /// Each callee's index in `CheckedBody::callees`, by its instance's index.
    callee_indices: BTreeMap<u32, u32>,
    /// Each `Place::Named` and the byte of the name that reads it, in the places' order.
    named_sites: Vec<(u32, u32)>,
    /// The field's default being checked, none in a function's body.
    default_open: Option<&'checker literals::OpenDefault<'checker>>,
    /// The first cycle of defaults that checking it met, R-198.
    default_needs: Option<Vec<literals::DefaultNeed>>,
}

/// The constants and function literals a function's body declares. The core tree has other nodes than
/// the copy the summary is of, so what is in both is found by the byte it starts at in the copy.
struct BodyConstants {
    function: Declaration,
    summary: Arc<BodySummary>,
    /// Where each of `BodySummary::blocks` starts, ascending.
    block_starts: Vec<u32>,
}

impl BodyConstants {
    /// `summary`, the constants the copy `syntax` declares, when some stand within `node`, the body or value of its
    /// core tree.
    fn within(
        view: View<'_>,
        node: NodeIndex,
        declaration: Declaration,
        syntax: &DeclarationSyntax,
        summary: impl FnOnce() -> Option<Arc<BodySummary>>,
    ) -> Option<Self> {
        let summary = queries::body_declares(view.tree, node).then(summary).flatten()?;
        let written = View::new(syntax);
        let block_starts = summary.blocks.iter().map(|declaring| written.start(declaring.node)).collect();
        Some(Self { function: declaration, summary, block_starts })
    }
}

/// The body of a declared type: no rows, and the errors of its layout, a cycle's, R-198, or its size's, R-330, of its
/// fields' defaults, R-049, and of the instances its members hold without end, R-311.
fn type_body_build(db: Db<'_>, instance: Instance) -> CheckedBody {
    let declaration = instance.declaration(db);
    // A count in a type may need too much where the type's layout does not, an enum's or that of a pointer.
    let growing = || depth::growing_type_diagnostic(db, declaration, HeldBy::Value).map(|growing| vec![growing]);
    if queries::needs_too_long(db, declaration) {
        return CheckedBody::refused(growing().unwrap_or_else(|| scopes::needs_diagnostics(db, declaration)));
    }
    // What it holds stands on a cycle that no need foresees, `instance_cycle_diagnostic`, and has the error.
    if queries::declaration_layout(db, instance).kind == LayoutKind::Cyclic {
        return CheckedBody::refused(growing().unwrap_or_default());
    }
    if let Some(deep) = layout::deep_type_held(db, instance) {
        return CheckedBody::refused(depth::deep_type_diagnostic(db, declaration, deep).into_iter().collect());
    }
    if layout::declaration_passes_size_max(db, instance) {
        return CheckedBody::refused(
            too_large(db, declaration, declaration_name(db, declaration)).into_iter().collect(),
        );
    }
    let mut found = literals::defaults_check(db, declaration);
    found.diagnostics.extend(c_interop::c_sizes_check(db, declaration));
    found.diagnostics.extend(depth::growing_type_diagnostic(db, declaration, HeldBy::ValueOrPointer));
    found
}

/// A constant that no node of its holder's copy stands for alone. Its body is positioned in that copy.
#[derive(Clone, Copy)]
enum HeldConstant {
    /// Of a list, `.{ 1, 2 }`.
    List,
    /// Of an entry of a `requires`.
    Entry,
    ScopeArgument,
    TypeInfo,
    Tagged,
}

/// Which held constant a declaration is, by its name; `None` for a declaration that a node stands for.
fn held_constant_find(db: Db<'_>, declaration: Declaration) -> Option<HeldConstant> {
    declaration.owner(db)?;
    match declaration_name(db, declaration) {
        slices::LIST_CONSTANT_NAME => Some(HeldConstant::List),
        clauses::ENTRY_NAME => Some(HeldConstant::Entry),
        scope_parameters::ARGUMENT_NAME => Some(HeldConstant::ScopeArgument),
        meta::TYPE_INFO_NAME => Some(HeldConstant::TypeInfo),
        meta::TAGGED_NAME => Some(HeldConstant::Tagged),
        _ => None,
    }
}

pub(crate) fn is_held_constant(db: Db<'_>, declaration: Declaration) -> bool {
    held_constant_find(db, declaration).is_some()
}

pub(crate) fn is_clause_entry(db: Db<'_>, declaration: Declaration) -> bool {
    matches!(held_constant_find(db, declaration), Some(HeldConstant::Entry))
}

/// Whether a value refers to a constant by its stable symbol and never holds a copy of it: one the compiler writes,
/// R-225, R-175, and a tag's, which descriptions and sets point to. Types that point to each other have descriptions that
/// do, and a tag may describe the type it stands before.
pub(crate) fn is_named_constant(db: Db<'_>, declaration: Declaration) -> bool {
    is_written_constant(db, declaration) || declaration_name(db, declaration).starts_with(TAG_NAME_START)
}

/// Whether a declaration is a constant whose value the compiler writes: one that describes a type, R-225, or holds the
/// declarations with a tag, R-175.
pub(crate) fn is_written_constant(db: Db<'_>, declaration: Declaration) -> bool {
    matches!(held_constant_find(db, declaration), Some(HeldConstant::TypeInfo | HeldConstant::Tagged))
}

/// Whether a declaration is the constant that holds the declarations with a tag, R-175.
pub(crate) fn is_tagged_set(db: Db<'_>, declaration: Declaration) -> bool {
    matches!(held_constant_find(db, declaration), Some(HeldConstant::Tagged))
}

/// The value of a constant that no body gives, `Err` where there is none: what an import gives a parameter of a scope
/// line, R-229, the description of a type, R-225, or the declarations with a tag, R-175. `None` for any other.
pub(crate) fn given_value(db: Db<'_>, instance: Instance) -> Option<Result<Value, ()>> {
    let declaration = instance.declaration(db);
    match held_constant_find(db, declaration) {
        Some(HeldConstant::TypeInfo) => Some(meta::type_info_value(db, instance.arguments(db)[0]).ok_or(())),
        Some(HeldConstant::Tagged) => Some(meta::tagged_value(db, instance.arguments(db)[0]).ok_or(())),
        Some(HeldConstant::List | HeldConstant::Entry | HeldConstant::ScopeArgument) => None,
        None => argument_given(db, declaration).map(|given| Ok(given.clone())),
    }
}

/// Whether a declaration is what an import gives a parameter of a scope line.
fn is_import_argument(db: Db<'_>, declaration: Declaration) -> bool {
    matches!(held_constant_find(db, declaration), Some(HeldConstant::ScopeArgument))
}

/// Whether a declaration is a constant whose value a body gives, a held one among them.
pub(crate) fn is_constant(db: Db<'_>, declaration: Declaration) -> bool {
    if is_held_constant(db, declaration) {
        return true;
    }
    let signature = queries::declaration_signature(db, declaration);
    signature.constant().is_some() || is_context(&signature)
}

/// Whether a declaration has one body, a function's without compile time parameters or a constant's.
pub(crate) fn declares_body(db: Db<'_>, declaration: Declaration) -> bool {
    let signature = queries::declaration_signature(db, declaration);
    signature.constant().is_some() || signature.function().is_some() && signature.parameters.is_empty()
}

/// The type of a constant whose value a body gives, `None` for any other declaration.
pub(crate) fn constant_type(db: Db<'_>, constant: Instance) -> Option<Type> {
    let declaration = constant.declaration(db);
    match held_constant_find(db, declaration) {
        Some(HeldConstant::List) => Some(queries::body_check(db, constant).result()),
        Some(HeldConstant::Entry) => Some(Type::scalar(Scalar::B8)),
        Some(HeldConstant::ScopeArgument) => scope_parameters::argument_type_of(db, declaration),
        Some(HeldConstant::TypeInfo) => Some(Type::named(db, declaration.owner(db)?)),
        Some(HeldConstant::Tagged) => meta::tagged_type(db, constant.arguments(db)[0]),
        None => {
            let signature = queries::declaration_signature(db, declaration);
            signature.constant().or_else(|| is_context(&signature).then(|| Type::named(db, declaration)))
        }
    }
}

/// The error of a function whose stack slots pass `layout::FRAME_BYTES_MAX`, R-330, at its name in its copy.
pub(crate) fn frame_diagnostic(db: Db<'_>, declaration: Declaration, frame_bytes: u64) -> Option<Diagnostic> {
    let span = declaration_name_span(db, declaration)?;
    Some(Diagnostic::frame_too_large(span, declaration_name(db, declaration), frame_bytes))
}

/// The error of a function whose deferred blocks lower to more than `layout::DEFER_ROWS_MAX` rows, R-056, at its name in
/// its copy.
pub(crate) fn defer_diagnostic(db: Db<'_>, declaration: Declaration) -> Option<Diagnostic> {
    Some(Diagnostic::defers_too_many(declaration_name_span(db, declaration)?, declaration_name(db, declaration)))
}

/// The error of a type past the largest size, at the name of the declaration that first holds it.
fn too_large(db: Db<'_>, declaration: Declaration, written: &str) -> Option<Diagnostic> {
    Some(Diagnostic::type_too_large(declaration_name_span(db, declaration)?, written, queries::target(db)))
}

/// `body_check`'s body: an instance's function body, when it has one, a declared type's layout, or the cycle a constant
/// or an alias is on, R-198. A generic function without its arguments has no body of its own: each instance is checked.
pub(crate) fn body_build(db: Db<'_>, instance: Instance) -> CheckedBody {
    let declaration = instance.declaration(db);
    match held_constant_find(db, declaration) {
        Some(HeldConstant::List) => return slices::list_constant_body(db, instance),
        Some(HeldConstant::Entry) => return clauses::entry_body(db, instance, Seen::NOTHING),
        Some(HeldConstant::ScopeArgument) => return scope_parameters::argument_body(db, instance, Seen::NOTHING),
        Some(HeldConstant::TypeInfo | HeldConstant::Tagged) => return scope_parameters::described_body(db, instance),
        None => {}
    }
    let signature = queries::declaration_signature(db, declaration);
    body_read(db, instance, &signature, Seen::NOTHING)
}

/// The checker over an instance of a declaration for what `seen` records of it, its results dropped but for the phase
/// the body waits for: the signature's spans are the body's too, since a signature copy lacks only the body at its end.
/// The body is read over the signature just read.
pub(crate) fn instance_read(db: Db<'_>, instance: Instance, seen: Seen<'_>) -> Option<&'static str> {
    let declaration = instance.declaration(db);
    let signature = signatures::signature_read(db, declaration, seen);
    queries::code_macro_refuse(queries::template(db, declaration).as_deref());
    if clauses::is_scope_clause(db, declaration) {
        clauses::scope_clause_read(db, &signature, seen);
    }
    body_read(db, instance, &signature, seen).waits_for
}

/// The mistakes a declaration of an outlined file has beside its signature's: a constant's, an alias's or a type's own,
/// and none for a function, whose body is checked where the program reaches it. No `body_check`, which counts those.
pub(crate) fn constant_or_type_diagnostics(
    db: Db<'_>,
    declaration: Declaration,
    signature: &Signature,
) -> Vec<Diagnostic> {
    // Each default of the context's start is a struct's own, whose check has its errors.
    if is_context(signature) && is_laid_out(db, declaration) {
        return Vec::new();
    }
    let instance = Instance::of(db, declaration);
    let Some(checked) = constant_or_type_check(db, instance, signature) else { return Vec::new() };
    let mut diagnostics = checked.diagnostics;
    if checked.is_cyclic {
        diagnostics.extend(instance_cycle_diagnostic(db, instance));
    }
    diagnostics
}

/// Whether the bytes of a declared type have an end and fit the machine.
fn is_laid_out(db: Db<'_>, declaration: Declaration) -> bool {
    let layout = layout::type_layout(db, Type::named(db, declaration));
    !matches!(layout.kind, LayoutKind::Cyclic | LayoutKind::TooLarge)
}

/// The check of a declared type, of any other or a constant or an alias that needs too much, itself among it, R-198, or
/// of any declaration whose signature needs itself; `None` for any other declaration.
fn constant_or_type_check(db: Db<'_>, instance: Instance, signature: &Signature) -> Option<CheckedBody> {
    let declaration = instance.declaration(db);
    if matches!(
        signature.kind,
        SignatureKind::Struct(_)
            | SignatureKind::Union(_)
            | SignatureKind::Enum(_)
            | SignatureKind::CUnion(_)
            | SignatureKind::Distinct { .. }
    ) {
        return Some(match is_context(signature) && is_laid_out(db, declaration) {
            true => context_start_body(db, instance),
            false => type_body_build(db, instance),
        });
    }
    let is_computed = signature.function().is_none()
        && matches!(
            declaration_kind(db, declaration),
            Some(DeclarationKind::Alias | DeclarationKind::Constant | DeclarationKind::Type)
        );
    if is_computed && queries::needs_too_long(db, declaration) {
        let diagnostics = scopes::needs_diagnostics(db, declaration);
        // One that only reads a constant on a cycle has no value either, and its body says nothing of it.
        return Some(match diagnostics.is_empty() {
            true => CheckedBody { types: vec![Type::ERROR], ..CheckedBody::default() },
            false => CheckedBody::refused(diagnostics),
        });
    }
    let has_type_in_error =
        |function: &FunctionSignature| function.parameters.iter().chain([&function.result]).any(|held| held.is_error());
    if signature.function().is_some_and(has_type_in_error) && queries::needs_too_long(db, declaration) {
        let diagnostics = scopes::needs_diagnostics(db, declaration);
        if !diagnostics.is_empty() {
            return Some(CheckedBody::refused(diagnostics));
        }
    }
    // Who asks for the check of a body has the cycle reported, `Database::body_diagnostics`.
    signature.is_cyclic.then(|| CheckedBody { is_cyclic: true, ..CheckedBody::refused(Vec::new()) })
}

fn body_read<'read>(db: Db<'read>, instance: Instance, signature: &Signature, seen: Seen<'read>) -> CheckedBody {
    if let Some(checked) = constant_or_type_check(db, instance, signature) {
        return checked;
    }
    let declaration = instance.declaration(db);
    if function_values::is_adapter_instance(db, instance) {
        return function_values::adapter_body_build(db, instance);
    }
    if signature.parameters.len() != instance.arguments(db).len() {
        return CheckedBody::default();
    }
    if matches!(signature.kind, SignatureKind::Constant(_)) {
        if seen.is_recording() {
            return constant_body_build(db, declaration, seen);
        }
        return CheckedBody::clone(&queries::constant_body(db, declaration));
    }
    // A constant in error has no type and so no body; the entries it takes are read by the program all the same.
    if signature.kind == SignatureKind::Error && declaration_kind(db, declaration) == Some(DeclarationKind::Constant) {
        return CheckedBody { shader_entries: scopes::spirv_entries_taken(db, declaration), ..CheckedBody::default() };
    }
    let Some(function) = generics::instance_function(db, instance) else { return CheckedBody::default() };
    if function.implementation != Implementation::Body {
        return CheckedBody::default();
    }
    let (Some(syntax), Some(expansion)) =
        (queries::declaration_syntax(db, declaration), queries::expansion(db, declaration))
    else {
        return CheckedBody::refused(Vec::new());
    };
    if seen.is_recording() {
        names::macros_seen(db, declaration, &expansion, &View::new(&syntax), seen);
    }
    let constants = || Some(queries::body_summary(db, declaration));
    let checked = CheckedFunction {
        instance,
        parameters: &signature.parameters,
        type_arguments: &signature.type_arguments,
        signature: &function,
    };
    body_copy_read(db, checked, &syntax, &expansion, constants, seen)
}

/// The checker over a copy of the function's declaration, which the database need not hold, for what `seen` records of
/// its body, and the phase the body waits for. The signature is the copy's too, since the bracket being written can hide
/// the held one's. `constants` are those the copy's body declares.
pub(crate) fn declaration_copy_read(
    db: Db<'_>,
    declaration: Declaration,
    syntax: &DeclarationSyntax,
    constants: Option<Arc<BodySummary>>,
    seen: Seen<'_>,
) -> Option<&'static str> {
    // A template or a macro has no body of its own to check.
    if queries::is_template(db, declaration) || queries::is_macro(db, declaration) {
        return None;
    }
    let signature = signatures::signature_copy_read(db, declaration, syntax, Seen::NOTHING);
    let function = signature.function()?;
    if !signature.parameters.is_empty() {
        // Each instance of a generic function is checked, and a copy has none.
        return None;
    }
    let expansion = expand::copy_expansion_build(db, declaration.file(db), syntax);
    let instance = Instance::of(db, declaration);
    let checked = CheckedFunction { instance, parameters: &[], type_arguments: &[], signature: function };
    body_copy_read(db, checked, syntax, &expansion, || constants, seen).waits_for
}

/// The function whose body is checked: its instance, the compile time parameters it declares, those a call gives as an
/// argument among them, and its signature with the instance's arguments in their place.
#[derive(Clone, Copy)]
struct CheckedFunction<'checked> {
    instance: Instance,
    parameters: &'checked [CompileTimeParameter],
    type_arguments: &'checked [TypeArgument],
    signature: &'checked FunctionSignature,
}

/// A body as its checker leaves it, with the types that the uses of the variables in it give their ranges, R-261.
type BodyRead = (CheckedBody, RangeVariables);

/// Checks the body of the copy `syntax` in core forms; `constants` gives those the copy's body declares.
fn body_copy_read<'read>(
    db: Db<'read>,
    checked: CheckedFunction<'_>,
    syntax: &DeclarationSyntax,
    expansion: &Expansion,
    constants: impl FnOnce() -> Option<Arc<BodySummary>>,
    seen: Seen<'read>,
) -> CheckedBody {
    let CheckedFunction { instance, signature: function, .. } = checked;
    let declaration = instance.declaration(db);
    let expanded = expand::copy_expanded_build(db, declaration.file(db), syntax, expansion);
    if expanded.is_cut {
        return CheckedBody::refused(expanded.diagnostics);
    }
    let view = View::core(&expanded);
    let Some(literal) = view.declaration().and_then(|node| view.slot(node, 2)) else {
        return CheckedBody::refused(Vec::new());
    };
    let Some(block) = view.slot(literal, 5) else { return CheckedBody::refused(Vec::new()) };
    // A body of one expression is R-219's literal.
    if view.kind(block) != NodeKind::Block {
        harness::not_supported("P6");
    }
    let constants = BodyConstants::within(view, block, declaration, syntax, constants);
    // Its diagnostics are the copy's, which `Database::file_fold_diagnostics` gives, or a template's.
    let folded = precedence::copy_chains_fold(db, &expanded.syntax);
    let scope = Scope::around(db, declaration);
    let body = range_types_settle(expanded.has_variables(), seen, |ranges, seen| {
        let mut checker = BodyChecker::new(db, instance, scope, view, &folded, function.result, seen);
        checker.ranges = ranges;
        checker.sees_context = true;
        checker.constants = constants.as_ref();
        checker.body.diagnostics.clone_from(&expanded.diagnostics);
        function_body_check(checker, checked, literal, syntax)
    });
    sizes_checked(db, instance, Some(function.result), body)
}

/// Checks the body of the function `literal` with its parameters as its first locals.
fn function_body_check(
    mut checker: BodyChecker<'_>,
    checked: CheckedFunction<'_>,
    literal: NodeIndex,
    syntax: &DeclarationSyntax,
) -> BodyRead {
    let CheckedFunction { instance, parameters, type_arguments, signature: function } = checked;
    let db = checker.db;
    checker.parameters = parameters.to_vec();
    checker.arguments.clone_from(instance.arguments(db));
    let mut parameter_nodes = checker.view.slot(literal, 1).map(|list| checker.view.children(list)).unwrap_or_default();
    // A `T: type` is no value of the body, so what is left stands beside the run time parameters.
    for argument in type_arguments.iter().rev() {
        parameter_nodes.remove(argument.position as usize);
    }
    if let Some(environment) = generics::environment_parameter(db, instance) {
        checker.captures_bind(literal, environment);
    }
    for (index, parameter_type) in function.parameters.iter().enumerate() {
        let local = checker.body.locals.len() as u32;
        checker.body.locals.push(Local::new(*parameter_type, false));
        let parameter = parameter_nodes.get(index).and_then(|&parameter| checker.view.unmarked(parameter));
        let written = parameter.and_then(|parameter| checker.view.slot(parameter, 0));
        // The name of `$step: fn(...)` stands after its `$`.
        let name = match written {
            Some(marked) if checker.view.kind(marked) == NodeKind::CompileTime => checker.view.slot(marked, 0),
            _ => written,
        };
        if let Some(name) = name {
            checker.name_bind(name, Binding::Local(local));
        }
    }
    let block = checker.view.slot(literal, 5).expect("the caller read the function's block");
    checker.function_block_check(block, syntax);
    if cfg!(debug_assertions) && checker.body.is_clean() && !checker.ranges.is_outdated() {
        let _owner = owner_enter(meter::Owner::Assertion);
        checker.rows_complete_assert(block);
    }
    (checker.body, checker.ranges)
}

/// `body_check`'s body: `body_build` with why an entry that the body asked for has no answer.
pub(crate) fn body_check_build(db: Db<'_>, instance: Instance) -> CheckedBody {
    let mut body = body_build(db, instance);
    body.refused_entry = refusal_take();
    harness::counter!("check.expressions", body.expressions.len() as u64);
    harness::counter!("check.blocks", body.blocks.len() as u64);
    harness::counter!("check.arms", body.arms.len() as u64);
    harness::counter!("check.patterns", body.patterns.len() as u64);
    harness::counter!("check.guards", body.guards.len() as u64);
    harness::counter!("check.targets", body.targets.len() as u64);
    body
}

/// `constant_body`'s body: the value alone, in a block without statements, checked as its declared type; `seen` records
/// what it names.
pub(crate) fn constant_body_build(db: Db<'_>, declaration: Declaration, seen: Seen<'_>) -> CheckedBody {
    if let Some(given) = scope_parameters::argument_given(db, declaration) {
        return scope_parameters::given_body(given);
    }
    let (Some(syntax), Some(expansion)) =
        (queries::declaration_syntax(db, declaration), queries::expansion(db, declaration))
    else {
        return CheckedBody::refused(Vec::new());
    };
    let expanded = expand::copy_expanded_build(db, declaration.file(db), &syntax, &expansion);
    if expanded.is_cut {
        return CheckedBody::refused(expanded.diagnostics);
    }
    if seen.is_recording() {
        names::macros_seen(db, declaration, &expansion, &View::new(&syntax), seen);
    }
    let view = View::core(&expanded);
    let node = view.declaration();
    let tag = view.tag_value_node();
    let Some(value) = tag.or(node.and_then(|node| view.slot(node, 2))) else {
        return CheckedBody::refused(Vec::new());
    };
    let declared =
        node.and_then(|node| view.slot(node, 1)).map(|_| match queries::declaration_signature(db, declaration).kind {
            SignatureKind::Constant(declared) => declared,
            _ => Type::ERROR,
        });
    let folded = precedence::copy_chains_fold(db, &expanded.syntax);
    let holder = Instance::of(db, declaration);
    let constants =
        BodyConstants::within(view, value, declaration, &syntax, || Some(queries::body_summary(db, declaration)));
    let body = range_types_settle(expanded.has_variables(), seen, |ranges, seen| {
        let mut checker = BodyChecker::new(db, holder, Scope::of(db, declaration), view, &folded, Type::ERROR, seen);
        checker.in_constant = true;
        checker.ranges = ranges;
        checker.constants = constants.as_ref();
        checker.body.diagnostics.clone_from(&expanded.diagnostics);
        let value = match tag {
            Some(value) => checker.tag_value_check(value),
            None => checker.expression_check(value, declared),
        };
        let statements = [checker.body.statements.len() as u32; 2];
        checker.body.blocks.push(Block { statements, value: Some(value) });
        (checker.body, checker.ranges)
    });
    sizes_checked(db, holder, declared, body)
}

/// The type past the largest size or nested too deep that the arguments of a generic function's instance are, make of its
/// parameters or lead to, `TypesBrought`. Each body that names the instance has the error, never its own body: what is
/// compiled is named from a function without arguments on, so one of them always has it. Only where one is found, or
/// there was no room to look, are the endless type constructors told apart, whose own error it may be.
fn unsized_type_brought(db: Db<'_>, instance: Instance) -> Option<Type> {
    if instance.arguments(db).is_empty() {
        return None;
    }
    let mut brought = TypesBrought::new(FollowedInto::All);
    brought.instance_add(db, instance);
    if brought.refused_find(db).is_none() && !brought.is_full() {
        return None;
    }
    let mut brought = TypesBrought::new(FollowedInto::Finite);
    brought.instance_add(db, instance);
    brought.refused_find(db)
}

/// Whether the instances that a type constructor's members lead to have no end, R-311, or one of them is refused
/// whatever its arguments are. Each parameter stands for itself, so none is taken for another or for a type that a
/// member writes: only a constructor that grows an argument leads to ever new types. The program's `growing_types` is
/// no question for a body's check, since a type may need a constant that needs the body.
fn is_constructor_endless(db: Db<'_>, declaration: Declaration) -> bool {
    let signature = queries::declaration_signature(db, declaration);
    let symbols = (SYMBOLS_START..).zip(&signature.parameters);
    let symbols: Vec<Type> = symbols.map(|(index, _)| Type::parameter(db, index)).collect();
    let mut brought = TypesBrought::new(FollowedInto::All);
    brought.members_add(db, declaration, &symbols);
    brought.refused_find(db).is_some() || brought.is_full()
}

/// Past the index of every parameter that a declaration has.
const SYMBOLS_START: u32 = 1 << 16;

/// The type constructors whose members are followed. Of any other the arguments are, held or not.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum FollowedInto {
    All,
    Finite,
}
const _: () = assert!(size_of::<FollowedInto>() == 1);

/// The types that an instance's arguments lead to through pointers, tuples, unions, functions and what a generic type
/// holds of its own arguments, each once and nearest first. A type without arguments leads no further: what it points to
/// is written at its declaration, and whoever reads that has the error itself. Of more than there is room for the rest
/// is left out, for the instance and for whoever names it alike.
struct TypesBrought {
    types: [Type; TYPES_BROUGHT_MAX],
    count: usize,
    followed_into: FollowedInto,
}

const TYPES_BROUGHT_MAX: usize = 256;

impl TypesBrought {
    const fn new(followed_into: FollowedInto) -> Self {
        Self { types: [Type::ERROR; TYPES_BROUGHT_MAX], count: 0, followed_into }
    }

    const fn is_full(&self) -> bool {
        self.count == TYPES_BROUGHT_MAX
    }

    fn refused_find(&mut self, db: Db<'_>) -> Option<Type> {
        let mut next = 0;
        while next < self.count {
            let written = self.types[next];
            if layout::type_passes_size_max(db, written) {
                return Some(written);
            }
            self.held_add(db, written);
            next += 1;
        }
        None
    }

    fn add(&mut self, written: Type) {
        let is_known = written.as_scalar().is_some() || self.types[..self.count].contains(&written);
        if !is_known && !self.is_full() {
            self.types[self.count] = written;
            self.count += 1;
        }
    }

    /// Adds what `written`, over a parameter, is over `arguments`.
    fn made_add(&mut self, db: Db<'_>, written: Type, arguments: &[Type]) {
        let made = written.substitute(db, arguments);
        if made != written {
            self.add(made);
        }
    }

    fn instance_add(&mut self, db: Db<'_>, instance: Instance) {
        let arguments = instance.arguments(db);
        for &argument in arguments {
            self.add(argument);
        }
        let signature = queries::declaration_signature(db, instance.declaration(db));
        for &parameter in signature.function().map_or(&[][..], |function| &function.parameters) {
            self.made_add(db, parameter, arguments);
        }
    }

    fn held_add(&mut self, db: Db<'_>, written: Type) {
        if let TypeKey::KnownFunction(passed) = *written.key(db) {
            return self.instance_add(db, passed);
        }
        if let TypeKey::Instance { declaration, arguments } = *written.key(db)
            && (self.followed_into == FollowedInto::All || !is_constructor_endless(db, declaration))
        {
            return arguments.read(db, |arguments| self.members_add(db, declaration, arguments));
        }
        for part in written.parts(db) {
            self.add(part);
        }
    }

    fn members_add(&mut self, db: Db<'_>, declaration: Declaration, arguments: &[Type]) {
        let signature = queries::declaration_signature(db, declaration);
        if let SignatureKind::Struct(fields) | SignatureKind::CUnion(fields) = &signature.kind {
            for field in fields {
                self.made_add(db, field.field_type, arguments);
            }
        } else if let SignatureKind::Union(variants) = &signature.kind {
            for payload in variants.iter().filter_map(|variant| variant.payload) {
                self.made_add(db, payload, arguments);
            }
        }
    }
}

/// The types that a body reaches through a pointer, reading a part of one or stepping over one, and those that the
/// instances it names bring.
fn types_reached<'body>(db: Db<'body>, body: &'body CheckedBody) -> impl Iterator<Item = Type> + Clone + 'body {
    let places = body.places.iter().zip(&body.place_types);
    let read = places.filter(|(place, _)| matches!(place, Place::Pointee(_))).map(|(_, &written)| written);
    let steps = body.expressions.iter().zip(&body.types);
    let steps = steps.filter(|(row, _)| matches!(row, Expression::Element { .. } | Expression::Dangling));
    let stepped = steps.filter_map(move |(_, &pointer)| Some(pointer.pointee(db)?.0));
    let brought = body.callees.iter().filter_map(move |&callee| unsized_type_brought(db, callee));
    read.chain(body.pattern_types.iter().copied()).chain(stepped).chain(brought)
}

/// The body with the error of a generic type past the largest size or nested too deep, which has no declaration of its
/// own to report it, so the first body that holds it does; `written` is the type its declaration writes for its value.
fn sizes_checked(db: Db<'_>, holder: Instance, written: Option<Type>, mut body: CheckedBody) -> CheckedBody {
    let declaration = holder.declaration(db);
    let locals = body.locals.iter().map(|local| local.local_type);
    let is_written = || written.is_some_and(|written| layout::deep_type_within(db, written).is_some());
    let error = {
        let own = written.into_iter().chain(locals).chain(body.types.iter().copied());
        let held = own.chain(types_reached(db, &body));
        held.clone().filter(|&written| layout::type_passes_size_max(db, written)).find_map(|refused| {
            if unsized_type_brought(db, holder).is_some() {
                return None;
            }
            let Some(deep) = layout::deep_type_within(db, refused) else {
                return too_large(db, declaration, &type_name(db, refused));
            };
            if depth::is_deep_type_reported(db, held.clone())
                || depth::is_over_deep_type(db, holder)
                || !is_written() && depth::is_deep_type_given(db, &body.callees)
            {
                return None;
            }
            depth::deep_type_diagnostic(db, declaration, deep)
        })
    };
    body.diagnostics.extend(error);
    body
}

impl<'checker> BodyChecker<'checker> {
    /// The checker of the body of `holder`, whose names `scope` finds: its own, or that of the struct whose field's
    /// default `holder` takes.
    fn new(
        db: Db<'checker>,
        holder: Instance,
        scope: Scope,
        view: View<'checker>,
        folded: &'checker FoldedChains,
        result: Type,
        seen: Seen<'checker>,
    ) -> Self {
        Self {
            db,
            holder,
            scope,
            constants: None,
            view,
            folded,
            body: CheckedBody::default(),
            names: Vec::new(),
            enclosing_names: 0,
            enclosing_reads: Vec::new(),
            block_names: 0,
            inner_blocks_open: 0,
            hidden_names: Vec::new(),
            result,
            in_constant: false,
            sees_context: false,
            joins: Vec::new(),
            open_targets: Vec::new(),
            deferred_from: None,
            conversions: union_conversions::UnionConversions::default(),
            matched: BTreeMap::new(),
            coverage: coverage::Coverage::default(),
            untyped: Vec::new(),
            open_values: open_values::OpenValues::new(),
            ranges: RangeVariables::new(),
            integer_default: Type::scalar(Scalar::S32),
            uses: Vec::new(),
            calls_mistaken: BTreeSet::new(),
            path_ended: false,
            unreached: Vec::new(),
            receivers_written: BTreeSet::new(),
            operators_attached: operator_uses::OwnersAsked::new(),
            scope_attached: None,
            function_block: None,
            operands: Vec::new(),
            rows_extra: control::RowCount::default(),
            seen,
            parameters: Vec::new(),
            arguments: Vec::new(),
            callee_indices: BTreeMap::new(),
            named_sites: Vec::new(),
            default_open: None,
            default_needs: None,
        }
    }
}

impl BodyChecker<'_> {
    fn error(&mut self, code: Code, message: String, span: Span, label: &str) {
        self.body.diagnostics.push(Diagnostic::error(code, message).with_primary(span, label));
    }

    fn name(&self, written: Type) -> String {
        type_name(self.db, written)
    }

    /// A value that waits for what `phase` brings, silent as an error is while the rest of the body is checked.
    fn value_waits(&mut self, phase: &'static str) -> u32 {
        self.body.waits_for.get_or_insert(phase);
        self.seen.form_waits();
        self.error_expression()
    }

    /// Adds an expression that checks nothing at run time.
    fn push(&mut self, expression: Expression, written: Type) -> u32 {
        self.push_at(expression, written, SITE_NONE)
    }

    /// Adds an expression whose own checks trap at the copy's byte `site`, R-121.
    fn push_at(&mut self, expression: Expression, written: Type, site: u32) -> u32 {
        self.body.expressions.push(expression);
        self.body.types.push(written);
        self.body.converted.push(written);
        self.body.sites.push(site);
        (self.body.expressions.len() - 1) as u32
    }

    /// Takes back the expression pushed last, which a pattern read as a constant and no row evaluates.
    fn expression_take(&mut self, expression: u32) {
        assert_eq!(expression as usize + 1, self.body.expressions.len(), "a constant is the last row pushed");
        self.body.expressions.pop();
        self.body.types.pop();
        self.body.converted.pop();
        self.body.sites.pop();
    }

    fn place_push(&mut self, place: Place, written: Type) -> u32 {
        self.body.places.push(place);
        self.body.place_types.push(written);
        (self.body.places.len() - 1) as u32
    }

    fn error_expression(&mut self) -> u32 {
        self.push(Expression::Error, Type::ERROR)
    }

    /// Whether this checks an entry of a `requires` where it is written, each argument of the instance the error type,
    /// R-084: what follows from an argument alone waits for the instances.
    fn checks_definition(&self) -> bool {
        self.arguments.contains(&Type::ERROR)
    }

    /// A value whose type is known though an argument it needs is not, so that its place still judges the type.
    fn value_unknown(&mut self, written: Type) -> u32 {
        if !self.checks_definition() {
            return self.error_expression();
        }
        self.push(Expression::Error, written)
    }

    fn type_of(&self, expression: u32) -> Type {
        self.body.types[expression as usize]
    }

    /// `void`, `None` when the prelude marks none.
    fn void(&self) -> Option<Type> {
        queries::language_item(self.db, "void").map(|void| Type::named(self.db, void))
    }

    /// `noreturn`, `None` when the prelude marks none.
    fn noreturn(&self) -> Option<Type> {
        queries::language_item(self.db, "noreturn").map(|noreturn| Type::named(self.db, noreturn))
    }

    /// A type written in the body, its diagnostics the body's.
    fn type_read(&mut self, node: NodeIndex) -> Type {
        self.type_read_by(node, |reader| reader.type_read(node))
    }

    /// The type that `read` reads at a node of the body.
    fn type_read_by(
        &mut self,
        node: NodeIndex,
        read: impl FnOnce(&mut signatures::SignatureReader<'_>) -> Type,
    ) -> Type {
        let (scope, seen) = (self.scope_at(node), self.seen_at(node));
        let mut reader = signatures::SignatureReader::new(self.db, scope, self.view, &self.names, seen);
        reader.parameters.clone_from(&self.parameters);
        reader.arguments.clone_from(&self.arguments);
        reader.folded = Some(self.folded);
        let written = read(&mut reader);
        let mut diagnostics = reader.diagnostics;
        self.body.diagnostics.append(&mut diagnostics);
        written
    }

    /// Checks an expression against the type its place wants, when it wants one: a literal takes that type, R-261,
    /// and any other value must have it, a string literal alone also passing as `*u8`, R-106.
    fn expression_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let around = self.seen.form_begin(|| self.view.span(node));
        let checked = self.expression_kind_check(node, expected);
        self.seen.form_end(around);
        checked
    }

    /// `expression_check` by what the node is.
    fn expression_kind_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        if expected.is_none()
            && let Some(declared) = self.operand_type(node)
        {
            return self.operand_check(node, declared);
        }
        if self.view.kind(node) == NodeKind::Paren
            && let Some(inner) = self.view.slot(node, 0)
        {
            return self.expression_check(inner, expected);
        }
        if self.seen.is_recording() {
            self.wanted_record(node, expected);
        }
        // What takes its type from its place takes it from the payload of an `@implicit` variant too, R-120. A chain's
        // own check finds what it folds to and wraps that.
        let is_chain = self.view.kind(node) == NodeKind::Chain;
        let plan = expected.filter(|_| !is_chain).map(|expected| self.untyped_wrap_plan(node, expected));
        let built_type = plan.as_ref().map(|plan| plan.built_type);
        if !is_chain && self.is_literal(node) {
            let checked = self.literal_check(node, built_type);
            if let Some(plan) = plan {
                self.wrap_plan_apply(checked, &plan);
            }
            return checked;
        }
        if self.takes_its_type(node) || self.view.kind(node) == NodeKind::Literal {
            let checked = self.typed_literal_check(node, built_type);
            if let Some(plan) = plan {
                self.coerce(checked, node, plan.built_type);
                self.wrap_plan_apply(checked, &plan);
            }
            return checked;
        }
        let checked = self.value_check(node, expected);
        self.seen_at(node).typed(|| self.view.span(node), self.type_of(checked));
        self.path_ended |= self.type_of(checked).is_never(self.db);
        if let Some(expected) = expected {
            self.coerce(checked, node, expected);
        }
        checked
    }

    /// The type a template's parameter declares for the operand spliced in place at the node, so that what is wrong with
    /// it is said there and not of the quote around it, R-272.
    fn operand_type(&self, node: NodeIndex) -> Option<Type> {
        let (declaration, declared) = self.view.expanded?.operand_declared(node)?;
        let template = queries::template(self.db, declaration)?;
        let (scope, view) = (Scope::of(self.db, declaration), View::new(&template.syntax));
        // A mistake in the type is the template's own, whose declaration reports it.
        let mut reader = signatures::SignatureReader::new(self.db, scope, view, &[], Seen::NOTHING);
        Some(reader.type_read(declared))
    }

    /// Checks an operand against the type its template asks of it. Its own error is the only one: the quote around it
    /// reads the type it asked for.
    fn operand_check(&mut self, node: NodeIndex, declared: Type) -> u32 {
        let checked = self.expression_check(node, Some(declared));
        let found = self.type_of(checked);
        if found.is_error() || found.is_never(self.db) {
            return checked;
        }
        if self.body.converted[checked as usize] != found {
            return self.converted_read(checked);
        }
        self.body.types[checked as usize] = declared;
        self.body.converted[checked as usize] = declared;
        checked
    }

    /// A value converted into the type its place wants, R-283, as a row of that type, for a quote that reads it again:
    /// the pointee's place for a pointer read as what it points to. The value itself when nothing converts it.
    fn converted_read(&mut self, checked: u32) -> u32 {
        let (found, wanted) = (self.type_of(checked), self.body.converted[checked as usize]);
        if found == wanted {
            return checked;
        }
        let place = if found.pointee(self.db).is_some_and(|(pointee, _)| pointee == wanted) {
            // The read through the place converts it.
            self.body.converted[checked as usize] = found;
            Place::Pointee(checked)
        } else {
            Place::Value(checked)
        };
        let place = self.place_push(place, wanted);
        self.push(Expression::Read(place), wanted)
    }

    /// A checked value where it stands: a `noreturn` one ends the path, and any other passes as `expected`.
    fn value_place(&mut self, checked: u32, span: Span, expected: Option<Type>) -> u32 {
        self.path_ended |= self.type_of(checked).is_never(self.db);
        if let Some(expected) = expected {
            self.coerce_at(checked, span, expected);
        }
        checked
    }

    /// Records what an editor asks of a name being written, R-439. A name a template binds is none the user sees.
    fn wanted_record(&self, node: NodeIndex, expected: Option<Type>) {
        if self.view.kind(node) != NodeKind::Identifier {
            return;
        }
        self.seen.wanted(self.view.token_text(node), expected, || {
            let written = self.names.iter().rev().filter_map(|bound| bound.written_local());
            written
                .map(|(name, local)| LocalInScope {
                    name: name.to_owned(),
                    written: self.body.locals[local as usize].local_type,
                })
                .collect()
        });
    }

    /// A value of `expected` where it is wanted, the one place an implicit conversion is chosen; the error type, a
    /// matching type and `noreturn`, which gives no value to convert, pass silently.
    fn coerce(&mut self, checked: u32, node: NodeIndex, expected: Type) {
        // Most values have the type already, and only an error or a wrap asks where one stands.
        if self.type_of(checked) != expected {
            self.coerce_at(checked, self.view.span(node), expected);
        }
    }

    fn coerce_at(&mut self, checked: u32, span: Span, expected: Type) {
        let found = self.type_of(checked);
        if found == expected || found.is_error() || expected.is_error() {
            return;
        }
        // `*mut T` passes as `*T`, a number widens into the place that wants a wider one, R-031, and a tuple converts
        // part by part, R-279.
        if found.converts_to(self.db, expected) {
            self.body.converted[checked as usize] = expected;
            return;
        }
        if found.is_never(self.db) {
            return;
        }
        // Between `b1` and `b8` a value converts, R-115.
        let is_boolean = |written: Type| written.as_scalar().is_some_and(Scalar::is_boolean);
        if is_boolean(found) && is_boolean(expected) {
            harness::not_supported("P2");
        }
        if found.reads_as(self.db, expected) {
            self.body.converted[checked as usize] = expected;
            return;
        }
        // A `T` where a union that carries it `@implicit` is wanted wraps itself, R-120, and an error union widens,
        // R-253.
        if self.rows_unwritten(|checker| checker.union_convert(checked, span, expected)) {
            return;
        }
        if let Some((pointee, _)) = found.pointee(self.db).filter(|(pointee, _)| pointee.widens_to(expected)) {
            self.rows_unwritten(|checker| checker.pointee_replace(checked, pointee));
            self.body.converted[checked as usize] = expected;
            return;
        }
        if let Some(phase) = self.tuple_conversion_phase(found, expected) {
            harness::not_supported(phase);
        }
        let mut message = format!("expected `{}`, found `{}`", self.name(expected), self.name(found));
        let string = queries::language_item(self.db, "string");
        if expected == Type::scalar(Scalar::U8).pointer_to(self.db, false)
            && string.is_some()
            && found.as_named(self.db) == string
        {
            message.push_str("; only a string literal passes as `*u8`");
        }
        self.error(Code::TypeMismatch, message, span, "of another type");
        self.range_type_help(checked, expected);
    }

    /// A value that is no literal, each node by the method of its item's file; `expected` is what its place wants,
    /// which a part of it may take its type from.
    fn value_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        match self.view.kind(node) {
            // `..` alone is the operator of no operands, R-278.
            NodeKind::Operator if self.view.token_text(node) == ".." && self.view.fixity(node) == Fixity::Nullary => {
                self.operator_name_call("..", &[], node, expected)
            }
            NodeKind::Operator => self.operator_alone(node),
            NodeKind::Error | NodeKind::Paren => self.error_expression(),
            NodeKind::Boolean => self.boolean_check(node, expected),
            _ if self.is_control(node) => {
                let joined = self.control_check(node, control::Wanted::Value(expected));
                let argument = self.branches_open(joined).unwrap_or(uses::Argument::Value(joined));
                self.open_value(open_values::OpenPart { node: FoldRef::syntax(node), argument }, None)
            }
            NodeKind::Identifier => self.identifier_check(node, expected),
            NodeKind::Member if let Some(functions) = self.functions_named_by(node) => {
                // Records the names before the function's.
                self.path_find(node);
                self.function_name_check(&functions, node, expected)
            }
            NodeKind::Member | NodeKind::Index => {
                let member = self.member_waiting(node);
                self.operand_place(member, expected)
            }
            NodeKind::Call => self.call_check(node, expected),
            NodeKind::Convert => self.convert_check(node),
            NodeKind::Chain => self.chain_check(node, expected),
            NodeKind::EnumLiteral | NodeKind::Literal | NodeKind::Character => {
                panic!("a literal takes its type from its place")
            }
            NodeKind::Named => self.membership_check(node),
            NodeKind::Mut => self.value_waits("P1a"),
            NodeKind::Form if self.view.is_incomplete() => self.error_expression(),
            NodeKind::Form => {
                let formed = self.form_operand(node);
                self.operand_place(formed, expected)
            }
            NodeKind::OperatorName => self.operator_name_check(node, expected),
            NodeKind::MemberOperator => match self.functions_named_by(node) {
                Some(functions) => self.function_name_check(&functions, node, expected),
                None => {
                    self.attached_operator_missing_report(node);
                    self.error_expression()
                }
            },
            NodeKind::Distinct => harness::not_supported("P2"),
            NodeKind::Function => self.function_literal_check(node),
            NodeKind::Quote
            | NodeKind::CompileTime
            | NodeKind::Struct
            | NodeKind::Union
            | NodeKind::ScopeBlock
            | NodeKind::PrefixedString
            | NodeKind::ScopeImport => harness::not_supported("P5"),
            NodeKind::Tuple => self.tuple_check(node, expected),
            NodeKind::Postfix => self.postfix_expression_check(node),
            NodeKind::Enum => harness::not_supported("P6"),
            // `@trace("name") { ... }`, R-134.
            NodeKind::Annotated => harness::not_supported("P7"),
            NodeKind::Asm => harness::not_supported("P8"),
            NodeKind::Rename => self.rename_refuse(node),
            NodeKind::WholePattern => self.whole_name_refuse(node),
            kind => panic!("the parser puts no `{}` node where a value stands", kind.name()),
        }
    }
}
