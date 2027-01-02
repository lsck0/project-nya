//! Scopes and what is wrong between their declarations: the scope an import names and the scopes a directory holds,
//! R-021, a name a scope binds twice or takes from the prelude, R-210, the constants and types that need themselves or
//! too many others in a row, R-198, and two declarations of one symbol, R-025. Each problem is one diagnostic naming
//! every declaration it is about.

use std::borrow::Cow;
use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use super::clauses::{ENTRY_NAME, evaluated_nodes};
use super::contexts::leaves_field_types;
use super::enums::enum_name_taken;
use super::names::{
    Named, OwnMembers, PathName, Scope, alias_named, first_names, import_split, member_name, member_owner, name_find,
    names_as_written, path_names, path_read, scope_bound, target_walk, type_members, written_walk,
};
use super::operators::attached_named;
use super::scope_parameters::{ImportLiteral, holds_arguments, is_parameter_of_scope, item_value, scope_line_uses};
use super::signatures::{is_value_literal, names_function_type, string_value};
use super::tags::declaration_tags;
use super::uses::Scratch;
use super::{
    CONTEXT_NAME, Db, FunctionSignature, Implementation, NEEDS_MAX, SignatureKind, Type, TypeArgument, View,
    binding_spans, declaration_kind, declaration_name_span, declaration_table, file_at, is_held_constant, layout,
    marks, prelude, program_files, scope_name, scope_path,
};
use crate::database::{
    self as queries, BodySummary, Declaration, DeclarationKind, DeclarationSyntax, DeclarationTable, DirectoryEntry,
    DirectoryTable, Instance, LITERAL_NAME, NameEntry, PlacedDeclaration, Program, ScopeTarget, SourceDirectory,
    SourceFile, SyntaxFault, declaration_file_id, declaration_index, declaration_name,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::instances::{Graph, is_growing_by_value};
use crate::interpret::Cause;
use crate::lang::Scalar;
use crate::lang::{self, Primitive};
use crate::loader::{self, INDEX_FILE};
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree};

// --------------------------------------------------------------------------------------------- imports and directories

/// The scope an import's path names, `None` when it names nothing of the program, which the loader reports.
pub(crate) fn import_scope(db: Db<'_>, text: &str) -> Option<ScopeTarget> {
    queries::import_scope(db, Program::get(db), Arc::from(text))
}

/// `import_scope`'s body.
pub(crate) fn import_scope_find(db: Db<'_>, text: &str) -> Option<ScopeTarget> {
    let path = loader::import_resolve(layout(db), text).ok()?;
    if let Some(file) = file_at(db, &path.file) {
        return Some(ScopeTarget::File(file));
    }
    if let Some(directory) = directory_at(db, &path.directory) {
        return Some(directory_scope(db, directory));
    }
    file_at(db, path.binding.as_ref()?).map(ScopeTarget::File)
}

/// A file that another imports directly. An import that sets parameters stands beside the file as written: which file
/// it names follows from values, and what computes them asks for the imports too, R-229.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct ImportedFile {
    pub written: SourceFile,
    pub import: Option<Declaration>,
}
const _: () = assert!(size_of::<ImportedFile>() == 16);

impl ImportedFile {
    /// The file under the import's arguments, `None` where they are in error. What asks needs their values.
    pub(crate) fn scope(self, db: Db<'_>) -> Option<SourceFile> {
        match self.import {
            Some(import) => queries::import_instance(db, import).file,
            None => Some(self.written),
        }
    }
}

/// The scope an import's path names, and the import where it sets parameters of it.
struct ImportTarget {
    written: Option<ScopeTarget>,
    import: Option<Declaration>,
}

/// The other files a file imports directly, R-222, each once and in the order of its imports.
#[derive(Default, PartialEq, Eq)]
pub(crate) struct ImportedFiles {
    pub files: Vec<ImportedFile>,
    /// Whether an import names no scope of the program, which is an error of its own.
    pub incomplete: bool,
}

/// What a file's imports and its scope patterns over an import name, R-021.
pub(crate) fn imported_files(db: Db<'_>, file: SourceFile) -> ImportedFiles {
    let mut imported = ImportedFiles::default();
    import_targets_each(db, file, |target| {
        imported.incomplete |= target.written.is_none();
        let found = imported_file(file, &target).filter(|found| !imported.files.contains(found));
        imported.files.extend(found);
    });
    imported
}

/// The declaration of the first name that a declaration's statement binds, which holds the arguments of its import. An
/// outlined file has a copy of the statement for each name, and what it imports waits for its phase at any of them.
pub(super) fn statement_first(db: Db<'_>, declaration: Declaration) -> Option<Declaration> {
    if queries::is_outlined(db, declaration.file(db)) {
        return Some(declaration);
    }
    let names = declaration_table(db, declaration);
    names.statement_first(declaration_name(db, declaration), declaration).map(|entry| entry.declaration)
}

/// The other file that an import of `file` names; a directory's scope holds scopes alone.
fn imported_file(file: SourceFile, target: &ImportTarget) -> Option<ImportedFile> {
    let Some(ScopeTarget::File(written)) = target.written else { return None };
    let is_itself = written == file && target.import.is_none();
    (!is_itself).then_some(ImportedFile { written, import: target.import })
}

/// The files a file imports directly, as `imported_files` finds them, in one allocation; none for a file with none.
pub(crate) fn imported_files_shared(db: Db<'_>, file: SourceFile) -> Option<Arc<[ImportedFile]>> {
    let mut files: Scratch<ImportedFile> = Scratch::new();
    // A file read whole has at most as many imports as names, which one reserve holds, however many it has.
    if !queries::is_outlined(db, file) {
        files.reserve(queries::scope_declarations(db, file).entries.len());
    }
    import_targets_each(db, file, |target| {
        let found = imported_file(file, &target).filter(|found| !files.contains(found));
        files.extend(found);
    });
    (!files.is_empty()).then(|| Arc::from(&files[..]))
}

/// What each import of a file names, one at a time.
fn import_targets_each<Visit>(db: Db<'_>, file: SourceFile, mut visit: Visit)
where
    Visit: FnMut(ImportTarget),
{
    let pattern_target = |target: &str| import_split(target).map(|(path, bound)| pattern_scope(db, path, bound));
    let bare = |written: Option<ScopeTarget>| ImportTarget { written, import: None };
    // An outlined file is not read whole for its imports.
    if let Some(outline) = queries::file_outline(db, file) {
        let imports = queries::outlined_imports(db, file, &outline).into_iter();
        // One that does not parse names no scope either.
        let targets = imports.filter_map(|import| import.map_or(Some(None), |target| pattern_target(&target)));
        targets.for_each(|written| visit(bare(written)));
        return;
    }
    let names = queries::scope_declarations(db, file);
    for entry in &names.entries {
        match entry.kind {
            DeclarationKind::Import if entry.target[0] == entry.target[1] => {
                visit(bare(scope_bound(db, entry).flatten()));
            }
            DeclarationKind::Import | DeclarationKind::Alias => {
                let target = names.text_of(entry.target);
                let Some(written) = pattern_target(target) else { continue };
                let import = queries::target_gives_arguments(target).then(|| statement_first(db, entry.declaration));
                visit(ImportTarget { written, import: import.flatten() });
            }
            _ => {}
        }
    }
}

/// The scope a name of a pattern over `scope "path"` imports: `.{ io = .{ println } }` over a directory's scope is as
/// `scope "std/io"`. The names of a file are its symbols, and a scope it binds itself is the import of that file alone.
pub(super) fn pattern_scope<'name>(
    db: Db<'_>,
    path: &str,
    names: impl Iterator<Item = &'name str>,
) -> Option<ScopeTarget> {
    let mut scope = import_scope(db, path)?;
    for name in names {
        let ScopeTarget::Directory(directory) = scope else { break };
        scope = match queries::directory_scopes(db, directory).named(name) {
            [entry] => entry.target,
            _ => return None,
        };
    }
    Some(scope)
}

/// The directory at a path, when the program holds it.
fn directory_at(db: Db<'_>, path: &Path) -> Option<SourceDirectory> {
    let directories = Program::get(db).directories(db);
    let index = directories.binary_search_by(|directory| directory.path(db).as_path().cmp(path)).ok()?;
    Some(directories[index])
}

/// A directory's scope, R-021: its `index.nl` where it holds one, else the scopes of its files and directories.
fn directory_scope(db: Db<'_>, directory: SourceDirectory) -> ScopeTarget {
    match directory.held(db).as_slice() {
        [index @ ScopeTarget::File(file)] if file.path(db).file_name().is_some_and(|name| name == INDEX_FILE) => *index,
        _ => ScopeTarget::Directory(directory),
    }
}

/// `directory_scopes`'s body: each file under its stated name, then each directory under its own.
pub(crate) fn directory_scopes_build(db: Db<'_>, directory: SourceDirectory) -> DirectoryTable {
    let mut table = DirectoryTable::default();
    for &held in directory.held(db) {
        let ScopeTarget::File(file) = held else { continue };
        let head = queries::file_head(db, file);
        if head.scope_name.is_empty() {
            table.name_lost = true;
        } else {
            table.push(&head.scope_name, held);
        }
    }
    for &held in directory.held(db) {
        let ScopeTarget::Directory(inner) = held else { continue };
        let name = inner.path(db).file_name().unwrap_or_default().to_string_lossy();
        table.push(&name, directory_scope(db, inner));
    }
    table.sort();
    table
}

/// The errors of the scopes the file's directory holds under one name, R-021, each at the stated name of the file whose
/// own name differs, positions absolute.
pub(crate) fn directory_diagnostics(db: Db<'_>, file: SourceFile) -> Vec<Diagnostic> {
    let around = file.path(db).parent().and_then(|parent| directory_at(db, parent));
    let is_held = |&directory: &SourceDirectory| {
        directory_scope(db, directory) == ScopeTarget::Directory(directory)
            && directory.held(db).contains(&ScopeTarget::File(file))
    };
    let Some(directory) = around.filter(is_held) else { return Vec::new() };
    let table = queries::directory_scopes(db, directory);
    let head = queries::file_head(db, file);
    let name = head.scope_name.as_str();
    let named = table.named(name);
    // A directory's name is its own, and a file whose name is the stated one keeps it before any other.
    let keeper = named
        .iter()
        .find(|entry| directory_of(db, entry, name).is_some())
        .or_else(|| named.iter().find(|entry| file_of(entry).is_some_and(|file| stem_is(db, file, name))))
        .or(named.first());
    let Some(keeper) = keeper.filter(|keeper| file_of(keeper) != Some(file) && named.len() > 1) else {
        return Vec::new();
    };
    let span = |file_id: FileId, range: [u32; 2]| Span::new(file_id, range[0], range[1]);
    let message = format!("two scopes of `{}` are named `{name}`", directory.path(db).display());
    let error =
        Diagnostic::error(Code::NameTaken, message).with_primary(span(FileId(0), head.scope_name_span), "stated here");
    vec![match directory_of(db, keeper, name) {
        Some(held) => error.with_note(format!("the directory `{}` stands under its own name", held.display())),
        None => match file_of(keeper) {
            Some(first) => {
                let stated = queries::file_head(db, first).scope_name_span;
                error.with_secondary(span(queries::file_id(first), stated), "and here")
            }
            None => error,
        },
    }]
}

fn file_of(entry: &DirectoryEntry) -> Option<SourceFile> {
    match entry.target {
        ScopeTarget::File(file) => Some(file),
        ScopeTarget::Directory(_) => None,
    }
}

/// The directory an entry stands for, itself or by its `index.nl`, `None` for a file beside it.
fn directory_of<'database>(db: Db<'database>, entry: &DirectoryEntry, name: &str) -> Option<&'database Path> {
    match entry.target {
        ScopeTarget::Directory(directory) => Some(directory.path(db).as_path()),
        ScopeTarget::File(file) => {
            let path = file.path(db);
            let is_index = path.file_name().is_some_and(|file_name| file_name == INDEX_FILE);
            path.parent().filter(|parent| is_index && parent.file_name().is_some_and(|parent| parent == name))
        }
    }
}

fn stem_is(db: Db<'_>, file: SourceFile, name: &str) -> bool {
    file.path(db).file_stem().is_some_and(|stem| stem == name)
}

// ---------------------------------------------------------------------------------------------------------- shadowing

/// The error of a constant of a body that shadows one its scope sees, R-210: what `local_shadow_error` refuses, or a
/// name of the prelude. `span` is where it is bound.
pub(super) fn shadow_error(db: Db<'_>, scope: Scope, name: &str, span: Span) -> Option<Diagnostic> {
    local_shadow_error(db, scope, name, span).or_else(|| prelude_error(db, scope.file, name, span))
}

