//! Scopes and what is wrong between their declarations: the scope an import names and the scopes a directory holds,
//! R-021, a name a scope binds twice or takes from the prelude, R-210, and the constants and types that need themselves,
//! R-198. Each problem is one diagnostic naming every declaration it is about.

use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use std::path::Path;

use super::names::{Named, Scope, path_names, path_walk, target_walk};
use super::{
    Db, View, binding_spans, declaration_kind, declaration_name_span, declaration_table, file_at, file_broken, layout,
    prelude, program_files,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, DeclarationTable, DirectoryEntry, DirectoryTable, Program,
    ScopeTarget, SourceDirectory, SourceFile, declaration_file_id, declaration_index, declaration_name,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::lang::Scalar;
use crate::loader::{self, INDEX_FILE};
use crate::syntax::{NodeIndex, NodeKind};

// --------------------------------------------------------------------------------------------- imports and directories

/// The scope an import's path names, `None` when it names nothing of the program, which the loader reports.
pub(crate) fn import_scope(db: Db<'_>, text: &str) -> Option<ScopeTarget> {
    let path = loader::import_resolve(layout(db), text).ok()?;
    match file_at(db, &path.file) {
        Some(file) => Some(ScopeTarget::File(file)),
        None => directory_scope(db, &path.directory),
    }
}

fn program_directories(db: Db<'_>) -> &[SourceDirectory] {
    Program::get(db).directories(db)
}

/// A directory's scope, R-021: its `index.nl` where it has one, else the scopes of its files and directories.
fn directory_scope(db: Db<'_>, path: &Path) -> Option<ScopeTarget> {
    let directories = program_directories(db);
    let index = directories.binary_search_by(|directory| directory.path(db).as_path().cmp(path)).ok()?;
    let file = file_at(db, &path.join(INDEX_FILE)).map(ScopeTarget::File);
    Some(file.unwrap_or(ScopeTarget::Directory(directories[index])))
}

/// `directory_scopes`'s body: each file under its stated name, each directory under its own.
pub(crate) fn directory_scopes_build(db: Db<'_>, directory: SourceDirectory) -> DirectoryTable {
    let path = directory.path(db).as_path();
    let mut table = DirectoryTable::default();
    for &file in program_files(db)
        .iter()
        .filter(|file| file.path(db).parent() == Some(path) && !loader::is_hidden(file.path(db)))
    {
        table.broken |= file_broken(db, file);
        let summary = queries::file_summary(db, file);
        if !summary.scope_name().is_empty() {
            table.push(summary.scope_name(), ScopeTarget::File(file));
        }
    }
    for held in program_directories(db)
        .iter()
        .filter(|held| held.path(db).parent() == Some(path) && !loader::is_hidden(held.path(db)))
    {
        let name = held.path(db).file_name().unwrap_or_default().to_string_lossy();
        if let Some(target) = directory_scope(db, held.path(db)) {
            table.push(&name, target);
        }
    }
    table.sort();
    table
}

/// The errors of the scopes the file's directory holds under one name, R-021, each at the stated name of the file whose
/// own name differs, positions absolute.
pub(crate) fn directory_diagnostics(db: Db<'_>, file: SourceFile) -> Vec<Diagnostic> {
    let path = file.path(db);
    let Some(directory) = path.parent().and_then(|parent| match directory_scope(db, parent) {
        Some(ScopeTarget::Directory(directory)) => Some(directory),
        _ => None,
    }) else {
        return Vec::new();
    };
    let table = queries::directory_scopes(db, directory);
    let summary = queries::file_summary(db, file);
    let name = summary.scope_name();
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
    let message = format!("two scopes of `{}` are named `{name}`, R-021", directory.path(db).display());
    let error = Diagnostic::error(Code::NameTaken, message)
        .with_primary(span(FileId(0), summary.scope_name_span), "stated here");
    vec![match directory_of(db, keeper, name) {
        Some(held) => error.with_note(format!("the directory `{}` stands under its own name", held.display())),
        None => match file_of(keeper) {
            Some(first) => {
                let stated = queries::file_summary(db, first).scope_name_span;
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

/// The error of binding a name over a constant its scope sees, R-210: one of a block or function around it, the file's,
/// or what `outer_error` refuses; `None` for a name that is free. `span` is where it is bound.
pub(super) fn shadow_error(db: Db<'_>, scope: Scope, name: &str, span: Span) -> Option<Diagnostic> {
    let around = scope.constants_find(db, name).map(|named| (named.first(), "a constant of the function around it"));
    let own = || Named::find(db, scope.file, name, false).map(|named| (named.first(), "a constant of this file"));
    match around.or_else(own) {
        Some((declaration, what)) => Some(shadowing(db, format!("`{name}` shadows {what}, R-210"), span, declaration)),
        None => outer_error(db, scope.file, name, span),
    }
}

/// The error of binding a name the prelude, R-258, or the language's own types already give every file.
fn outer_error(db: Db<'_>, file: SourceFile, name: &str, span: Span) -> Option<Diagnostic> {
    let core = prelude(db).filter(|&core| core != file);
    if let Some(named) = core.and_then(|core| Named::find(db, core, name, true)) {
        return Some(shadowing(db, format!("`{name}` shadows a name of the prelude, R-258"), span, named.first()));
    }
    Scalar::from_name(name).map(|_| {
        Diagnostic::error(Code::NameTaken, format!("`{name}` is one of the language's own types, R-210"))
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

/// The errors of one scope's names: each declaration after the first of its name, but for the overloads of a function,
/// and for each name what `shadowed` refuses. `named` gives a name's positions in the scope, none for one of another
/// block.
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
        // An operator's or a member's declaration has no name of the scope's, and `const _`, R-064, binds none.
        if matches!(name, "" | "_") || run.is_empty() {
            continue;
        }
        let first = names.ordered(run.start);
        let Some(first_span) = declaration_name_span(db, first.declaration) else { continue };
        for entry in run.skip(1).map(|position| names.ordered(position)) {
            let overloads = entry.kind == DeclarationKind::Function && first.kind == DeclarationKind::Function;
            let Some(span) = declaration_name_span(db, entry.declaration).filter(|_| !overloads) else { continue };
            let message = format!("`{name}` is declared twice in one scope, R-210");
            diagnostics.push(shadowing(db, message, span, first.declaration));
        }
        diagnostics.extend(shadowed(name, first_span));
    }
    diagnostics
}

/// `scope_diagnostics`'s body.
pub(crate) fn scope_diagnostics_build(db: Db<'_>, file: SourceFile) -> Vec<Diagnostic> {
    let names = queries::scope_declarations(db, file);
    names_diagnostics(db, &names, |name| names.named(name), |name, span| outer_error(db, file, name, span))
}

// ------------------------------------------------------------------------------------------------------------- cycles

/// A declaration another needs before it is computed, and where that one names it.
type Use = (Declaration, Span);

/// The declarations a constant's value or a type's layout needs, in source order, each once: the names of an alias's
/// path or of a constant's value, and the types a struct's fields or a union's variants hold by value, R-198. A pointer
/// and a function type need no layout of what they name.
fn declaration_uses(db: Db<'_>, declaration: Declaration) -> Vec<Use> {
    let Some(syntax) = queries::signature_syntax(db, declaration) else { return Vec::new() };
    let view = View::new(&syntax);
    let scope = Scope::of(db, declaration);
    let names = declaration_table(db, declaration);
    let entry = names.entry(declaration_name(db, declaration), declaration);
    let Some((entry, node)) = entry.zip(view.declaration()) else { return Vec::new() };
    let mut uses: Vec<Use> = Vec::new();
    let mut add = |steps: Vec<Option<Declaration>>, spans: Vec<Span>| {
        for (step, span) in steps.into_iter().zip(spans) {
            if let Some(step) = step.filter(|step| uses.iter().all(|(known, _)| known != step)) {
                uses.push((step, Span { file: declaration_file_id(declaration), ..span }));
            }
        }
    };
    let mut path_add = |node: NodeIndex| {
        if let Some(path) = path_names(&view, node) {
            let texts: Vec<&str> = path.iter().map(|(text, _)| *text).collect();
            add(path_walk(db, scope, &texts).steps, path.into_iter().map(|(_, span)| span).collect());
        }
    };
    let value = view.slot(node, 2);
    match entry.kind {
        DeclarationKind::Alias => {
            let spans = binding_spans(db, &view, node, declaration).map_or(Vec::new(), |binding| binding.path);
            add(target_walk(db, scope, names.text_of(entry.target)).steps, spans);
        }
        DeclarationKind::Constant => value.into_iter().for_each(path_add),
        DeclarationKind::Type => {
            let members = value.and_then(|value| view.slot(value, 2)).map(|list| view.children(list));
            let fields = members.unwrap_or_default().into_iter().filter(|&member| view.kind(member) == NodeKind::Field);
            fields.filter_map(|field| view.slot(field, 1)).for_each(&mut path_add);
        }
        DeclarationKind::Function | DeclarationKind::Import => {}
    }
    uses
}

/// The cycles of which the declaration is the step with the smallest stable key, R-198, one error for each use through
/// which it needs itself: the shortest way back, so what is reported never depends on which query met the cycle first.
pub(super) fn cycle_diagnostics(db: Db<'_>, declaration: Declaration) -> Vec<Diagnostic> {
    let key = |declaration: Declaration| {
        let name = declaration_name(db, declaration);
        (declaration.file(db).path(db), name, declaration.signature(db), declaration.ordinal(db))
    };
    let start_key = key(declaration);
    let mut known: BTreeMap<u32, Vec<Use>> = BTreeMap::new();
    let mut diagnostics = Vec::new();
    for first in declaration_uses(db, declaration) {
        // Each step reached, with the use that reached it and the step that use stands in.
        let mut reached: Vec<(Use, usize)> = vec![(first, 0)];
        let mut open: VecDeque<usize> = VecDeque::from([0]);
        let mut seen: BTreeMap<u32, ()> = BTreeMap::new();
        let mut last = None;
        while let Some(index) = open.pop_front() {
            let step = reached[index].0.0;
            if step == declaration {
                last = Some(index);
                break;
            }
            if key(step) < start_key || seen.insert(declaration_index(step), ()).is_some() {
                continue;
            }
            for &next in known.entry(declaration_index(step)).or_insert_with(|| declaration_uses(db, step)).iter() {
                open.push_back(reached.len());
                reached.push((next, index));
            }
        }
        let Some(last) = last else { continue };
        let mut uses: Vec<Use> = Vec::new();
        let mut at = last;
        while at != 0 {
            uses.push(reached[at].0);
            at = reached[at].1;
        }
        uses.push(first);
        uses.reverse();
        diagnostics.push(cycle_diagnostic(db, declaration, &uses));
    }
    diagnostics
}

/// A cycle's error from its first step on: the primary span is the use through which that one needs the next, each
/// other step's use a secondary one.
fn cycle_diagnostic(db: Db<'_>, declaration: Declaration, uses: &[Use]) -> Diagnostic {
    let name = |declaration: Declaration| declaration_name(db, declaration);
    let steps: Vec<Declaration> = [declaration].into_iter().chain(uses.iter().map(|(step, _)| *step)).collect();
    let needs: Vec<String> =
        steps.windows(2).map(|pair| format!("`{}` needs `{}`", name(pair[0]), name(pair[1]))).collect();
    let mut error = Diagnostic::error(
        Code::NeedsItself,
        format!("`{}` needs itself to be computed: {}, R-198", name(declaration), needs.join(", ")),
    );
    for (index, ((_, span), need)) in uses.iter().zip(&needs).enumerate() {
        // The first step's use stands in the copy the diagnostic is reported for.
        error = match index {
            0 => error.with_primary(Span { file: FileId(0), ..*span }, format!("{need} here")),
            _ => error.with_secondary(*span, format!("{need} here")),
        };
    }
    if declaration_kind(db, declaration) == Some(DeclarationKind::Type) {
        return error.with_note("a field holds its type's bytes; a pointer to the type, `*T`, needs none of them");
    }
    error
}
