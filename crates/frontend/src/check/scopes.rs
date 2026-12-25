//! Scopes and what is wrong between their declarations: the scope an import names and the scopes a directory holds,
//! R-021, a name a scope binds twice or takes from the prelude, R-210, the constants and types that need themselves or
//! too many others in a row, R-198, and two declarations of one symbol, R-025. Each problem is one diagnostic naming
//! every declaration it is about.

use std::cell::LazyCell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use super::clauses::evaluated_nodes;
use super::enums::enum_name_taken;
use super::names::{
    Named, OwnMembers, Scope, first_names, import_split, member_name, member_owner, path_names, path_texts, path_walk,
    scope_bound, target_walk, type_members,
};
use super::operators::attached_named;
use super::signatures::{names_function_type, string_value};
use super::tags::declaration_tags;
use super::{
    Db, Found, FunctionSignature, Implementation, NEEDS_MAX, SignatureKind, Type, TypeArgument, View, binding_spans,
    declaration_kind, declaration_name_span, declaration_table, file_at, is_held_constant, layout, marks, prelude,
    program_files, scope_path,
};
use crate::database::{
    self as queries, BodySummary, Declaration, DeclarationKind, DeclarationSyntax, DeclarationTable, DirectoryEntry,
    DirectoryTable, Instance, LITERAL_NAME, NameEntry, Program, ScopeTarget, SourceDirectory, SourceFile, SyntaxFault,
    declaration_file_id, declaration_index, declaration_name,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::interpret::Cause;
use crate::lang::{self, Primitive};
use crate::loader::{self, INDEX_FILE};
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree};

// --------------------------------------------------------------------------------------------- imports and directories