/// The error of a local that shadows a constant its scope sees, R-210: one of a block or function around it or the
/// file's, or one of the language's own types; `None` for a name that is free, the prelude's among them.
pub(super) fn local_shadow_error(db: Db<'_>, scope: Scope, name: &str, span: Span) -> Option<Diagnostic> {
    let around = scope.constants_find(db, name).map(|named| (named.first(), "a constant of the function around it"));
    let whole = |named: &Named| !named.first_entry().faulty;
    let own = || Named::find(db, scope.file, name, false).filter(whole);
    let own = || own().map(|named| (named.first(), "a constant of this file"));
    match around.or_else(own) {
        Some((declaration, what)) => Some(shadowing(db, format!("`{name}` shadows {what}"), span, declaration)),
        None => language_type_error(name, span),
    }
}

/// The error of a declaration of a name the prelude, R-258, or the language's own types already give every file.
fn outer_error(db: Db<'_>, file: SourceFile, name: &str, span: Span) -> Option<Diagnostic> {
    prelude_error(db, file, name, span).or_else(|| language_type_error(name, span))
}

/// Whether a declaration of `name` at `file`'s top is refused because the prelude or the language gives it already.
pub(crate) fn is_name_of_every_file(db: Db<'_>, file: SourceFile, name: &str) -> bool {
    outer_error(db, file, name, Span::new(FileId(0), 0, 0)).is_some()
}

fn prelude_error(db: Db<'_>, file: SourceFile, name: &str, span: Span) -> Option<Diagnostic> {
    if name == CONTEXT_NAME {
        let message = "`context` is the calling thread's context in every function".to_owned();
        return Some(Diagnostic::error(Code::NameTaken, message).with_primary(span, "bound again here"));
    }
    let core = prelude(db).filter(|&core| core != file)?;
    let first = Named::find(db, core, name, true).filter(|named| !named.first_entry().faulty)?.first();
    Some(shadowing(db, format!("`{name}` shadows a name of the prelude"), span, first))
}

fn language_type_error(name: &str, span: Span) -> Option<Diagnostic> {
    lang::is_type_name(name).then(|| {
        Diagnostic::error(Code::NameTaken, format!("`{name}` is one of the language's own types"))
            .with_primary(span, "bound again here")
    })
}

fn shadowing(db: Db<'_>, message: String, span: Span, declaration: Declaration) -> Diagnostic {
    let error = Diagnostic::error(Code::NameTaken, message).with_primary(span, "bound again here");
    match declaration_name_span(db, declaration) {
        Some(declared) => error.with_secondary(declared, "declared here"),
        None => error,
    }
}

fn overload_without_body(db: Db<'_>, name: &str, declaration: Declaration) -> Option<Diagnostic> {
    let message = format!("`{name}` is a function here and takes a body, as every function of the name does");
    let span = declaration_name_span(db, declaration)?;
    Some(Diagnostic::error(Code::BodyMissing, message).with_primary(span, "no body"))
}

/// The errors of one scope's names: each declaration after the first of its name, but for the overloads of a function,
/// and for each name what `shadowed` refuses. `named` gives a name's positions in the scope, none for one of another
/// block. What a syntax error left of a declaration is not compared, R-380.
pub(super) fn names_diagnostics(
    db: Db<'_>,
    names: &DeclarationTable,
    named: impl Fn(&str) -> Range<usize>,
    shadowed: impl Fn(&str, Span) -> Option<Diagnostic>,
) -> Vec<Diagnostic> {
    let mut diagnostics = Vec::new();
    let mut position = 0;
    while position < names.order.len() {
        let name = names.text_of(names.ordered(position).name);
        position = names.named(name).end;
        let run = named(name);
        // An operator's or a literal's declaration has no name of the scope's, a member's its type's, and `const _`,
        // R-064, binds none.
        if matches!(name, "" | "_" | LITERAL_NAME) || name.contains('.') {
            continue;
        }
        let entries = || run.clone().map(|position| names.ordered(position)).filter(|entry| !entry.faulty);
        // Of one name, a function type beside a function is an overload that lacks its body.
        let has_function = run.len() > 1 && entries().any(|entry| entry.kind == DeclarationKind::Function);
        let lacks_body = |entry: &&NameEntry| has_function && names_function_type(db, entry.declaration);
        let without_body = entries().filter(lacks_body);
        diagnostics.extend(without_body.filter_map(|entry| overload_without_body(db, name, entry.declaration)));

        let mut declared = entries().filter(|entry| !lacks_body(entry));
        let Some(first) = declared.next() else { continue };
        let Some(first_span) = declaration_name_span(db, first.declaration) else { continue };
        diagnostics.extend(declared.filter_map(|entry| twice_error(db, first, entry)));
        diagnostics.extend(shadowed(name, first_span));
    }
    for &position in &names.members {
        let entry = names.ordered(position as usize);
        if entry.faulty {
            continue;
        }
        let name = names.text_of(entry.name);
        let owner = member_owner(db, entry.declaration).filter(|_| named(name).contains(&(position as usize)));
        let Some((owner, (_, name))) = owner.zip(name.rsplit_once('.')) else { continue };
        if let Some(why) = enum_name_taken(db, owner, name) {
            diagnostics
                .extend(declaration_name_span(db, entry.declaration).map(|span| {
                    Diagnostic::error(Code::NameTaken, why).with_primary(span, "attached under that name")
                }));
            continue;
        }
        let found = type_members(db, owner, name, &|alias| Some(alias_named(db, alias)));
        let Ok(OwnMembers { table, positions }) = found else { continue };
        // Each member is one name of the type's, whichever of its aliases a declaration writes. Their positions are the
        // table's of the scope that declares the type, which may be another than `names`.
        let mut attached = positions.iter().map(|&member| table.ordered(member as usize));
        let is_attached_there = attached.clone().any(|member| member.declaration == entry.declaration);
        // Another scope sees the `pub` members alone, R-222; a body of the type's own scope sees them all.
        let is_own_scope = is_attached_there || entry.declaration.file(db) == owner.file(db);
        let Some(first) = attached.find(|member| !member.faulty && (is_own_scope || member.public)) else {
            continue;
        };
        if first.declaration == entry.declaration {
            continue;
        }
        diagnostics.extend(match is_attached_there {
            true => twice_error(db, first, entry),
            false => attached_elsewhere_error(db, first, entry),
        });
    }
    diagnostics
}

/// The error of an attachment whose name its type has from the scope that declares it, whose own win, R-222.
fn attached_elsewhere_error(db: Db<'_>, first: &NameEntry, entry: &NameEntry) -> Option<Diagnostic> {
    let owner = member_owner(db, entry.declaration)?;
    let span = declaration_name_span(db, entry.declaration)?;
    let message = format!("the scope that declares `{}` attaches this name already", declaration_name(db, owner));
    Some(shadowing(db, message, span, first.declaration))
}

/// The error of a declaration after the first of its name, `None` for an overload of a function. A parameter of the
/// scope line shadows what the file declares, as any parameter does, R-210, and the error is at it.
fn twice_error(db: Db<'_>, first: &NameEntry, entry: &NameEntry) -> Option<Diagnostic> {
    if entry.kind == DeclarationKind::Function && first.kind == DeclarationKind::Function {
        return None;
    }
    let is_parameter = |entry: &NameEntry| is_parameter_of_scope(db, entry.declaration);
    if is_parameter(first) && !is_parameter(entry) {
        let message = format!("`{}` shadows a constant of this file", declaration_name(db, first.declaration));
        return Some(shadowing(db, message, declaration_name_span(db, first.declaration)?, entry.declaration));
    }
    let span = declaration_name_span(db, entry.declaration)?;
    let message = format!("`{}` is declared twice in one scope", declaration_name(db, entry.declaration));
    Some(shadowing(db, message, span, first.declaration))
}

/// What `signature_told` gives of a function.
#[derive(PartialEq, Eq)]
pub(super) struct Told {
    type_arguments: Vec<TypeArgument>,
    parameters: Vec<Type>,
    result: Type,
}

/// What tells a declaration from another of its name, by overload, R-186, and by symbol, R-025: the types a function
/// takes as arguments, its parameters and its result, and nothing any other declaration has. `None` where the signature
/// or one of those types is in error, what a syntax error stands in without a word here, R-380, which equals no other.
pub(super) fn signature_told(db: Db<'_>, declaration: Declaration) -> Option<Option<Told>> {
    let signature = queries::declaration_signature(db, declaration);
    let told = signature.function().map(|function| Told {
        type_arguments: signature.type_arguments.clone(),
        parameters: function.parameters.clone(),
        result: function.result,
    });
    let is_error = told.as_ref().is_some_and(|told| told.result.is_error() || told.parameters.contains(&Type::ERROR));
    let is_error = is_error || signature.kind == SignatureKind::Error;
    (signature.diagnostics.is_empty() && !is_error).then_some(told)
}

/// `scope_diagnostics`'s body.
pub(crate) fn scope_diagnostics_build(db: Db<'_>, file: SourceFile) -> Vec<Diagnostic> {
    name_diagnostics(db, file, &queries::scope_declarations(db, file))
}

/// The errors of the names `names` holds of a file's scope: all of a file read whole, one of an outlined file.
pub(crate) fn name_diagnostics(db: Db<'_>, file: SourceFile, names: &DeclarationTable) -> Vec<Diagnostic> {
    let mut diagnostics =
        names_diagnostics(db, names, |name| names.named(name), |name, span| outer_error(db, file, name, span));
    diagnostics.extend(member_diagnostics(db, file, names));
    diagnostics
}

// ------------------------------------------------------------------------------------------------------------- cycles

/// A declaration another needs before it is computed, and where that one names it.
pub(super) type Use = (Declaration, Span);

/// The types that a type written out of others holds by value: a union's payloads in place, what `?` stands before,
/// what `[n]` stands after and a tuple's elements; `None` for a name, an instance or any other type.
fn held_parts(view: &View<'_>, written: NodeIndex) -> Option<Vec<NodeIndex>> {
    let is_optional = |operator: NodeIndex| view.token_text(operator).bytes().all(|symbol| symbol == b'?');
    match view.kind(written) {
        NodeKind::Paren => Some(view.slot(written, 0).into_iter().collect()),
        NodeKind::Union => {
            let members = view.slot(written, 2).map(|list| view.children(list)).unwrap_or_default();
            Some(members.into_iter().filter_map(|member| view.slot(view.unmarked(member)?, 1)).collect())
        }
        NodeKind::Index => {
            // `T[]` is a dynamic array, whose elements stand behind a pointer, R-277.
            let is_sized = view.slot(written, 1).is_some_and(|sizes| !view.children(sizes).is_empty());
            Some(view.slot(written, 0).filter(|_| is_sized).into_iter().collect())
        }
        NodeKind::Tuple => Some(view.children(written)),
        NodeKind::Chain => match view.children(written)[..] {
            [ref operators @ .., held] if operators.iter().all(|&operator| is_optional(operator)) => Some(vec![held]),
            _ => None,
        },
        _ => None,
    }
}

/// `held_parts`, and what an instance `Generic(A, B)` holds by value: the generic itself, and each argument that it
/// holds one of.
fn types_held(db: Db<'_>, scope: Scope, view: &View<'_>, written: NodeIndex) -> Option<Vec<NodeIndex>> {
    if view.kind(written) != NodeKind::Call {
        return held_parts(view, written);
    }
    let callee = view.slot(written, 0)?;
    let path = path_names(view, callee)?;
    let mut parts = vec![callee];
    if scope.is_parameter_name(db, view, path[0].text) {
        return Some(parts);
    }
    let Some(generic) = written_walk(db, scope, &path).found.declaration() else { return Some(parts) };
    let held = held_parameters(db, generic);
    let arguments = view.slot(written, 1).map(|list| view.children(list)).unwrap_or_default();
    parts.extend((0..).zip(arguments).filter(|(index, _)| held.contains(index)).map(|(_, argument)| argument));
    Some(parts)
}

/// The fields of a struct, the variants of a union or the values of an enum that a declaration writes as `value`.
fn fields_written<'view>(view: &'view View<'_>, value: NodeIndex) -> impl Iterator<Item = NodeIndex> + 'view {
    let members = view.slot(value, 2).into_iter().flat_map(|list| view.tree.children(list));
    let members = members.filter_map(|member| view.unmarked(member));
    members.filter(|&member| view.kind(member) == NodeKind::Field)
}

/// A place in a list as the lists here hold it.
pub(super) fn row_number(place: usize) -> u32 {
    u32::try_from(place).expect("a program writes fewer names than a `u32` counts")
}

/// The struct or union that a generic's declaration writes.
fn generic_value(view: &View<'_>) -> Option<NodeIndex> {
    let value = view.slot(view.declaration()?, 2)?;
    matches!(view.kind(value), NodeKind::Struct | NodeKind::Union).then_some(value)
}

/// The names of the compile time parameters that a copy's own struct or union declares, `struct(T: type, N: u64)`.
pub(super) fn type_parameter_names<'syntax>(view: &View<'syntax>) -> impl Iterator<Item = &'syntax str> {
    let parameters = generic_value(view).and_then(|generic| view.slot(generic, 0));
    let parameters = parameters.into_iter().flat_map(|list| view.tree.children(list));
    parameters.filter_map(|parameter| view.slot(parameter, 0)).map(|name| view.token_text(name))
}

/// The compile time parameter of the generic of `view` that a type names, by index.
fn parameter_named(view: &View<'_>, written: NodeIndex) -> Option<u32> {
    let path = path_names(view, written)?;
    let [named] = &path[..] else { return None };
    type_parameter_names(view).position(|parameter| parameter == named.text).map(row_number)
}

impl Scope {
    /// Whether the first name of a path in a declaration's copy is a compile time parameter, the declaration's own or
    /// that of a function around it, which is no declaration, whatever the file declares under its name.
    fn is_parameter_name(self, db: Db<'_>, view: &View<'_>, name: &str) -> bool {
        type_parameter_names(view).any(|parameter| parameter == name) || self.is_function_parameter(db, name)
    }

    /// What a path names, by an alias of it too.
    fn declaration_named(self, db: Db<'_>, view: &View<'_>, written: NodeIndex) -> Option<Declaration> {
        if view.kind(written) == NodeKind::Identifier {
            let name = Some(view.token_text(written)).filter(|name| !self.is_parameter_name(db, view, name))?;
            return name_find(db, self, name).declaration();
        }
        let path = path_names(view, written).filter(|path| !self.is_parameter_name(db, view, path[0].text))?;
        written_walk(db, self, &path).found.declaration()
    }

    /// Whether a constant's value is a type: one that starts from a type's name or that of another constant.
    fn is_type_value(self, db: Db<'_>, view: &View<'_>, value: NodeIndex) -> bool {
        let head = type_head(view, value).and_then(|head| self.declaration_named(db, view, head));
        head.is_some_and(|head| declaration_kind(db, head) != Some(DeclarationKind::Function))
    }

    /// The paths of a constant's value that name something in a type no value of which is needed, as `S` in
    /// `meta.size_of(*S)`: a pointer's layout needs no pointee layout, R-198, and what else asks for one does so as the
    /// value is checked. All of a value that is a type itself, `*S`, are such: what holds the constant needs the layout.
    fn paths_pointed_to(self, db: Db<'_>, view: &View<'_>, value: NodeIndex) -> Vec<NodeIndex> {
        let mut not_held = Vec::from_iter(Some(value).filter(|&value| self.is_type_value(db, view, value)));
        let nodes = (0..row_number(view.tree.kinds.len())).map(NodeIndex);
        for call in nodes.filter(|&node| view.kind(node) == NodeKind::Call) {
            let callee = view.slot(call, 0).and_then(|callee| self.declaration_named(db, view, callee));
            let callee = callee.filter(|&callee| declaration_kind(db, callee) == Some(DeclarationKind::Function));
            let Some(syntax) = callee.and_then(|callee| queries::signature_syntax(db, callee)) else { continue };
            let arguments_of = |call| view.slot(call, 1).map(|list| view.children(list)).unwrap_or_default();
            if primitive_marked(&View::new(&syntax)).is_none() {
                // One with a body needs the layouts that this asks for, which its evaluation finds.
                not_held.extend(arguments_of(call));
                continue;
            }
            let mut held = arguments_of(call);
            while let Some(written) = held.pop() {
                let parts = types_held(db, self, view, written).unwrap_or_default();
                let is_instance = view.kind(written) == NodeKind::Call;
                let named = if is_instance { arguments_of(written) } else { view.children(written) };
                not_held.extend(named.into_iter().filter(|part| !parts.contains(part)));
                held.extend(parts);
            }
        }
        let kind_called = |call| declaration_kind(db, self.declaration_named(db, view, view.slot(call, 0)?)?);
        let mut pointed_to = Vec::new();
        while let Some(written) = not_held.pop() {
            if self.declaration_named(db, view, written).is_some() {
                pointed_to.push(written);
            } else if view.kind(written) != NodeKind::Call || kind_called(written) == Some(DeclarationKind::Type) {
                // The call of a function within another is one of its own.
                not_held.extend(view.children(written));
            }
        }
        pointed_to
    }
}

/// Whether a declaration's signature needs nothing evaluated, by its syntax alone: a constant or a function of a file
/// whose types are all scalars, `fn(n: u8) -> u64`.
pub(crate) fn is_signature_of_scalars(db: Db<'_>, declaration: Declaration) -> bool {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return false };
    let view = View::new(&syntax);
    let node = SyntaxTree::ROOT;
    if declaration.owner(db).is_some() || view.kind(node) != NodeKind::Declaration || view.slot(node, 3).is_some() {
        return false;
    }
    let is_scalar = |written: NodeIndex| {
        view.kind(written) == NodeKind::Identifier && Scalar::from_name(view.token_text(written)).is_some()
    };
    if let Some(written) = view.slot(node, 1) {
        // The signature reads the value too, as an untyped number, and what that names may stand in a scope that
        // arguments give.
        let names_none = || view.slot(node, 2).is_none_or(|value| is_value_literal(view.kind(value)));
        return is_scalar(written) && (!queries::program_gives_arguments(db) || names_none());
    }
    let Some(function) = view.slot(node, 2).filter(|&value| view.kind(value) == NodeKind::Function) else {
        return false;
    };
    let parameters = view.slot(function, 1).map(|list| view.children(list)).unwrap_or_default();
    let is_plain =
        |&parameter: &NodeIndex| view.slot(parameter, 2).is_none() && view.slot(parameter, 1).is_some_and(is_scalar);
    [0, 3, 4].iter().all(|&slot| view.slot(function, slot).is_none())
        && view.slot(function, 2).is_none_or(is_scalar)
        && parameters.iter().all(is_plain)
}

/// The compile time parameters whose types a value of the generic holds by value, by index. A generic that leads to
/// more than `NEEDS_NEAR` others is answered by the one pass over the program, unless it stands in a body.
pub(crate) fn held_parameters(db: Db<'_>, generic: Declaration) -> BTreeSet<u32> {
    let near = HeldSearch::run(db, [generic], NEEDS_NEAR);
    if let Some(found) = near.and_then(|near| near.held_of(generic)) {
        return found;
    }
    let of_program = || queries::generics_held(db, Program::get(db)).held_of(generic);
    let is_whole = generic.owner(db).is_none() && !queries::is_outlined(db, generic.file(db));
    let alone = || HeldSearch::run(db, [generic], usize::MAX)?.held_of(generic);
    is_whole.then(of_program).flatten().or_else(alone).unwrap_or_default()
}

/// `generics_held`' body.
pub(crate) fn generics_held_build(db: Db<'_>, program: Program) -> GenericsHeld {
    let whole = program.files(db).iter().filter(|&&file| !queries::is_outlined(db, file));
    // The names of a scope hold no positions, so a line inserted in a file searches nothing again, R-381.
    let types_of = |file: SourceFile| {
        let names = queries::scope_declarations(db, file);
        let types = names.entries.iter().filter(|entry| entry.kind == DeclarationKind::Type);
        types.map(|entry| entry.declaration).collect::<Vec<Declaration>>()
    };
    HeldSearch::run(db, whole.flat_map(|&file| types_of(file)), usize::MAX).unwrap_or_default()
}

/// Which parameters of generic types a value holds by value: the number of each generic looked at, by its declaration,
/// and the parameters held.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct GenericsHeld {
    generic_by_declaration: BTreeMap<u32, u32>,
    held: BTreeSet<HeldParameter>,
}

impl GenericsHeld {
    /// `None` for a type that was not looked at.
    fn held_of(&self, declaration: Declaration) -> Option<BTreeSet<u32>> {
        let generic = *self.generic_by_declaration.get(&declaration_index(declaration))?;
        let first = HeldParameter { generic, parameter: 0 };
        let last = HeldParameter { generic, parameter: u32::MAX };
        Some(self.held.range(first..=last).map(|held| held.parameter).collect())
    }
}

/// A search for what generics hold by value, read from the syntax of each and of those it holds, since the search for
/// needs asks this, and a signature may ask for that search. Each type written in one is looked at once, however the
/// generics hold each other. An argument given for a parameter that is not known to be held stands in `waiting` until
/// it is.
#[derive(Default)]
struct HeldSearch {
    found: GenericsHeld,
    generics: Vec<GenericSyntax>,
    open: Vec<HeldPart>,
    waiting: BTreeMap<HeldParameter, Vec<HeldPart>>,
}

/// A generic and what it writes, `None` for one that does not parse and for what declares no members.
struct GenericSyntax {
    declaration: Declaration,
    syntax: Option<Arc<DeclarationSyntax>>,
}
const _: () = assert!(size_of::<GenericSyntax>() == 16);

/// A type written in the generic of that index, which a value of it holds.
#[derive(Clone, Copy)]
struct HeldPart {
    generic: u32,
    written: NodeIndex,
}
const _: () = assert!(size_of::<HeldPart>() == 8);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
struct HeldParameter {
    generic: u32,
    parameter: u32,
}
const _: () = assert!(size_of::<HeldParameter>() == 8);

impl HeldSearch {
    /// `None` where the generics lead to more than `count_max`.
    fn run<Generics>(db: Db<'_>, generics: Generics, count_max: usize) -> Option<GenericsHeld>
    where
        Generics: IntoIterator<Item = Declaration>,
    {
        let mut search = Self::default();
        for generic in generics {
            search.generic_open(db, generic);
        }
        while let Some(part) = search.open.pop() {
            // A form of a later phase in a type is its own check's, and no other type's search ends for it.
            let _ = queries::supported(|| search.part_look(db, part));
            if search.generics.len() > count_max {
                return None;
            }
        }
        Some(search.found)
    }

    /// The index of a generic, whose members are open from the first time it is met.
    fn generic_open(&mut self, db: Db<'_>, declaration: Declaration) -> u32 {
        let index = declaration_index(declaration);
        if let Some(&generic) = self.found.generic_by_declaration.get(&index) {
            return generic;
        }
        let generic = row_number(self.generics.len());
        let syntax = queries::signature_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None);
        if let Some(syntax) = &syntax {
            let view = View::new(syntax);
            let fields = generic_value(&view).into_iter().flat_map(|value| fields_written(&view, value));
            let written = fields.filter_map(|field| view.slot(field, 1));
            self.open.extend(written.map(|written| HeldPart { generic, written }));
            // The one generic type that holds an argument and writes no members.
            if primitive_marked(&view) == Some(Primitive::Storage) {
                self.found.held.insert(HeldParameter { generic, parameter: STORAGE_ELEMENT });
            }
        }
        self.found.generic_by_declaration.insert(index, generic);
        self.generics.push(GenericSyntax { declaration, syntax });
        generic
    }

    fn part_look(&mut self, db: Db<'_>, part: HeldPart) {
        let GenericSyntax { declaration, syntax } = &self.generics[part.generic as usize];
        let (declaration, Some(syntax)) = (*declaration, syntax.clone()) else { return };
        let view = View::new(&syntax);
        if view.kind(part.written) == NodeKind::Call {
            return self.instance_look(db, &view, Scope::of(db, declaration), part);
        }
        if let Some(parts) = held_parts(&view, part.written) {
            self.open.extend(parts.into_iter().map(|written| HeldPart { written, ..part }));
            return;
        }
        if let Some(parameter) = parameter_named(&view, part.written) {
            let held = HeldParameter { generic: part.generic, parameter };
            self.found.held.insert(held);
            self.open.extend(self.waiting.remove(&held).unwrap_or_default());
        }
    }

    /// Opens each argument of an instance that its generic holds; any other waits until that is known.
    fn instance_look(&mut self, db: Db<'_>, view: &View<'_>, scope: Scope, instance: HeldPart) {
        let path = view.slot(instance.written, 0).and_then(|callee| path_names(view, callee));
        let Some(path) = path.filter(|path| !scope.is_parameter_name(db, view, path[0].text)) else { return };
        let Some(callee) = written_walk(db, scope, &path).found.declaration() else { return };
        let generic = self.generic_open(db, callee);
        let arguments = view.slot(instance.written, 1).map(|list| view.children(list)).unwrap_or_default();
        for (parameter, written) in (0..).zip(arguments) {
            let argument = HeldPart { written, ..instance };
            let asked = HeldParameter { generic, parameter };
            match self.found.held.contains(&asked) {
                true => self.open.push(argument),
                false => self.waiting.entry(asked).or_default().push(argument),
            }
        }
    }
}