/// The scope an import's path names, `None` when it names nothing of the program, which the loader reports.
pub(crate) fn import_scope(db: Db<'_>, text: &str) -> Option<ScopeTarget> {
    queries::import_scope(db, Program::get(db), text.to_owned())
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

/// The other files a file imports directly, R-222, each once and in the order of its imports.
#[derive(Default)]
pub(crate) struct ImportedFiles {
    pub files: Vec<SourceFile>,
    /// Whether an import names no scope of the program, which is an error of its own.
    pub incomplete: bool,
}

/// What a file's imports and its scope patterns over an import name, R-021.
pub(crate) fn imported_files(db: Db<'_>, file: SourceFile) -> ImportedFiles {
    let mut imported = ImportedFiles::default();
    for target in import_targets(db, file) {
        match target {
            Some(ScopeTarget::File(target)) if target != file && !imported.files.contains(&target) => {
                imported.files.push(target);
            }
            // A directory's scope holds scopes alone.
            Some(_) => {}
            None => imported.incomplete = true,
        }
    }
    imported
}

/// What each import of a file names, `None` for one that names no scope of the program.
fn import_targets(db: Db<'_>, file: SourceFile) -> Vec<Option<ScopeTarget>> {
    let pattern_target = |target: &str| import_split(target).map(|(path, bound)| pattern_scope(db, path, bound));
    // An outlined file is not read whole for its imports.
    if let Some(outline) = queries::file_outline(db, file) {
        let imports = queries::outlined_imports(db, file, &outline).into_iter();
        // One that does not parse names no scope either.
        return imports.filter_map(|import| import.map_or(Some(None), |target| pattern_target(&target))).collect();
    }
    let names = queries::scope_declarations(db, file);
    let targets = names.entries.iter().filter_map(|entry| match entry.kind {
        DeclarationKind::Import => Some(scope_bound(db, entry).flatten()),
        DeclarationKind::Alias => pattern_target(names.text_of(entry.target)),
        _ => None,
    });
    targets.collect()
}

/// The scope a name of a pattern over `scope "path"` imports: `.{ io = .{ println } }` over a directory's scope is as
/// `scope "std/io"`. The names of a file are its symbols, and a scope it binds itself is the import of that file alone.
fn pattern_scope<'name>(db: Db<'_>, path: &str, names: impl Iterator<Item = &'name str>) -> Option<ScopeTarget> {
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
        let found = type_members(db, owner, name, &|alias| Some(queries::alias_target(db, alias)));
        let Ok(OwnMembers { table, positions }) = found else { continue };
        // Each member is one name of the type's, whichever of its aliases a declaration writes. Their positions are the
        // table's of the scope that declares the type, which may be another than `names`.
        let mut attached = positions.iter().map(|&member| table.ordered(member as usize));
        let is_attached_there = attached.clone().any(|member| member.declaration == entry.declaration);
        let Some(first) = attached.find(|member| !member.faulty) else { continue };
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

/// The error of a declaration after the first of its name, `None` for an overload of a function.
fn twice_error(db: Db<'_>, first: &NameEntry, entry: &NameEntry) -> Option<Diagnostic> {
    if entry.kind == DeclarationKind::Function && first.kind == DeclarationKind::Function {
        return None;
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
type Use = (Declaration, Span);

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

/// The types that the fields of a struct or the variants of a union, `value`, write by value, in source order.
fn members_written(view: &View<'_>, value: NodeIndex) -> Vec<NodeIndex> {
    let members = view.slot(value, 2).map(|list| view.children(list)).unwrap_or_default();
    let fields = members.into_iter().filter_map(|member| view.unmarked(member));
    let fields = fields.filter(|&member| view.kind(member) == NodeKind::Field);
    fields.filter_map(|field| view.slot(field, 1)).collect()
}

/// What an instance `Generic(A, B)` holds by value: the generic itself, and each argument that it holds one of.
fn generic_held_parts(db: Db<'_>, scope: Scope, view: &View<'_>, instance: NodeIndex) -> Option<Vec<NodeIndex>> {
    let callee = view.slot(instance, 0)?;
    let path = path_names(view, callee)?;
    let mut parts = vec![callee];
    let Some(generic) = path_walk(db, scope, &path_texts(&path)).found.declaration() else { return Some(parts) };
    let held = held_parameters(db, generic);
    let arguments = view.slot(instance, 1).map(|list| view.children(list)).unwrap_or_default();
    for (index, argument) in arguments.into_iter().enumerate() {
        if held.contains(&(index as u32)) {
            parts.push(argument);
        }
    }
    Some(parts)
}

/// The compile time parameters whose types a value of the generic holds by value, by index: read from the syntax of the
/// generic and of those it holds, since the search for needs asks this, and a signature may ask for that search. Each
/// type written in one is looked at once, however the generics hold each other.
fn held_parameters(db: Db<'_>, generic: Declaration) -> BTreeSet<u32> {
    let mut search = HeldSearch::default();
    let first = search.generic_open(db, generic);
    while let Some(part) = search.open.pop() {
        search.part_look(db, part);
    }
    let of_first = search.held.into_iter().filter(|held| held.generic == first);
    of_first.map(|held| held.parameter).collect()
}

/// A search for what generics hold by value, `held_parameters`. An argument given for a parameter that is not known to
/// be held stands in `waiting` until it is.
#[derive(Default)]
struct HeldSearch {
    generics: Vec<GenericSyntax>,
    generic_by_declaration: BTreeMap<u32, u32>,
    open: Vec<HeldPart>,
    held: BTreeSet<HeldParameter>,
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

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct HeldParameter {
    generic: u32,
    parameter: u32,
}

impl HeldSearch {
    /// The index of a generic, whose members are open from the first time it is met.
    fn generic_open(&mut self, db: Db<'_>, declaration: Declaration) -> u32 {
        let next = u32::try_from(self.generics.len()).expect("declarations have u32 indices");
        let generic = *self.generic_by_declaration.entry(declaration_index(declaration)).or_insert(next);
        if generic != next {
            return generic;
        }
        let syntax = queries::signature_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None);
        if let Some(syntax) = &syntax {
            let view = View::new(syntax);
            let members = generic_value(&view).map(|value| members_written(&view, value)).unwrap_or_default();
            self.open.extend(members.into_iter().map(|written| HeldPart { generic, written }));
            if is_storage(&view) {
                self.held.insert(HeldParameter { generic, parameter: STORAGE_ELEMENT });
            }
        }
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
            self.held.insert(held);
            self.open.extend(self.waiting.remove(&held).unwrap_or_default());
        }
    }

    /// Opens each argument of an instance that its generic holds; any other waits until that is known.
    fn instance_look(&mut self, db: Db<'_>, view: &View<'_>, scope: Scope, instance: HeldPart) {
        let path = view.slot(instance.written, 0).and_then(|callee| path_names(view, callee));
        let Some(path) = path.filter(|path| !scope.is_function_parameter(db, path[0].text)) else { return };
        let Some(callee) = path_walk(db, scope, &path_texts(&path)).found.declaration() else { return };
        let generic = self.generic_open(db, callee);
        let arguments = view.slot(instance.written, 1).map(|list| view.children(list)).unwrap_or_default();
        for (parameter, written) in (0..).zip(arguments) {
            let argument = HeldPart { written, ..instance };
            let asked = HeldParameter { generic, parameter };
            match self.held.contains(&asked) {
                true => self.open.push(argument),
                false => self.waiting.entry(asked).or_default().push(argument),
            }
        }
    }
}

/// The parameter of `meta.storage(T, count)` whose values it is room for, R-277.
const STORAGE_ELEMENT: u32 = 0;

/// Whether the declaration is `meta.storage`, the one generic type that holds an argument and writes no members.
fn is_storage(view: &View<'_>) -> bool {
    marks(view).iter().filter(|mark| mark.name == "intrinsic").any(|mark| {
        let name = mark.arguments.first().and_then(|&argument| string_value(view, argument));
        name.and_then(|name| Primitive::parse(&name)) == Some(Primitive::Storage)
    })
}

/// The struct or union that a generic's declaration writes.
fn generic_value(view: &View<'_>) -> Option<NodeIndex> {
    let value = view.slot(view.declaration()?, 2)?;
    matches!(view.kind(value), NodeKind::Struct | NodeKind::Union).then_some(value)
}

/// The compile time parameter of the generic of `view` that a type names, by index.
fn parameter_named(view: &View<'_>, written: NodeIndex) -> Option<u32> {
    let path = path_names(view, written)?;
    let [named] = &path[..] else { return None };
    let parameters = view.children(view.slot(generic_value(view)?, 0)?);
    let is_named =
        |parameter: NodeIndex| view.slot(parameter, 0).is_some_and(|name| view.token_text(name) == named.text);
    (0..).zip(parameters).find(|&(_, parameter)| is_named(parameter)).map(|(index, _)| index)
}

/// The declarations a constant's value or a type's layout needs, in source order, each once: the names of an alias's
/// path or of a constant's value, and the types a struct's fields or a union's variants hold by value, R-198. A
/// constant that names a function type needs the constants in it.
fn declaration_uses(db: Db<'_>, declaration: Declaration) -> Vec<Use> {
    let syntax = queries::signature_syntax(db, declaration).filter(|syntax| syntax.fault == SyntaxFault::None);
    let Some(syntax) = syntax else { return Vec::new() };
    let view = View::new(&syntax);
    let scope = Scope::of(db, declaration);
    let names = declaration_table(db, declaration);
    let entry = names.entry(declaration_name(db, declaration), declaration);
    let Some((entry, node)) = entry.zip(view.declaration()) else { return Vec::new() };
    let mut uses: Vec<Use> = Vec::new();
    // A name another follows is needed for what it is alone, so a type's own needs are none of the path's.
    let is_type = |step: Declaration| match declaration_kind(db, step) {
        Some(DeclarationKind::Alias) => queries::alias_target(db, step)
            .declaration()
            .is_some_and(|target| declaration_kind(db, target) == Some(DeclarationKind::Type)),
        kind => kind == Some(DeclarationKind::Type),
    };
    let mut add = |steps: Vec<Option<Declaration>>, spans: Vec<Span>| {
        let last = spans.len().saturating_sub(1);
        for (index, (step, span)) in steps.into_iter().zip(spans).enumerate() {
            let step = step.filter(|step| uses.iter().all(|(known, _)| known != step));
            if let Some(step) = step.filter(|&step| index == last || !is_type(step)) {
                uses.push((step, Span { file: declaration_file_id(declaration), ..span }));
            }
        }
    };
    let mut path_add = |node: NodeIndex| {
        if let Some(path) = path_names(&view, node) {
            let spans = path.iter().map(|name| name.span).collect();
            add(path_walk(db, scope, &path_texts(&path)).steps, spans);
        }
    };
    let value = view.slot(node, 2);
    match entry.kind {
        DeclarationKind::Alias => {
            let spans = binding_spans(db, &view, node, declaration).map_or(Vec::new(), |binding| binding.path);
            add(target_walk(db, scope, names.text_of(entry.target)).steps, spans);
        }
        DeclarationKind::Constant => {
            let has_type = view.slot(node, 1).is_some();
            let paths = match value {
                None => Vec::new(),
                Some(value) if view.kind(value) == NodeKind::Function => {
                    constants_in_function_type(db, &view, scope, value)
                }
                Some(value) => signature_paths(&view, value, has_type),
            };
            paths.into_iter().for_each(&mut path_add);
        }
        DeclarationKind::Type => {
            let mut held = value.map(|value| members_written(&view, value)).unwrap_or_default();
            held.reverse();
            while let Some(written) = held.pop() {
                let parts = match view.kind(written) {
                    NodeKind::Call => generic_held_parts(db, scope, &view, written),
                    _ => held_parts(&view, written),
                };
                match parts {
                    Some(parts) => held.extend(parts.into_iter().rev()),
                    None => path_add(written),
                }
            }
        }
        DeclarationKind::Function | DeclarationKind::Import | DeclarationKind::Tag => {}
    }
    uses
}

/// Every declaration of the program that a declaration names in its signature, a constant's value, a tag's or a
/// function's body, each once: all that its check may read, and some it does not, as a type behind a pointer. A constant
/// or a function that its body declares, a literal among them, is one of these where it stands, and what that names is
/// its own.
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
    names_within(db, declaration, &view, open)
}

/// `declaration_names`' of the entries of a function's `requires` that a call evaluates, R-084.
fn clause_names(db: Db<'_>, function: Declaration) -> Vec<Declaration> {
    let Some(syntax) = queries::declaration_syntax(db, function) else { return Vec::new() };
    let view = View::new(&syntax);
    let nodes = evaluated_nodes(db, function, &view);
    names_within(db, function, &view, nodes).into_iter().map(|(named, _)| named).collect()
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
        let callee = path.and_then(|path| path_walk(db, scope, &path_texts(&path)).found.declaration());
        let signature = callee.and_then(|callee| queries::declaration_signature_or_phase(db, callee).ok());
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
        // A literal names the compile time parameters of the function around it, which are no declarations.
        if scope.is_function_parameter(db, path[0].text) {
            return found;
        }
        let walk = path_walk(db, scope, &path_texts(&path));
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
    uses.extend(declaration_tags(db, declaration).into_iter().filter_map(|tag| Some((tag, tag_span(db, tag)?))));
    uses
}

/// The paths of a constant's value that its signature reads, in source order. Without a declared type its type is its
/// value's, so those are every path in it. With one they are the names operators may fold over, R-261; what the rest of
/// the value needs is found when it is evaluated, R-070.
fn signature_paths(view: &View<'_>, value: NodeIndex, has_type: bool) -> Vec<NodeIndex> {
    // A value that is a path binds no names of its own.
    if path_names(view, value).is_some() {
        return vec![value];
    }
    let own_names = LazyCell::new(|| queries::value_names(view.tree, value));
    let is_own = |path: NodeIndex| {
        let first = queries::path_tokens(view.tree, path).and_then(|names| names.first().copied());
        first.is_some_and(|token| own_names.iter().any(|name| name.names(view.tree, view.source, token)))
    };
    let mut paths = Vec::new();
    let mut open = vec![value];
    while let Some(node) = open.pop() {
        // A name inside a longer path is the path's.
        if path_names(view, node).is_some() {
            if !is_own(node) {
                paths.push(node);
            }
            continue;
        }
        let is_read = match view.kind(node) {
            NodeKind::Paren | NodeKind::Chain => true,
            // Its body is checked apart from the value it is part of.
            NodeKind::Function => false,
            _ => !has_type,
        };
        if !is_read {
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

/// The paths in a function type that name constants, which its type is built of; a declared type it names by its
/// declaration alone.
fn constants_in_function_type(db: Db<'_>, view: &View<'_>, scope: Scope, function_type: NodeIndex) -> Vec<NodeIndex> {
    let mut paths = Vec::new();
    let mut open = vec![function_type];
    while let Some(node) = open.pop() {
        if view.kind(node) == NodeKind::Parameter {
            // A parameter without a name stands as its type alone.
            open.extend(view.slot(node, 1).or_else(|| view.slot(node, 0)));
            continue;
        }
        let Some(path) = path_names(view, node) else {
            open.extend(view.children(node).into_iter().rev());
            continue;
        };
        let named = path_walk(db, scope, &path_texts(&path)).found.declaration();
        if named.is_some_and(|named| declaration_kind(db, named) == Some(DeclarationKind::Constant)) {
            paths.push(node);
        }
    }
    paths
}

/// `declaration_needs`' body.
pub(crate) fn declaration_needs_build(db: Db<'_>, declaration: Declaration) -> Vec<Declaration> {
    match declaration_kind(db, declaration) {
        Some(DeclarationKind::Alias | DeclarationKind::Constant | DeclarationKind::Type) => {
            declaration_uses(db, declaration).into_iter().map(|(step, _)| step).collect()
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

fn needs_of(db: Db<'_>, declaration: Declaration, needs: Needs) -> Arc<Vec<Declaration>> {
    match needs {
        Needs::All => queries::declaration_needs(db, declaration),
        Needs::FirstNames if declaration_kind(db, declaration) == Some(DeclarationKind::Alias) => {
            Arc::new(first_names(db, declaration))
        }
        Needs::FirstNames => Arc::default(),
        Needs::Named => Arc::new(declaration_names(db, declaration).into_iter().map(|(step, _)| step).collect()),
        Needs::NamedAndTags => {
            Arc::new(declaration_names_and_tags(db, declaration).into_iter().map(|(step, _)| step).collect())
        }
    }
}

/// `needs_past`' body: a declaration's run is one longer than the longest of what it needs, each found once, and what a
/// cycle keeps waiting has no end.
pub(crate) fn needs_past_build(db: Db<'_>, program: Program, needs: Needs) -> BTreeSet<u32> {
    runs_past(&NeedsGraph::of_whole_files(db, program, needs))
}

/// The declarations of a graph whose runs are longer than `NEEDS_MAX`.
fn runs_past(graph: &NeedsGraph) -> BTreeSet<u32> {
    let count = graph.declarations.len();
    let mut users: Vec<(u32, u32)> = Vec::with_capacity(graph.needs.len());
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

/// Which part of a declaration is read.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum PartRead {
    /// All of a constant or a type, a function with its body.
    Whole,
    /// What `declaration_signature` reads: a function's parameters and result, a constant's type or else its value.
    Signature,
}

/// The counts that the check and the bytecode of an instance may read before any of it runs, in no order of theirs: the
/// constants that stand as a size or an argument of a type in its text, in the signatures its text names and in the
/// types it names. It asks for no signature, which would read the counts itself, so it only foresees: a count it does
/// not find is read all the same, within the query that needs it, and one it finds may never be read.
pub(crate) fn counts_read(db: Db<'_>, instance: Instance) -> Vec<Declaration> {
    let mut search = CountsSearch { db, looked: BTreeSet::new(), open: Vec::new(), counts: Vec::new() };
    search.part_open(instance.declaration(db), PartRead::Whole);
    for &argument in instance.arguments(db) {
        search.argument_open(argument);
    }
    while let Some((declaration, part)) = search.open.pop() {
        search.part_look(declaration, part);
    }
    search.counts
}

struct CountsSearch<'search> {
    db: Db<'search>,
    looked: BTreeSet<(u32, PartRead)>,
    open: Vec<(Declaration, PartRead)>,
    counts: Vec<Declaration>,
}

impl CountsSearch<'_> {
    fn part_open(&mut self, declaration: Declaration, part: PartRead) {
        // No declaration of `std` reads a constant of the program.
        if !queries::is_outlined(self.db, declaration.file(self.db))
            && self.looked.insert((declaration_index(declaration), part))
        {
            self.open.push((declaration, part));
        }
    }

    /// Opens the declared types within an argument of the instance.
    fn argument_open(&mut self, argument: Type) {
        if let Some((declaration, _)) = argument.as_declared(self.db) {
            self.part_open(declaration, PartRead::Whole);
        }
        for part in argument.parts(self.db) {
            self.argument_open(part);
        }
    }

    fn part_look(&mut self, declaration: Declaration, part: PartRead) {
        let syntax = queries::declaration_syntax(self.db, declaration);
        let Some(syntax) = syntax.filter(|syntax| syntax.fault == SyntaxFault::None) else { return };
        let view = View::new(&syntax);
        let Some(declared) = view.declaration() else { return };
        let (written, value) = (view.slot(declared, 1), view.slot(declared, 2));
        let function = value.filter(|&value| view.kind(value) == NodeKind::Function);
        let mut nodes: Vec<NodeIndex> = match (part, function) {
            (PartRead::Whole, Some(function)) => view.children(function),
            (PartRead::Signature, Some(function)) => signature_nodes(&view, function),
            (PartRead::Whole, None) => [written, value].into_iter().flatten().collect(),
            (PartRead::Signature, None) => written.or(value).into_iter().collect(),
        };
        let body = queries::body_summary(self.db, declaration);
        while let Some(node) = nodes.pop() {
            if let Some((inner, _)) = declared_in_body(&view, &body, node).filter(|&(inner, _)| inner != declaration) {
                self.part_open(inner, PartRead::Signature);
                continue;
            }
            self.node_look(&view, declaration, node);
            match view.kind(node) {
                NodeKind::Function => nodes.extend(signature_nodes(&view, node)),
                _ => nodes.extend(view.children(node)),
            }
        }
    }

    fn node_look(&mut self, view: &View<'_>, declaration: Declaration, node: NodeIndex) {
        match view.kind(node) {
            NodeKind::Index | NodeKind::Call => self.sizes_look(view, declaration, node),
            NodeKind::Identifier | NodeKind::Member => {
                for (found, _) in declarations_found(self.db, view, Scope::of(self.db, declaration), node) {
                    let is_type = declaration_kind(self.db, found) == Some(DeclarationKind::Type);
                    self.part_open(found, if is_type { PartRead::Whole } else { PartRead::Signature });
                }
            }
            _ => {}
        }
    }

    /// Takes the constants among the sizes of `T[a, b]` and the arguments of `T(a, b)`.
    fn sizes_look(&mut self, view: &View<'_>, declaration: Declaration, node: NodeIndex) {
        let Some(sizes) = view.slot(node, 1).filter(|_| self.is_type_node(view, declaration, node)) else { return };
        let mut open = view.children(sizes);
        while let Some(size) = open.pop() {
            match view.kind(size) {
                NodeKind::Chain | NodeKind::Paren => open.extend(view.children(size)),
                NodeKind::Identifier | NodeKind::Member => {
                    for (found, _) in declarations_found(self.db, view, Scope::of(self.db, declaration), size) {
                        let is_constant = declaration_kind(self.db, found) == Some(DeclarationKind::Constant);
                        if is_constant && found.owner(self.db).is_none() && !self.counts.contains(&found) {
                            self.counts.push(found);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Whether `T[...]` or `T(...)` starts from the name of a type.
    fn is_type_node(&self, view: &View<'_>, declaration: Declaration, node: NodeIndex) -> bool {
        let mut start = node;
        while matches!(view.kind(start), NodeKind::Index | NodeKind::Call | NodeKind::Paren) {
            let Some(inner) = view.slot(start, 0) else { return false };
            start = inner;
        }
        let Some(path) = path_names(view, start) else { return false };
        match path_walk(self.db, Scope::of(self.db, declaration), &path_texts(&path)).found {
            Found::Scalar(_) | Found::Lanes(_) => true,
            Found::Declarations(named) => declaration_kind(self.db, named.first()) == Some(DeclarationKind::Type),
            _ => false,
        }
    }
}

/// The parameters and the result of a function literal.
fn signature_nodes(view: &View<'_>, function: NodeIndex) -> Vec<NodeIndex> {
    [view.slot(function, 1), view.slot(function, 2)].into_iter().flatten().collect()
}

/// Whether more than `NEEDS_MAX` needs follow each other from the declaration on, as they do without end before a
/// cycle. The answer depends on the declarations alone, never on the query that asks.
pub(super) fn needs_run_past(db: Db<'_>, declaration: Declaration, needs: Needs) -> bool {
    if needs_end_near(db, declaration, needs) {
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

/// The errors of a declaration `needs_too_long` holds for: the cycles that start at it and, where each of its own needs
/// is still computed, that it is the first one too far. Any other says nothing: what it needs is the error.
pub(super) fn needs_diagnostics(db: Db<'_>, declaration: Declaration) -> Vec<Diagnostic> {
    let cycles = match queries::is_outlined(db, declaration.file(db)) {
        true => queries::outlined_cycles(db, declaration),
        false => queries::cycles(db),
    };
    let own = cycles.get(&declaration_index(declaration)).map(Vec::as_slice).unwrap_or_default();
    let reported = own.iter().map(|steps| cycle_diagnostic(db, declaration, steps, Needs::All));
    let mut diagnostics: Vec<Diagnostic> = reported.collect();
    let is_first = !queries::declaration_needs(db, declaration).iter().any(|&step| queries::needs_too_long(db, step));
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
        queries::salsa_ask(|| queries::body_check_or_phase(db, instance)).is_ok_and(|body| body.is_cyclic)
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
    let name = step_text(db, declaration);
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
    let signature = queries::salsa_ask(|| queries::declaration_signature_or_phase(db, constant));
    if !signature.is_ok_and(|signature| signature.constant().is_some()) {
        return false;
    }
    let evaluation = queries::salsa_ask(|| queries::constant_value_or_phase(db, Instance::of(db, constant)));
    evaluation.is_ok_and(|evaluation| {
        evaluation.outcome.as_ref().is_err_and(|failure| matches!(failure.cause, Cause::NeedsItself))
    })
}

/// What orders declarations the same way whatever query asks.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct StableKey<'db> {
    path: &'db Path,
    name: &'db str,
    signature: u128,
    ordinal: u32,
    /// The key of the declaration it stands in, which alone tells the tags of two declarations apart.
    owner: Option<Box<StableKey<'db>>>,
}

fn stable_key(db: Db<'_>, declaration: Declaration) -> StableKey<'_> {
    StableKey {
        path: declaration.file(db).path(db),
        name: declaration_name(db, declaration),
        signature: declaration.signature(db),
        ordinal: declaration.ordinal(db),
        owner: declaration.owner(db).map(|owner| Box::new(stable_key(db, owner))),
    }
}

/// Constants, aliases and types with their needs as indices into the list, the aliases alone with `Needs::FirstNames`.
struct NeedsGraph {
    declarations: Vec<Declaration>,
    /// The needs of declaration `i` are `needs[starts[i]..starts[i + 1]]`.
    needs: Vec<u32>,
    starts: Vec<u32>,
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
            _ => false,
        };
        let listed = declared.filter(|placed| is_listed(placed.kind));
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
        Self { declarations, needs: listed, starts }
    }

    fn needs_of(&self, index: u32) -> &[u32] {
        &self.needs[self.starts[index as usize] as usize..self.starts[index as usize + 1] as usize]
    }

    /// The sets of `members`, more than one or one that needs itself, whose every member needs every other through
    /// members alone: Tarjan's search, each need looked at once, on a stack of its own.
    fn knots(&self, members: &[u32]) -> Vec<Vec<u32>> {
        #[derive(Clone, Copy)]
        struct Visit {
            /// The order it was met in, 0 before.
            met: u32,
            /// The earliest met it leads back to.
            low: u32,
            is_open: bool,
        }
        let mut visits: BTreeMap<u32, Visit> =
            members.iter().map(|&member| (member, Visit { met: 0, low: 0, is_open: false })).collect();
        let (mut knots, mut open, mut count) = (Vec::new(), Vec::new(), 0);
        for &root in members {
            if visits[&root].met != 0 {
                continue;
            }
            // Each declaration on the way and how many of its needs were looked at.
            let mut way: Vec<(u32, usize)> = vec![(root, 0)];
            while let Some((at, looked)) = way.last_mut() {
                let at = *at;
                if *looked == 0 && visits[&at].met == 0 {
                    count += 1;
                    visits.insert(at, Visit { met: count, low: count, is_open: true });
                    open.push(at);
                }
                if let Some(&next) = self.needs_of(at).get(*looked) {
                    *looked += 1;
                    match visits.get(&next).copied() {
                        Some(Visit { met: 0, .. }) => way.push((next, 0)),
                        Some(Visit { met, is_open: true, .. }) => lower(&mut visits, at, met),
                        _ => {}
                    }
                    continue;
                }
                way.pop();
                let Visit { met, low, .. } = visits[&at];
                if let Some(&(before, _)) = way.last() {
                    lower(&mut visits, before, low);
                }
                if met == low {
                    let start = open.iter().rposition(|&member| member == at).unwrap_or(0);
                    let knot = open.split_off(start);
                    for member in &knot {
                        visits.entry(*member).and_modify(|visit| visit.is_open = false);
                    }
                    if knot.len() > 1 || self.needs_of(at).contains(&at) {
                        knots.push(knot);
                    }
                }
            }
        }
        fn lower(visits: &mut BTreeMap<u32, Visit>, at: u32, low: u32) {
            visits.entry(at).and_modify(|visit| visit.low = visit.low.min(low));
        }
        knots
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
    cycles_of(db, &NeedsGraph::of_whole_files(db, Program::get(db), Needs::All))
}

/// `outlined_cycles`' body. The cycle's other declarations find the same one, since each leads to all of them.
pub(crate) fn outlined_cycles_build(db: Db<'_>, declaration: Declaration) -> Cycles {
    cycles_of(db, &NeedsGraph::build(db, vec![declaration], Needs::All))
}

fn cycles_of(db: Db<'_>, graph: &NeedsGraph) -> Cycles {
    let key = |index: &u32| stable_key(db, graph.declarations[*index as usize]);
    let mut cycles = Cycles::new();
    let mut knots = graph.knots(&(0..graph.declarations.len() as u32).collect::<Vec<u32>>());
    while let Some(mut knot) = knots.pop() {
        let Some(start) = knot.iter().copied().min_by_key(key) else { continue };
        let step = |(index, place): (u32, u32)| (graph.declarations[index as usize], place);
        let ways = graph.ways_back(start, &knot).into_iter().map(|way| way.into_iter().map(step).collect()).collect();
        cycles.insert(declaration_index(graph.declarations[start as usize]), ways);
        knot.retain(|&member| member != start);
        knots.extend(graph.knots(&knot));
    }
    cycles
}

/// How an error names a step of a cycle.
fn step_text(db: Db<'_>, step: Declaration) -> String {
    match step.owner(db).filter(|_| is_tag(db, step)) {
        Some(owner) => format!("the tag of `{}`", declaration_name(db, owner)),
        None => format!("`{}`", declaration_name(db, step)),
    }
}

/// A cycle's error, reported for its first step: the primary span is the use through which that one needs the next,
/// each other step's use a secondary one.
fn cycle_diagnostic(db: Db<'_>, reporter: Declaration, steps: &[Step], needs_followed: Needs) -> Diagnostic {
    let uses_of = |step: Declaration| match needs_followed {
        Needs::Named => declaration_names(db, step),
        Needs::NamedAndTags => declaration_names_and_tags(db, step),
        Needs::All | Needs::FirstNames => declaration_uses(db, step),
    };
    let names: Vec<String> = steps.iter().map(|&(step, _)| step_text(db, step)).collect();
    let names_next = names.iter().cycle().skip(1);
    let needs: Vec<String> = names.iter().zip(names_next).map(|(name, next)| format!("{name} needs {next}")).collect();
    let message = format!("{} needs itself to be computed: {}", names[0], needs.join(", "));
    let mut error = Diagnostic::error(Code::NeedsItself, message);
    for (index, (&(step, place), need)) in steps.iter().zip(&needs).enumerate() {
        let Some(&(_, span)) = uses_of(step).get(place as usize) else { continue };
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

/// `scope_paths`' body.
pub(crate) fn scope_paths_build(db: Db<'_>) -> BTreeMap<String, SourceFile> {
    let mut paths = BTreeMap::new();
    for &file in program_files(db) {
        paths.entry(scope_path(db, file)).or_insert(file);
    }
    paths
}

/// The error of a file whose scope path, R-025, an earlier file by path has, `a/b.c.nl` beside `a/b/c.nl`: their
/// functions would share symbols and their code an object. Positions are absolute.
pub(crate) fn scope_path_diagnostics(db: Db<'_>, file: SourceFile) -> Option<Diagnostic> {
    let path = scope_path(db, file);
    let first = queries::scope_paths(db).get(&path).copied().filter(|&first| first != file)?;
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
        let other = *queries::scope_paths(db).get(&path)?;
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