/// The parameter of `meta.storage(T, count)` whose values it is room for, R-277.
const STORAGE_ELEMENT: u32 = 0;

/// The primitive that a declaration stands for, one without a body or members of its own.
fn primitive_marked(view: &View<'_>) -> Option<Primitive> {
    let marks = marks(view);
    let mark = marks.iter().find(|mark| mark.name == "intrinsic")?;
    Primitive::parse(&string_value(view, *mark.arguments.first()?)?)
}

/// The declarations a constant's value or a type's layout needs, in source order, each once: the names of an alias's
/// path or of a constant's value, and the types a struct's fields or a union's variants hold by value, R-198. A
/// constant needs the constants in its declared type, one that names a function type those in it, and a type those in
/// what its fields and values write, a count behind a pointer among them. An import that sets parameters needs what its
/// arguments name and the parts of the scope line that are evaluated for it, and a scope line's `requires` all it
/// names.
pub(super) fn declaration_uses(db: Db<'_>, declaration: Declaration) -> Vec<Use> {
    let syntax = queries::signature_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None);
    let Some(syntax) = syntax else { return Vec::new() };
    let view = View::new(&syntax);
    let scope = Scope::of(db, declaration);
    let names = declaration_table(db, declaration);
    let entry = names.entry(declaration_name(db, declaration), declaration);
    if entry.is_some_and(|entry| entry.kind == DeclarationKind::Clause) {
        return names_within(db, declaration, &view, view.children(SyntaxTree::ROOT));
    }
    let Some((entry, node)) = entry.zip(view.declaration()) else { return Vec::new() };
    let mut uses: Vec<Use> = Vec::new();
    // A name another follows is needed for what it is alone, so a type's own needs are none of the path's.
    let is_type = |step: Declaration| match declaration_kind(db, step) {
        Some(DeclarationKind::Alias) => alias_named(db, step)
            .declaration()
            .is_some_and(|target| declaration_kind(db, target) == Some(DeclarationKind::Type)),
        kind => kind == Some(DeclarationKind::Type),
    };
    let mut use_add = |step: Declaration, span: Span| {
        if uses.iter().all(|&(known, _)| known != step) {
            uses.push((step, Span { file: declaration_file_id(declaration), ..span }));
        }
    };
    let mut steps_add = |steps: &[Option<Declaration>], last: usize, span_of: &dyn Fn(usize) -> Span| {
        for (index, step) in steps.iter().enumerate() {
            if let Some(step) = step.filter(|&step| index == last || !is_type(step)) {
                use_add(step, span_of(index));
            }
        }
        // A member of a constant is one of its type's, whose fields' types are read with it.
        let found = steps.iter().rposition(Option::is_some).filter(|&index| index < last);
        if let Some((index, constant)) = found.and_then(|index| Some((index, steps[index]?))) {
            types_held_by(db, constant, 1).into_iter().for_each(|held| use_add(held, span_of(index)));
        }
    };
    let mut path = Vec::new();
    // Which of `paths` name what is held by value or stand in a value that is read.
    let mut held_places = 0..0;
    let value = view.slot(node, 2);
    let paths: Vec<NodeIndex> = match entry.kind {
        DeclarationKind::Alias => {
            let spans = binding_spans(db, &view, node, declaration).map_or(Vec::new(), |binding| binding.path);
            let steps = target_walk(db, declaration, names.text_of(entry.target)).steps;
            // Only a name with a place in the copy is a use.
            steps_add(&steps[..steps.len().min(spans.len())], spans.len().saturating_sub(1), &|index| spans[index]);
            argument_paths(&view, value)
        }
        DeclarationKind::Constant => {
            let declared_type = view.constant_type_written(node);
            let has_type = declared_type.is_some();
            let names_other = |&written: &NodeIndex| !lang::is_type_name(view.text(written));
            let mut written_types: Vec<NodeIndex> = declared_type.filter(names_other).into_iter().collect();
            let mut value_paths = Vec::new();
            match value {
                Some(value) if view.kind(value) == NodeKind::Function => written_types.push(value),
                Some(value) => {
                    // A value without a declared type is checked for its type, and with it its literals' signatures.
                    if !has_type {
                        literal_signatures_add(&view, value, &mut written_types);
                    }
                    value_paths = signature_paths(&view, value, has_type);
                }
                None => {}
            }
            let type_paths = constants_in_types(db, &view, scope, written_types, &mut path);
            let first = type_paths.len();
            value_paths.splice(0..0, type_paths);
            held_places = first..if has_type { first } else { value_paths.len() };
            value_paths
        }
        DeclarationKind::Type => {
            let base = value.filter(|&value| view.kind(value) == NodeKind::Distinct);
            let mut counted: Vec<NodeIndex> = base.and_then(|base| view.slot(base, 1)).into_iter().collect();
            // A field's default is checked apart from the type, an enum's value is read with it.
            let is_enum = value.is_some_and(|value| view.kind(value) == NodeKind::Enum);
            let mut held = Vec::new();
            let has_types_read = |_: &NodeIndex| !leaves_field_types(db, declaration.file(db), &view);
            for field in value.filter(has_types_read).into_iter().flat_map(|value| fields_written(&view, value)) {
                held.extend(view.slot(field, 1));
                counted.extend(view.slot(field, 2).filter(|_| is_enum));
            }
            // A path alone is one of the types held.
            counted.extend(held.iter().copied().filter(|&written| queries::path_root(view.tree, written).is_none()));
            held.reverse();
            let mut paths = Vec::new();
            while let Some(written) = held.pop() {
                match types_held(db, scope, &view, written) {
                    Some(parts) => held.extend(parts.into_iter().rev()),
                    None => paths.push(written),
                }
            }
            held_places = 0..paths.len();
            paths.append(&mut constants_in_types(db, &view, scope, counted, &mut path));
            paths
        }
        DeclarationKind::Function => {
            let signature = value.into_iter().flat_map(|value| signature_nodes(&view, value)).collect();
            constants_in_types(db, &view, scope, signature, &mut path)
        }
        DeclarationKind::Import => argument_paths(&view, value),
        DeclarationKind::Tag | DeclarationKind::Clause => Vec::new(),
    };
    let line_uses = scope_line_uses(db, declaration, &view);
    let pointed_to = LazyCell::new(|| value.map_or(Vec::new(), |value| scope.paths_pointed_to(db, &view, value)));
    for (place, written) in paths.into_iter().enumerate() {
        if !path_read(&view, written, &mut path) || scope.is_parameter_name(db, &view, path[0].text) {
            continue;
        }
        let walk = written_walk(db, scope, &path);
        let named = walk.found.declaration().filter(|_| held_places.contains(&place));
        let is_type = named.is_some_and(|named| declaration_kind(db, named) == Some(DeclarationKind::Type));
        if !is_type || entry.kind != DeclarationKind::Constant || !pointed_to.contains(&written) {
            steps_add(&walk.steps, path.len() - 1, &|index| path[index].span);
        }
        let held = named.into_iter().flat_map(|named| types_held_by(db, named, 2));
        let held = held.filter(|_| !pointed_to.contains(&written));
        held.for_each(|held| steps_add(&[Some(held)], 0, &|_| path[path.len() - 1].span));
    }
    line_uses.into_iter().for_each(|(need, span)| use_add(need, span));
    uses
}

/// The path that a type written out of others starts from: `S` of `?*S[4]` and of `S(u8)`.
pub(super) fn type_head(view: &View<'_>, written: NodeIndex) -> Option<NodeIndex> {
    let is_prefix = |operator: NodeIndex| view.token_text(operator).bytes().all(|symbol| b"?*".contains(&symbol));
    let mut head = written;
    while !matches!(view.kind(head), NodeKind::Identifier | NodeKind::Member) {
        let mut children = view.tree.children(head);
        head = if view.kind(head) == NodeKind::Chain {
            children.next_back().filter(|_| children.all(is_prefix))?
        } else {
            let kinds = [NodeKind::Paren, NodeKind::Index, NodeKind::Call, NodeKind::Mut];
            view.slot(head, 0).filter(|_| kinds.contains(&view.kind(head)))?
        };
    }
    Some(head)
}

/// The types that a constant's type holds by value, itself among them, where that is written in the slot `written_in`: 1
/// for its declared type, 2 for the value of one that is a type, `const Pair := S[2];`. A constant that stands for one
/// of them is followed by its value.
fn types_held_by(db: Db<'_>, constant: Declaration, mut written_in: usize) -> Vec<Declaration> {
    let (mut held, mut known, mut level) = (Vec::new(), BTreeSet::new(), Vec::new());
    let mut first = Some(constant).filter(|&first| declaration_kind(db, first) == Some(DeclarationKind::Constant));
    // A longer row is an error of its own, `N0043`.
    for _ in 0..NEEDS_MAX {
        for constant in first.take().into_iter().chain(std::mem::take(&mut level)) {
            let syntax = queries::signature_syntax(db, constant).filter(|syntax| syntax.fault == SyntaxFault::None);
            let Some(syntax) = syntax else { continue };
            let (view, scope) = (View::new(&syntax), Scope::of(db, constant));
            let node = view.declaration().filter(|&node| written_in == 1 || view.slot(node, 1).is_none());
            let written = node.and_then(|node| match written_in {
                1 => view.constant_type_written(node),
                _ => view.slot(node, written_in),
            });
            let mut open =
                Vec::from_iter(written.filter(|&value| written_in == 1 || scope.is_type_value(db, &view, value)));
            while let Some(written) = open.pop() {
                if let Some(parts) = types_held(db, scope, &view, written) {
                    open.extend(parts);
                    continue;
                }
                let Some(named) = scope.declaration_named(db, &view, written) else { continue };
                match declaration_kind(db, named) {
                    Some(DeclarationKind::Type) => held.push(named),
                    Some(DeclarationKind::Constant) if known.insert(declaration_index(named)) => level.push(named),
                    _ => {}
                }
            }
        }
        written_in = 2;
    }
    held
}

/// Every declaration of the program that a declaration names in its signature, a constant's value, a tag's or a
/// function's body, each once: all that its check may read, and some it does not, as a type behind a pointer. A constant
/// or a function that its body declares, a literal among them, is one of these where it stands, and what that names is
/// its own. An import that sets parameters names what is evaluated of the scope line.
fn declaration_names(db: Db<'_>, declaration: Declaration) -> Vec<Use> {
    let syntax = queries::declaration_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None);
    let Some(syntax) = syntax else { return Vec::new() };
    let view = View::new(&syntax);
    let open: Vec<NodeIndex> = if let Some(value) = view.tag_value_node() {
        vec![value]
    } else if let Some(node) = view.declaration() {
        [view.slot(node, 2), view.slot(node, 1)].into_iter().flatten().collect()
    } else {
        return Vec::new();
    };
    let mut named = names_within(db, declaration, &view, open);
    for (need, span) in scope_line_uses(db, declaration, &view) {
        if named.iter().all(|&(known, _)| known != need) {
            named.push((need, Span { file: declaration_file_id(declaration), ..span }));
        }
    }
    named
}

/// `declaration_names`' of the entries of a function's `requires` that a call evaluates, R-084.
fn clause_names(db: Db<'_>, function: Declaration) -> Vec<Declaration> {
    let Some(syntax) = queries::declaration_syntax(db, function) else { return Vec::new() };
    let view = View::new(&syntax);
    let nodes = evaluated_nodes(db, function, &view);
    names_within(db, function, &view, nodes).into_iter().map(|(named, _)| named).collect()
}

/// Whether what the names of an evaluated entry lead to names the declaration whose clause it stands in.
pub(crate) fn is_clause_circular(db: Db<'_>, entry: Declaration) -> bool {
    let holder = entry.owner(db).expect("an entry has the declaration its clause stands on");
    NeedsGraph::build(db, clause_names(db, holder), Needs::Named).declarations.contains(&holder)
}

/// The `@shader` entries whose SPIR-V a declaration takes by what it writes, for one that has no checked body.
pub(super) fn spirv_entries_taken(db: Db<'_>, declaration: Declaration) -> Vec<Instance> {
    let named = spirv_entries_named(db, declaration).into_iter().map(|(entry, _)| entry);
    let is_entry = |&entry: &Declaration| queries::declaration_signature(db, entry).shader.is_some();
    named.filter(is_entry).map(|entry| Instance::of(db, entry)).collect()
}

/// The functions whose SPIR-V a declaration takes, `gpu.spirv(entry)`, itself among them, R-093: its check needs
/// theirs.
fn spirv_entries_named(db: Db<'_>, declaration: Declaration) -> Vec<Use> {
    let Some(syntax) = queries::declaration_syntax(db, declaration) else { return Vec::new() };
    let view = View::new(&syntax);
    let scope = Scope::of(db, declaration);
    let calls_spirv = |call: NodeIndex| {
        let path = view.slot(call, 0).and_then(|callee| path_names(&view, callee));
        let callee = path.and_then(|path| written_walk(db, scope, &path).found.declaration());
        let signature = callee.and_then(|callee| queries::signature_kept(db, callee).ok());
        signature.is_some_and(|signature| signature.kind == SignatureKind::Primitive(Primitive::Spirv))
    };
    let nodes = (0..syntax.tree.count()).map(NodeIndex);
    let calls = nodes.filter(|&node| view.kind(node) == NodeKind::Call && calls_spirv(node));
    let arguments = calls.filter_map(|call| view.slot(call, 1)).flat_map(|list| view.children(list));
    let named = arguments.flat_map(|argument| declarations_found(db, &view, scope, argument));
    named.filter(|&(named, _)| declaration_kind(db, named) == Some(DeclarationKind::Function)).collect()
}

/// Every declaration of the program that the nodes of a declaration's copy name, the last node first, each once.
fn names_within(db: Db<'_>, declaration: Declaration, view: &View<'_>, mut open: Vec<NodeIndex>) -> Vec<Use> {
    let scope = Scope::of(db, declaration);
    // A function that calls itself needs nothing of itself to be checked.
    let is_function = declaration_kind(db, declaration) == Some(DeclarationKind::Function);
    // A list's constant is read from the copy of what holds the list, whose body declares what stands in it.
    let holder = declaration.owner(db).filter(|_| is_held_constant(db, declaration)).unwrap_or(declaration);
    let body = queries::body_summary(db, holder);
    let mut named: Vec<Use> = Vec::new();
    while let Some(node) = open.pop() {
        if let Some((declared, span)) = declared_in_body(view, &body, node).filter(|(found, _)| *found != declaration) {
            if named.iter().all(|&(known, _)| known != declared) {
                named.push((declared, Span { file: declaration_file_id(declaration), ..span }));
            }
            continue;
        }
        for (found, span) in declarations_found(db, view, scope, node) {
            // No declaration of `std` needs one of the program.
            if queries::is_outlined(db, found.file(db)) || is_function && found == declaration {
                continue;
            }
            if named.iter().all(|&(known, _)| known != found) {
                named.push((found, Span { file: declaration_file_id(declaration), ..span }));
            }
        }
        let parts = match view.kind(node) {
            NodeKind::Literal => literal_parts(view, node),
            // A parameter without a name stands as its type alone.
            NodeKind::Parameter => {
                let written = view.slot(node, 1).or_else(|| view.slot(node, 0));
                [written, view.slot(node, 2)].into_iter().flatten().collect()
            }
            NodeKind::Member if path_names(view, node).is_some() => continue,
            _ => view.children(node),
        };
        open.extend(parts.into_iter().rev());
    }
    named
}

/// The constant or function that a body declares at a node, with the place of its name, a literal's at its `fn`.
fn declared_in_body(view: &View<'_>, body: &BodySummary, node: NodeIndex) -> Option<Use> {
    if !matches!(view.kind(node), NodeKind::Function | NodeKind::Declaration | NodeKind::Annotated) {
        return None;
    }
    let index = body.names.entries.iter().position(|entry| entry.node == node)?;
    if !matches!(body.names.entries[index].kind, DeclarationKind::Function | DeclarationKind::Constant) {
        return None;
    }
    let declared = body.names.declarations[index];
    if view.kind(node) == NodeKind::Function {
        return Some((declared, view.token_span(node)));
    }
    let statement = view.unmarked(node)?;
    let name = view.slot(statement, 0)?;
    Some((declared, view.span(name)))
}

/// The declarations that a name or `object.name` may find, each with its place: what each name of a path declares,
/// every overload of its last, and where the last is looked up in the type of a value, every function attached under
/// it.
fn declarations_found(db: Db<'_>, view: &View<'_>, scope: Scope, node: NodeIndex) -> Vec<Use> {
    if !matches!(view.kind(node), NodeKind::Identifier | NodeKind::Member) {
        return Vec::new();
    }
    let mut found = Vec::new();
    if let Some(path) = path_names(view, node) {
        if scope.is_parameter_name(db, view, path[0].text) {
            return found;
        }
        let walk = written_walk(db, scope, &path);
        for (step, name) in walk.steps.iter().zip(&path) {
            found.extend(step.map(|step| (step, name.span)));
        }
        let last = path.len() - 1;
        if let Some(declared) = walk.steps.get(last).copied().flatten() {
            // An alias is followed by its own names.
            if walk.found.declaration() == Some(declared) {
                let span = path[last].span;
                found.extend(walk.found.declarations().into_iter().map(|overload| (overload, span)));
            }
            return found;
        }
    }
    if view.kind(node) == NodeKind::Member {
        let name = view.tree.last_token(node);
        let text = std::str::from_utf8(view.tree.tokens.text(name, view.source)).unwrap_or_default();
        found.extend(attached_named(db, text).into_iter().map(|attached| (attached, view.place(name))));
    }
    found
}

/// `declaration_names`' and the tags before the declaration, each used where it stands.
fn declaration_names_and_tags(db: Db<'_>, declaration: Declaration) -> Vec<Use> {
    let mut uses = declaration_names(db, declaration);
    uses.extend(declaration_tags(db, declaration).filter_map(|tag| Some((tag, tag_span(db, tag)?))));
    uses
}

/// The paths of a constant's value that its signature reads, in source order. Without a declared type its type is its
/// value's, so those are every path in it. With one they are the names operators may fold over, R-261; what the rest of
/// the value needs is found when it is evaluated, R-070.
fn signature_paths(view: &View<'_>, value: NodeIndex, has_type: bool) -> Vec<NodeIndex> {
    let is_read = |node: NodeIndex| match view.kind(node) {
        NodeKind::Paren | NodeKind::Chain => true,
        // Its body is checked apart from the value it is part of.
        NodeKind::Function => false,
        _ => !has_type,
    };
    // A value that is a path binds no names of its own.
    if queries::path_root(view.tree, value).is_some() {
        return vec![value];
    }
    // Most values are a number or a text.
    if !is_read(value) || view.tree.children(value).next().is_none() {
        return Vec::new();
    }
    let own_names = LazyCell::new(|| queries::value_names(view.tree, value));
    let is_own = |path: NodeIndex| {
        let first = queries::path_root(view.tree, path);
        first.is_some_and(|token| own_names.iter().any(|name| name.names(view.tree, view.source, token)))
    };
    let mut paths = Vec::new();
    let mut open = vec![value];
    while let Some(node) = open.pop() {
        // A name inside a longer path is the path's.
        if queries::path_root(view.tree, node).is_some() {
            if !is_own(node) {
                paths.push(node);
            }
            continue;
        }
        if !is_read(node) {
            continue;
        }
        let first = open.len();
        match view.kind(node) {
            NodeKind::Literal => open.extend(literal_parts(view, node)),
            _ => open.extend(view.children(node)),
        }
        open[first..].reverse();
    }
    paths
}

/// The type and the values a literal writes, without the names of its fields.
fn literal_parts(view: &View<'_>, literal: NodeIndex) -> Vec<NodeIndex> {
    let mut parts: Vec<NodeIndex> = view.slot(literal, 0).into_iter().collect();
    for item in view.slot(literal, 1).map(|items| view.children(items)).unwrap_or_default() {
        let children = view.children(item);
        let is_named = view.kind(item) == NodeKind::Chain
            && children.len() > 2
            && view.kind(children[0]) == NodeKind::Identifier
            && view.token_text(children[1]) == "=";
        match is_named {
            true => parts.extend(&children[2..]),
            false => parts.push(item),
        }
    }
    parts
}

/// The paths in written types that name constants, whose signatures their reading asks for; a declared type they name
/// by its declaration alone. `path` is a list to read into.
pub(super) fn constants_in_types<'syntax>(
    db: Db<'_>,
    view: &View<'syntax>,
    scope: Scope,
    written: Vec<NodeIndex>,
    path: &mut Vec<PathName<'syntax>>,
) -> Vec<NodeIndex> {
    let mut paths = Vec::new();
    let mut open = written;
    open.reverse();
    while let Some(node) = open.pop() {
        if view.kind(node) == NodeKind::Parameter {
            // A parameter without a name stands as its type alone.
            open.extend(view.slot(node, 1).or_else(|| view.slot(node, 0)));
            continue;
        }
        if !path_read(view, node, path) {
            open.extend(view.tree.children(node).rev());
            continue;
        }
        // Most types are one of the language's, whose name finds no declaration, R-210.
        let is_of_language = path.len() == 1 && lang::is_type_name(path[0].text);
        if is_of_language || scope.is_parameter_name(db, view, path[0].text) {
            continue;
        }
        let named = written_walk(db, scope, path).found.declaration();
        // An alias that stands after every alias is followed is a value's, `const N := buffer.count;`.
        let kind = named.and_then(|named| declaration_kind(db, named));
        if matches!(kind, Some(DeclarationKind::Constant | DeclarationKind::Alias)) {
            paths.push(node);
        }
    }
    paths
}

/// `declaration_needs`' body.
pub(crate) fn declaration_needs_build(db: Db<'_>, declaration: Declaration) -> Vec<Declaration> {
    match declaration_kind(db, declaration) {
        Some(
            DeclarationKind::Alias
            | DeclarationKind::Constant
            | DeclarationKind::Function
            | DeclarationKind::Type
            | DeclarationKind::Import
            | DeclarationKind::Clause,
        ) => {
            let uses = names_as_written(|| declaration_uses(db, declaration));
            uses.into_iter().map(|(step, _)| step).collect()
        }
        _ => Vec::new(),
    }
}

/// Which needs a run follows.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u8)]
pub(crate) enum Needs {
    /// `declaration_needs`'.
    All,
    /// An alias's `first_names`, which `alias_target` may read, since finding them follows no alias.
    FirstNames,
    /// `declaration_names`', which explain a cycle that was met and foresee none.
    Named,
    /// `Named`'s and the tags before a declaration, which `meta.tag_find` reads and no name finds.
    NamedAndTags,
}
const _: () = assert!(size_of::<Needs>() == 1);

/// How many needs in a row are followed for one declaration alone, and how many declarations on the way; nearly every
/// declaration's stay within both. What passes either is asked of the one pass over the program.
pub(super) const NEEDS_NEAR: usize = 16;
const NEEDS_NEAR_MET: usize = 256;

/// The needs of one kind of a declaration, which for `Needs::All` stands in a file as written, as those it gives do.
fn needs_of(db: Db<'_>, declaration: Declaration, needs: Needs) -> Cow<'_, [Declaration]> {
    let steps_of = |uses: Vec<Use>| Cow::Owned(uses.into_iter().map(|(step, _)| step).collect());
    match needs {
        Needs::All => Cow::Borrowed(queries::declaration_needs_as_written(db, declaration)),
        Needs::FirstNames if declaration_kind(db, declaration) == Some(DeclarationKind::Alias) => {
            Cow::Owned(first_names(db, declaration))
        }
        Needs::FirstNames => Cow::default(),
        Needs::Named => steps_of(declaration_names(db, declaration)),
        Needs::NamedAndTags => steps_of(declaration_names_and_tags(db, declaration)),
    }
}

/// `needs_past`' body: a declaration's run is one longer than the longest of what it needs, each found once, and what a
/// cycle keeps waiting has no end.
pub(crate) fn needs_past_build(db: Db<'_>, program: Program, needs: Needs) -> BTreeSet<u32> {
    names_as_written(|| runs_past(&NeedsGraph::of_whole_files(db, program, needs)))
}

/// The declarations of a graph whose runs are longer than `NEEDS_MAX`.
fn runs_past(graph: &NeedsGraph) -> BTreeSet<u32> {
    let count = graph.declarations.len();
    let mut users: Vec<(u32, u32)> = Vec::with_capacity(graph.graph.needs.len());
    let (mut waiting, mut runs) = (vec![0u32; count], vec![0u32; count]);
    for user in graph.indexes() {
        for &need in graph.needs_of(user) {
            // One that needs nothing itself ends the run.
            runs[user as usize] = 1;
            waiting[user as usize] += 1;
            users.push((need, user));
        }
    }
    users.sort_unstable();
    let mut ready: Vec<u32> = (0..count as u32).filter(|&index| waiting[index as usize] == 0).collect();
    while let Some(need) = ready.pop() {
        let first = users.partition_point(|&(of, _)| of < need);
        for &(_, user) in users[first..].iter().take_while(|&&(of, _)| of == need) {
            let user = user as usize;
            runs[user] = runs[user].max(runs[need as usize] + 1);
            waiting[user] -= 1;
            if waiting[user] == 0 {
                ready.push(user as u32);
            }
        }
    }
    let is_past = |&index: &usize| waiting[index] > 0 || runs[index] as usize > NEEDS_MAX;
    (0..count).filter(is_past).map(|index| declaration_index(graph.declarations[index])).collect()
}

/// The paths that the arguments of an import name, where `value` is one with arguments. Each has a type, its
/// parameter's, so it needs what a constant with a declared type does.
fn argument_paths(view: &View<'_>, value: Option<NodeIndex>) -> Vec<NodeIndex> {
    let import = value.filter(|&value| view.kind(value) == NodeKind::ScopeImport);
    let arguments = import.and_then(|import| view.slot(import, 1));
    let arguments = arguments.map(|arguments| view.children(arguments)).unwrap_or_default();
    let items = arguments.into_iter().flat_map(|literal| literal_parts(view, literal));
    items.flat_map(|item| signature_paths(view, item, true)).collect()
}

/// Adds the parameters and the results of the function literals in a value, none within another's body.
fn literal_signatures_add(view: &View<'_>, value: NodeIndex, signatures: &mut Vec<NodeIndex>) {
    if view.tree.children(value).next().is_none() {
        return;
    }
    let mut open = vec![value];
    while let Some(node) = open.pop() {
        if view.kind(node) == NodeKind::Function {
            signatures.extend(signature_nodes(view, node));
        } else {
            open.extend(view.tree.children(node).rev());
        }
    }
}

/// The parameters and the result of a function literal.
fn signature_nodes(view: &View<'_>, function: NodeIndex) -> impl Iterator<Item = NodeIndex> {
    [view.slot(function, 1), view.slot(function, 2)].into_iter().flatten()
}

/// Whether more than `NEEDS_MAX` needs follow each other from the declaration on, as they do without end before a
/// cycle. The answer depends on the declarations alone, never on the query that asks, and is that of the declaration as
/// written: needs that come back to it under other arguments have no end either.
pub(super) fn needs_run_past(db: Db<'_>, declaration: Declaration, needs: Needs) -> bool {
    let declaration = declaration.written(db);
    if names_as_written(|| needs_end_near(db, declaration, needs)) {
        return false;
    }
    let index = declaration_index(declaration);
    match queries::is_outlined(db, declaration.file(db)) {
        true => runs_past(&NeedsGraph::build(db, vec![declaration], needs)).contains(&index),
        false => queries::needs_past(db, Program::get(db), needs).contains(&index),
    }
}

/// Whether every run of needs from the declaration on ends within `NEEDS_NEAR` steps and `NEEDS_NEAR_MET` declarations.
fn needs_end_near(db: Db<'_>, declaration: Declaration, needs: Needs) -> bool {
    // Every level met so far, one after the other, each declaration once in its level; the last starts at `level_start`.
    let (mut met, mut level_start) = (vec![declaration], 0);
    for _ in 0..NEEDS_NEAR {
        let level_end = met.len();
        for user in level_start..level_end {
            for &need in needs_of(db, met[user], needs).iter() {
                if !met[level_end..].contains(&need) {
                    met.push(need);
                }
                if met.len() > NEEDS_NEAR_MET {
                    return false;
                }
            }
        }
        if met.len() == level_end {
            return true;
        }
        level_start = level_end;
    }
    false
}

/// `needs_too_long`'s body.
pub(crate) fn needs_too_long_build(db: Db<'_>, declaration: Declaration) -> bool {
    needs_run_past(db, declaration, Needs::All)
}

/// The errors of a declaration `needs_too_long` holds for: the cycles that start at it, but for one through a type that
/// grows its own argument and one through ever other arguments of a scope, `import_circled`, and, where each of its own
/// needs is still computed, that it is the first one too far. Any other says nothing: what it needs is the error.
pub(super) fn needs_diagnostics(db: Db<'_>, declaration: Declaration) -> Vec<Diagnostic> {
    names_as_written(|| needs_diagnostics_written(db, declaration.written(db)))
}

fn needs_diagnostics_written(db: Db<'_>, declaration: Declaration) -> Vec<Diagnostic> {
    let cycles = match queries::is_outlined(db, declaration.file(db)) {
        true => queries::outlined_cycles(db, declaration),
        false => queries::cycles(db),
    };
    let own = cycles.get(&declaration_index(declaration)).map(Vec::as_slice).unwrap_or_default();
    // An import on the way has a signature that asks for arguments.
    let gives_arguments = queries::program_gives_arguments(db);
    let is_type = |step: Declaration| !gives_arguments || declaration_kind(db, step) == Some(DeclarationKind::Type);
    let is_growing = |steps: &[Step]| {
        steps.iter().any(|&(step, _)| is_type(step) && is_growing_by_value(db, step))
            || import_circled(db, steps).is_some()
    };
    let cyclic = own.iter().filter(|steps| !is_growing(steps));
    let reported = cyclic.map(|steps| cycle_diagnostic(db, declaration, steps, Needs::All));
    let mut diagnostics: Vec<Diagnostic> = reported.collect();
    // A function is computed whatever it needs, and what its signature needs is in error itself.
    let is_function = |step: Declaration| declaration_kind(db, step) == Some(DeclarationKind::Function);
    let is_too_long = |&need: &Declaration| queries::need_too_long(db, need);
    let needs_too_long = |step: Declaration| queries::declaration_needs(db, step).iter().any(is_too_long);
    let is_step_too_far = |step: &Declaration| is_too_long(step) && (needs_too_long(*step) || !is_function(*step));
    let is_first =
        !queries::declaration_needs(db, declaration).iter().any(is_step_too_far) && !is_function(declaration);
    if is_first && let Some(span) = declaration_name_span(db, declaration) {
        let name = declaration_name(db, declaration);
        let message = format!("`{name}` needs more than {NEEDS_MAX} declarations in a row to be computed");
        diagnostics.push(
            Diagnostic::error(Code::NeedsTooLong, message)
                .with_primary(Span { file: FileId(0), ..span }, "the first one too far")
                .with_help("name one nearer the start of the row, or write its value or type here"),
        );
    }
    diagnostics
}

/// A step of a cycle and the place, among its needs, of the use through which it needs the next.
type Step = (Declaration, u32);

/// The cycles by the declaration each starts at, its index the key.
pub(crate) type Cycles = BTreeMap<u32, Vec<Vec<Step>>>;

/// The error of a cycle that the reading of a signature or a body met and `needs_too_long` did not foresee, since it
/// leads through a type: a count of a constant's type, a field's type, a function's result, an array in the function
/// that computes its count. `None` for an instance on no such cycle and for one that leaves the report to another, so
/// that a cycle is reported once, whatever query met it first:
///
/// 1. `around` is what the names lead to from the instance and back. In it a declaration met a cycle when its
///    signature, its body or its value did. Where the names lead back through such declarations alone, the smallest of
///    them by its stable key whose signature or body is cyclic reports the shortest way. Functions that call each other
///    need nothing of each other to be checked, so a way through functions alone is none, unless one of its uses stands
///    in a `requires` that a call evaluates, R-084, or takes a shader's SPIR-V, R-093, for which every function the
///    shader calls is checked.
/// 2. Any other leaves it to such a cycle in `around`. Where there is none, a name on the way met no cycle, as a
///    function that only passes a call on, and the smallest cyclic one of `around` reports the shortest way.
/// 3. Where no name leads back, as through an operator, it leaves the report to a cyclic one its names lead to, and
///    says that it needs itself where there is none.
///
/// The way starts at its step with the smallest key, R-198, which may be another than who reports it. A cycle through
/// values alone is `constants_failed`'s. No name leads to a tag, which `meta.tag_find` reads, so where a cycle met a tag
/// the ways lead through tags too, and a tag alone reports it: each constant on it is on the tag's cycle, R-380.
pub(crate) fn instance_cycle_diagnostic(db: Db<'_>, instance: Instance) -> Option<Diagnostic> {
    // One that waits for a later phase met no cycle.
    let is_body_cyclic = |instance: Instance| {
        queries::query_read(|| queries::body_check_or_phase(db, instance)).is_ok_and(|body| body.is_cyclic)
    };
    if !is_body_cyclic(instance) {
        return None;
    }
    let declaration = instance.declaration(db);
    let with_tags = NeedsGraph::build(db, vec![declaration], Needs::NamedAndTags);
    let is_cyclic_tag = |member: Declaration| is_tag(db, member) && is_body_cyclic(Instance::of(db, member));
    let is_through_tag =
        with_tags.knot_of_start().into_iter().any(|member| is_cyclic_tag(with_tags.declarations[member as usize]));
    if is_through_tag && !is_tag(db, declaration) {
        return None;
    }
    let (graph, needs) = match is_through_tag {
        true => (with_tags, Needs::NamedAndTags),
        false => (NeedsGraph::build(db, vec![declaration], Needs::Named), Needs::Named),
    };
    let declared = |member: u32| graph.declarations[member as usize];
    let named: Vec<u32> = (0..graph.declarations.len() as u32).collect();
    let is_reporting = |&member: &u32| match is_through_tag {
        true => is_cyclic_tag(declared(member)),
        false => member == 0 || is_body_cyclic(Instance::of(db, declared(member))),
    };
    let reporting: Vec<u32> = named.iter().copied().filter(is_reporting).collect();
    let around = graph.knot_of_start();
    // `reporting` is sorted, as `named` is.
    let reports = |member: u32| reporting.binary_search(&member).is_ok();
    let is_another_around = around.iter().any(|&member| member != 0 && reports(member));
    // No other declaration knows of an instance with arguments.
    if !instance.arguments(db).is_empty() && is_another_around {
        return None;
    }
    let is_met = |member: &u32| reports(*member) || is_value_cyclic(db, declared(*member));
    let met: Vec<u32> = around.iter().copied().filter(is_met).collect();
    let is_smallest_of = |members: &[u32]| {
        let reporters = members.iter().copied().filter(|&member| reports(member));
        reporters.min_by_key(|&member| stable_key(db, declared(member))) == Some(0)
    };
    let is_function = |member: u32| declaration_kind(db, declared(member)) == Some(DeclarationKind::Function);
    let mut named_by_functions: BTreeMap<u32, Vec<Declaration>> = BTreeMap::new();
    let mut compiled: Vec<u32> = Vec::new();
    for member in around.iter().copied().filter(|&member| is_function(member)) {
        let entries: Vec<Declaration> =
            spirv_entries_named(db, declared(member)).into_iter().map(|(entry, _)| entry).collect();
        compiled.extend(around.iter().copied().filter(|&other| entries.contains(&declared(other))));
        named_by_functions.insert(member, clause_names(db, declared(member)).into_iter().chain(entries).collect());
    }
    // The SPIR-V of an entry needs the bodies of all that it calls.
    let mut looked = 0;
    while let Some(&member) = compiled.get(looked) {
        named_by_functions.remove(&member);
        let called = graph.needs_of(member).iter().copied().filter(|&need| is_function(need) && around.contains(&need));
        let new: Vec<u32> = called.filter(|need| !compiled.contains(need)).collect();
        compiled.extend(new);
        looked += 1;
    }
    // A constant and a type need what they name, a function only what its clause does and the shaders it takes.
    let is_needing =
        |member: u32, need: u32| named_by_functions.get(&member).is_none_or(|names| names.contains(&declared(need)));
    let cycle_through = |members: &[u32]| {
        let way = graph.way_back_through(0, members, is_needing)?;
        let mut steps: Vec<Step> = way.into_iter().map(|(member, place)| (declared(member), place)).collect();
        let first = (0..steps.len()).min_by_key(|&index| stable_key(db, steps[index].0))?;
        steps.rotate_left(first);
        Some(cycle_diagnostic(db, declaration, &steps, needs))
    };
    let mut knots = graph.knots(&met);
    knots.retain(|knot| {
        let needs_within = |member: u32| graph.needs_of(member).iter().copied().filter(|need| knot.contains(need));
        knot.iter().any(|&member| reports(member))
            && knot.iter().any(|&member| needs_within(member).any(|need| is_needing(member, need)))
    });
    if let Some(knot) = knots.iter().find(|knot| knot.contains(&0)) {
        return if is_smallest_of(knot) { cycle_through(knot) } else { None };
    }
    if !knots.is_empty() || !is_smallest_of(&around) {
        return None;
    }
    if let Some(cycle) = cycle_through(&around) {
        return Some(cycle);
    }
    let leads_to_another = reporting.iter().any(|member| !around.contains(member));
    if leads_to_another {
        return None;
    }
    let name = step_texts(db, &[declaration]).swap_remove(0);
    let own_spirv = spirv_entries_named(db, declaration).into_iter().find(|&(entry, _)| entry == declaration);
    if let Some((_, span)) = own_spirv {
        let need = format!("{name} needs {name}");
        let message = format!("{name} needs itself to be computed: {need}");
        let span = Span { file: FileId(0), ..span };
        return Some(Diagnostic::error(Code::NeedsItself, message).with_primary(span, format!("{need} here")));
    }
    let message = format!("{name} needs itself to be computed");
    let (span, label) = match is_tag(db, declaration) {
        true => (tag_span(db, declaration)?, "its value needs itself"),
        false => (declaration_name_span(db, declaration)?, "its type or its body needs its own value"),
    };
    Some(Diagnostic::error(Code::NeedsItself, message).with_primary(Span { file: FileId(0), ..span }, label))
}

fn is_tag(db: Db<'_>, declaration: Declaration) -> bool {
    declaration_kind(db, declaration) == Some(DeclarationKind::Tag)
}

/// The whole of a tag, `#` and value.
fn tag_span(db: Db<'_>, tag: Declaration) -> Option<Span> {
    let syntax = queries::declaration_syntax(db, tag)?;
    Some(Span { file: declaration_file_id(tag), ..View::new(&syntax).span(SyntaxTree::ROOT) })
}

/// Whether the evaluation of a constant met itself, which says nothing of one that only reads such a constant.
fn is_value_cyclic(db: Db<'_>, constant: Declaration) -> bool {
    let signature = queries::signature_kept(db, constant);
    if !signature.is_ok_and(|signature| signature.constant().is_some()) {
        return false;
    }
    let evaluation = queries::query_read(|| queries::constant_value_or_phase(db, Instance::of(db, constant)));
    evaluation.is_ok_and(|evaluation| {
        evaluation.outcome.as_ref().is_err_and(|failure| matches!(failure.cause, Cause::NeedsItself))
    })
}

/// What orders declarations the same way whatever query asks.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct StableKey<'db> {
    path: &'db Path,
    file_arguments: Arc<str>,
    name: &'db str,
    signature: u128,
    ordinal: u32,
    /// The key of the declaration it stands in, which alone tells the tags of two declarations apart.
    owner: Option<Box<StableKey<'db>>>,
}

/// The arguments a file stands under as text, which orders the scopes of one file.
pub(crate) fn arguments_key(db: Db<'_>, file: SourceFile) -> Arc<str> {
    if file.is_instance() { queries::arguments_symbol(db, file) } else { Arc::default() }
}

pub(crate) fn stable_key(db: Db<'_>, declaration: Declaration) -> StableKey<'_> {
    StableKey {
        path: declaration.file(db).path(db),
        file_arguments: arguments_key(db, declaration.file(db)),
        name: declaration_name(db, declaration),
        signature: declaration.signature(db),
        ordinal: declaration.ordinal(db),
        owner: declaration.owner(db).map(|owner| Box::new(stable_key(db, owner))),
    }
}

/// Constants, aliases and types with their needs as indices into the list, the aliases alone with `Needs::FirstNames`.
struct NeedsGraph {
    declarations: Vec<Declaration>,
    graph: Graph,
}

impl NeedsGraph {
    fn indexes(&self) -> Range<u32> {
        0..u32::try_from(self.declarations.len()).expect("a program has under 2^32 declarations")
    }

    /// The graph of what the files read whole declare and all it leads to; aliases alone with `Needs::FirstNames`.
    fn of_whole_files(db: Db<'_>, program: Program, needs: Needs) -> Self {
        let whole = program.files(db).iter().filter(|&&file| !queries::is_outlined(db, file));
        let declared = whole.flat_map(|&file| queries::declarations_placed(db, file));
        let is_listed = |kind: DeclarationKind| match kind {
            DeclarationKind::Alias => true,
            DeclarationKind::Constant | DeclarationKind::Type => needs == Needs::All,
            DeclarationKind::Function | DeclarationKind::Import | DeclarationKind::Tag | DeclarationKind::Clause => {
                false
            }
        };
        let gives_arguments = needs == Needs::All && queries::program_gives_arguments(db);
        let holds_needs = |placed: &PlacedDeclaration| {
            gives_arguments && placed.kind == DeclarationKind::Import && holds_arguments(db, placed.declaration)
        };
        let listed = declared.filter(|placed| is_listed(placed.kind) || holds_needs(placed));
        Self::build(db, listed.map(|placed| placed.declaration).collect(), needs)
    }

    /// The graph of `declarations` and all they lead to.
    fn build(db: Db<'_>, mut declarations: Vec<Declaration>, needs: Needs) -> Self {
        let mut indices: BTreeMap<u32, u32> =
            declarations.iter().zip(0..).map(|(&declaration, index)| (declaration_index(declaration), index)).collect();
        let (mut listed, mut starts) = (Vec::new(), vec![0]);
        let mut looked = 0;
        while let Some(&declaration) = declarations.get(looked) {
            for &need in needs_of(db, declaration, needs).iter() {
                let next = declarations.len() as u32;
                let index = *indices.entry(declaration_index(need)).or_insert(next);
                if index == next {
                    declarations.push(need);
                }
                listed.push(index);
            }
            starts.push(listed.len() as u32);
            looked += 1;
        }
        Self { declarations, graph: Graph { needs: listed, starts } }
    }

    fn needs_of(&self, index: u32) -> &[u32] {
        self.graph.needs_of(index)
    }

    fn knots(&self, members: &[u32]) -> Vec<Vec<u32>> {
        self.graph.knots(members)
    }

    /// What the declaration the graph was built from leads to and back from, itself alone where nothing leads back.
    fn knot_of_start(&self) -> Vec<u32> {
        let members: Vec<u32> = (0..self.declarations.len() as u32).collect();
        self.knots(&members).into_iter().find(|knot| knot.contains(&0)).unwrap_or_else(|| vec![0])
    }

    /// The shortest way from `start` through each of its uses back to it, within `members`: of two as short, the
    /// one whose first use that differs stands earlier.
    fn ways_back(&self, start: u32, members: &[u32]) -> Vec<Vec<(u32, u32)>> {
        let mut needed_by: BTreeMap<u32, Vec<u32>> = members.iter().map(|&member| (member, Vec::new())).collect();
        for &member in members {
            for need in self.needs_of(member) {
                if let Some(users) = needed_by.get_mut(need) {
                    users.push(member);
                }
            }
        }
        let mut distances: BTreeMap<u32, u32> = BTreeMap::from([(start, 0)]);
        let mut reached = VecDeque::from([start]);
        while let Some(at) = reached.pop_front() {
            for &user in &needed_by[&at] {
                if !distances.contains_key(&user) {
                    distances.insert(user, distances[&at] + 1);
                    reached.push_back(user);
                }
            }
        }
        let mut ways = Vec::new();
        for (place, first) in (0..).zip(self.needs_of(start)) {
            if !distances.contains_key(first) {
                continue;
            }
            let (mut way, mut at) = (vec![(start, place)], *first);
            while at != start {
                let nearer = distances[&at] - 1;
                let mut uses = (0..).zip(self.needs_of(at));
                let Some((place, &next)) = uses.find(|(_, next)| distances.get(next) == Some(&nearer)) else { break };
                way.push((at, place));
                at = next;
            }
            ways.push(way);
        }
        ways
    }

    /// The shortest way from `start` back to it within `members` with a use `is_needing` holds for, asked of who names
    /// and what is named: of two as short, the one whose first use that differs stands earlier. Where that way meets a
    /// declaration twice, it is the part between, which has such a use and may not pass `start`.
    fn way_back_through(
        &self,
        start: u32,
        members: &[u32],
        is_needing: impl Fn(u32, u32) -> bool,
    ) -> Option<Vec<(u32, u32)>> {
        /// A declaration the search came to, by which use of which other one.
        struct Reached {
            member: u32,
            has_passed: bool,
            user: usize,
            place: u32,
        }
        let members: BTreeSet<u32> = members.iter().copied().collect();
        // The first is `start`, its own user. A declaration is met twice at most, before and after such a use.
        let mut reached = vec![Reached { member: start, has_passed: false, user: 0, place: 0 }];
        let mut met = BTreeSet::from([(start, false)]);
        let mut looked = 0;
        let (last, place) = 'search: loop {
            let user = reached.get(looked)?;
            let (member, has_passed) = (user.member, user.has_passed);
            for (place, &need) in (0..).zip(self.needs_of(member)) {
                if !members.contains(&need) {
                    continue;
                }
                let has_passed = has_passed || is_needing(member, need);
                if need == start && has_passed {
                    break 'search (looked, place);
                }
                if met.insert((need, has_passed)) {
                    reached.push(Reached { member: need, has_passed, user: looked, place });
                }
            }
            looked += 1;
        };
        let mut way = vec![(reached[last].member, place)];
        let mut at = last;
        while at != 0 {
            let Reached { user, place, .. } = reached[at];
            way.push((reached[user].member, place));
            at = user;
        }
        way.reverse();
        while let Some(repeated) = repeated_part(&way) {
            way = way[repeated].to_vec();
        }
        Some(way)
    }
}

/// The part of a way from one of its declarations to where the way meets it again.
fn repeated_part(way: &[(u32, u32)]) -> Option<Range<usize>> {
    way.iter().enumerate().find_map(|(first, (member, _))| {
        let later = way[first + 1..].iter().position(|(other, _)| other == member)?;
        Some(first..first + 1 + later)
    })
}

/// `cycles`' body: of each set of declarations that need each other, the one with the smallest stable key starts a
/// cycle by each use through which it needs itself, the shortest way back, R-198; then what the others still are
/// without it. So each cycle is found once, whatever query met it first.
pub(crate) fn cycles_build(db: Db<'_>) -> Cycles {
    names_as_written(|| cycles_of(db, &NeedsGraph::of_whole_files(db, Program::get(db), Needs::All)))
}

/// `outlined_cycles`' body. The cycle's other declarations find the same one, since each leads to all of them.
pub(crate) fn outlined_cycles_build(db: Db<'_>, declaration: Declaration) -> Cycles {
    cycles_of(db, &NeedsGraph::build(db, vec![declaration], Needs::All))
}

fn cycles_of(db: Db<'_>, graph: &NeedsGraph) -> Cycles {
    let holds_parameters = !queries::parameter_files(db).is_empty();
    let key = |index: &u32| stable_key(db, graph.declarations[*index as usize]);
    let mut cycles = Cycles::new();
    let mut knots = graph.knots(&(0..graph.declarations.len() as u32).collect::<Vec<u32>>());
    while let Some(mut knot) = knots.pop() {
        // A `requires` has no check of its own to report from; the import that needs it has.
        let is_clause = |index: u32| {
            holds_parameters
                && declaration_kind(db, graph.declarations[index as usize]) == Some(DeclarationKind::Clause)
        };
        let Some(start) = knot.iter().copied().filter(|&member| !is_clause(member)).min_by_key(key) else { continue };
        let step = |(index, place): (u32, u32)| (graph.declarations[index as usize], place);
        let mut ways: Vec<Vec<Step>> = Vec::new();
        let mut reported = vec![start];
        let uses = if holds_parameters { declaration_uses(db, graph.declarations[start as usize]) } else { Vec::new() };
        let mut import_told: Option<Span> = None;
        for way in graph.ways_back(start, &knot) {
            let steps: Vec<Step> = way.iter().copied().map(step).collect();
            let through_type = way.iter().zip(&steps).filter(|&(_, &step)| needs_by_declared_type(db, step));
            let in_error: Vec<u32> = through_type.map(|(&(index, _), _)| index).collect();
            // A type in error has no length, whatever else in it leads back to it.
            let is_told = !ways.is_empty() && in_error.iter().any(|index| reported.contains(index));
            reported.extend(in_error);
            // `s.v` through an import that is on a cycle itself is one mistake, told at `s`.
            let first_use = steps.first().and_then(|&(_, place)| uses.get(place as usize));
            let is_behind_import =
                first_use.is_some_and(|(_, span)| import_told.is_some_and(|import| import.end + 1 == span.start));
            import_told = first_use.filter(|&&(need, _)| holds_arguments(db, need)).map(|&(_, span)| span);
            if !is_told && !is_behind_import {
                ways.push(steps);
            }
        }
        cycles.insert(declaration_index(graph.declarations[start as usize]), ways);
        knot.retain(|member| !reported.contains(member));
        knots.extend(graph.knots(&knot));
    }
    cycles
}

/// The import by which a cycle comes back to a declaration under other arguments, `const s := scope "ring"(.{ n = n + 1
/// });` in `ring.nl` for `pub const v: u64 = s.v;`: of several the one with the smallest stable key. `None` for a cycle
/// that stays under the same ones.
fn import_circled(db: Db<'_>, steps: &[Step]) -> Option<Declaration> {
    if !queries::program_gives_arguments(db) {
        return None;
    }
    let entered = steps.iter().filter_map(|&(step, place)| import_entered(db, step, place as usize));
    let entered: Vec<Declaration> = entered.collect();
    let is_changing = entered.iter().any(|&import| arguments_change(db, import));
    entered.into_iter().filter(|_| is_changing).min_by_key(|&import| stable_key(db, import))
}

/// The import with arguments through which a declaration's use of another, by its place, leads into the file it names.
fn import_entered(db: Db<'_>, user: Declaration, place: usize) -> Option<Declaration> {
    let uses = declaration_uses(db, user);
    let (need, mut span) = *uses.get(place)?;
    // A name of a path stands behind the `.` of the one before it.
    while let Some(&(before, before_span)) = uses.iter().find(|(_, before)| before.end + 1 == span.start) {
        if holds_arguments(db, before) {
            return Some(before);
        }
        span = before_span;
    }
    let is_of_scope_line =
        is_parameter_of_scope(db, need) || declaration_kind(db, need) == Some(DeclarationKind::Clause);
    let is_bound_by_import = queries::signature_syntax(db, user).is_some_and(|syntax| {
        let view = View::new(&syntax);
        ImportLiteral::read(user, &view).is_some_and(|literal| is_of_scope_line || !literal.holds(span))
    });
    if is_bound_by_import { statement_first(db, user) } else { None }
}

/// Whether an argument of an import is computed from a parameter of the scope line of its own file, so that it may be
/// another one each time the import is read under what it gave. One that passes a parameter on is not.
fn arguments_change(db: Db<'_>, import: Declaration) -> bool {
    let Some(syntax) = queries::signature_syntax(db, import) else { return false };
    let view = View::new(&syntax);
    let Some(literal) = ImportLiteral::read(import, &view) else { return false };
    let scope = Scope::of(db, import);
    let is_own_parameter = |named: Declaration| named.file(db) == import.file(db) && is_parameter_of_scope(db, named);
    literal.items().into_iter().any(|item| {
        let value = item_value(&view, item);
        let is_passed_on = match value[..] {
            [name] => scope.declaration_named(db, &view, name).is_some_and(is_own_parameter),
            _ => false,
        };
        let named = names_within(db, import, &view, value).into_iter().map(|(named, _)| named.written(db)).collect();
        !is_passed_on && NeedsGraph::build(db, named, Needs::All).declarations.into_iter().any(is_own_parameter)
    })
}

/// The imports, of files as written, that give what a cycle needs again under other arguments, each once.
pub(super) fn imports_circled(db: Db<'_>) -> Vec<Declaration> {
    // Only a file that has parameters and sets some can give arguments that follow from its own.
    if !queries::parameter_files(db).iter().any(|known| known.used.gives_arguments && known.used.takes_parameters) {
        return Vec::new();
    }
    let mut found: Vec<Declaration> = Vec::new();
    names_as_written(|| {
        for steps in queries::cycles(db).values().flatten() {
            let import = import_circled(db, steps).filter(|import| !found.contains(import));
            found.extend(import);
        }
    });
    found
}

/// Whether a step is a constant that needs the next in the type it declares, `const list: u8[count] = .{};`.
fn needs_by_declared_type(db: Db<'_>, (constant, place): Step) -> bool {
    let Some(syntax) = queries::signature_syntax(db, constant) else { return false };
    let view = View::new(&syntax);
    let Some(written) = view.declaration().and_then(|node| view.constant_type_written(node)) else { return false };
    if lang::is_type_name(view.text(written)) || declaration_kind(db, constant) != Some(DeclarationKind::Constant) {
        return false;
    }
    let place = declaration_uses(db, constant).get(place as usize).map(|&(_, span)| span);
    place.is_some_and(|place| view.span(written).start <= place.start && place.end <= view.span(written).end)
}

/// The names one error gives `declarations`, each under its scope, `panel.WIDTH`, where another file's among them has
/// the same name.
pub(crate) fn names_told_apart(db: Db<'_>, declarations: &[Declaration]) -> Vec<String> {
    let name_of = |declaration: &Declaration| declaration.name(db).0;
    let mut by_name: Vec<Declaration> = declarations.to_vec();
    by_name.sort_unstable_by_key(name_of);
    let name_told_apart = |declaration: &Declaration| {
        let name = declaration_name(db, *declaration);
        let file = declaration.file(db);
        let first = by_name.partition_point(|other| name_of(other) < name_of(declaration));
        let mut of_the_name = by_name[first..].iter().take_while(|other| name_of(other) == name_of(declaration));
        match of_the_name.any(|other| other.file(db) != file) {
            true => format!("{}.{name}", scope_name(db, file)),
            false => name.to_owned(),
        }
    };
    declarations.iter().map(name_told_apart).collect()
}

/// How an error names the steps of a cycle.
fn step_texts(db: Db<'_>, steps: &[Declaration]) -> Vec<String> {
    let tagged = |step: Declaration| step.owner(db).filter(|_| is_tag(db, step));
    let named: Vec<Declaration> = steps.iter().map(|&step| tagged(step).unwrap_or(step)).collect();
    let names = names_told_apart(db, &named).into_iter();
    let step_text = |(&step, name): (&Declaration, String)| match tagged(step) {
        Some(_) => format!("the tag of `{name}`"),
        None if declaration_name(db, step) == ENTRY_NAME
            && declaration_kind(db, step) == Some(DeclarationKind::Clause) =>
        {
            format!("the `requires` of `{}`", scope_name(db, step.file(db)))
        }
        None => format!("`{name}`"),
    };
    steps.iter().zip(names).map(step_text).collect()
}

/// A cycle's error, reported for its first step: the primary span is the use through which that one needs the next,
/// each other step's use a secondary one.
fn cycle_diagnostic(db: Db<'_>, reporter: Declaration, steps: &[Step], needs_followed: Needs) -> Diagnostic {
    let uses_of = |step: Declaration| match needs_followed {
        Needs::Named => declaration_names(db, step),
        Needs::NamedAndTags => declaration_names_and_tags(db, step),
        Needs::All | Needs::FirstNames => declaration_uses(db, step),
    };
    let mut spans = Vec::with_capacity(steps.len());
    let mut named: Vec<Declaration> = steps.iter().map(|&(step, _)| step).collect();
    // For each step the place in `named` of a constant that stands between it and the next.
    let mut constants = Vec::with_capacity(steps.len());
    for (&(step, place), &(next, _)) in steps.iter().zip(steps.iter().cycle().skip(1)) {
        let uses = uses_of(step);
        let span = uses.get(place as usize).map(|&(_, span)| span);
        // What a constant's type holds is needed where the constant is named.
        let is_constant = |&(named, at): &Use| {
            Some(at) == span && named != next && declaration_kind(db, named) == Some(DeclarationKind::Constant)
        };
        let constant = uses.iter().take(place as usize).find(|&named| is_constant(named));
        constants.push(constant.map(|_| named.len()));
        named.extend(constant.map(|&(constant, _)| constant));
        spans.push(span);
    }
    let names = step_texts(db, &named);
    let need_text = |(index, constant): (usize, &Option<usize>)| {
        let next = &names[(index + 1) % steps.len()];
        let between = constant.map_or(String::new(), |place| format!("{0}, {0} needs ", names[place]));
        format!("{} needs {between}{next}", names[index])
    };
    let needs: Vec<String> = constants.iter().enumerate().map(need_text).collect();
    let message = format!("{} needs itself to be computed: {}", names[0], needs.join(", "));
    let mut error = Diagnostic::error(Code::NeedsItself, message);
    for (index, ((&(step, _), need), span)) in steps.iter().zip(&needs).zip(spans).enumerate() {
        let Some(span) = span else { continue };
        // The reporter's own copy is the one that the diagnostic is reported for.
        error = match index {
            0 if step == reporter => error.with_primary(Span { file: FileId(0), ..span }, format!("{need} here")),
            0 => error.with_primary(span, format!("{need} here")),
            _ => error.with_secondary(span, format!("{need} here")),
        };
    }
    if steps.iter().all(|&(step, _)| declaration_kind(db, step) == Some(DeclarationKind::Type)) {
        return error.with_note("a field holds its type's bytes; a pointer to the type, `*T`, needs none of them");
    }
    if needs_followed == Needs::NamedAndTags && steps.iter().any(|&(step, _)| is_tag(db, step)) {
        return error.with_note("`meta.tag_find` reads the tags before the type it is given");
    }
    error
}

// ------------------------------------------------------------------------------------------------------------ symbols

/// The program's files by scope path, R-025: the first by path where several have one, those others in `taken`, in path
/// order. `takes_members` says that one that is not the toolchain's has a path below that of `std` or `language`, where a
/// type's members have their symbols: `std.parts.Point.nl` beside `std/parts.nl`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct ScopePaths {
    pub(crate) files: BTreeMap<String, SourceFile>,
    taken: Vec<ScopePathTaken>,
    pub(crate) takes_members: bool,
}

/// A file whose scope path is that of `first`, an earlier one by path.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct ScopePathTaken {
    file: SourceFile,
    first: SourceFile,
}
const _: () = assert!(size_of::<ScopePathTaken>() == 16);

/// `scope_paths`' body.
pub(crate) fn scope_paths_build(db: Db<'_>) -> ScopePaths {
    let mut paths = ScopePaths::default();
    for &file in program_files(db) {
        let path = scope_path(db, file);
        paths.takes_members |=
            (path.starts_with("std.") || path.starts_with("language.")) && !super::file_is_std(db, file);
        let first = *paths.files.entry(path.into_owned()).or_insert(file);
        if first != file {
            paths.taken.push(ScopePathTaken { file, first });
        }
    }
    paths
}

/// The error of a file whose scope path, R-025, an earlier file by path has, `a/b.c.nl` beside `a/b/c.nl`: their
/// functions would share symbols and their code an object. Positions are absolute. Where each file of the program has a
/// path of its own, none is built again for the file.
pub(crate) fn scope_path_diagnostics(db: Db<'_>, file: SourceFile) -> Option<Diagnostic> {
    let first = queries::scope_paths(db).taken.iter().find(|taken| taken.file == file)?.first;
    let path = scope_path(db, file);
    let stated = |id: FileId, file: SourceFile| {
        let [start, end] = queries::file_head(db, file).scope_name_span;
        Span::new(id, start, end)
    };
    let message = format!("the scope of `{}` is `{path}`, as another file's is", file.path(db).display());
    let error = Diagnostic::error(Code::SymbolTaken, message)
        .with_primary(stated(FileId(0), file), "stated here")
        .with_secondary(stated(queries::file_id(first), first), "and here")
        .with_note("a `/` of a path is a `.` of its symbols, so a file's name holds none before `.nl`");
    Some(error)
}

/// The errors of a file's type members, `const shape.area := ...`, that have the symbol of a declaration of the file
/// `shape.nl` in the directory of the file's own name, R-025, position-free. A function's holds its signature, so one
/// of another signature is no second one of it.
fn member_diagnostics(db: Db<'_>, file: SourceFile, names: &DeclarationTable) -> Vec<Diagnostic> {
    let taken = |declaration: Declaration| {
        let name = member_name(db, declaration)?;
        let (owner, member) = name.rsplit_once('.')?;
        let path = format!("{}.{owner}", scope_path(db, file));
        let other = *queries::scope_paths(db).files.get(&path)?;
        // A function of C has C's symbol, R-057.
        let told = |declaration: Declaration| {
            let signature = queries::declaration_signature(db, declaration);
            let is_c = |function: &FunctionSignature| matches!(function.implementation, Implementation::CImport { .. });
            signature_told(db, declaration).filter(|_| !signature.function().is_some_and(is_c))
        };
        let own = told(declaration)?;
        let named = Named::find(db, other, member, false)?;
        let same = named.entries().find(|entry| told(entry.declaration).as_ref() == Some(&own))?;
        let message = format!("`{name}` has the symbol of `{member}` in `{path}`");
        let error = Diagnostic::error(Code::SymbolTaken, message)
            .with_primary(declaration_name_span(db, declaration)?, "declared here");
        Some(error.with_secondary(declaration_name_span(db, same.declaration)?, "and here"))
    };
    names.members.iter().filter_map(|&position| taken(names.ordered(position as usize).declaration)).collect()
}
