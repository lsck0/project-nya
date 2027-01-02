//! The parameters of a file's scope line, R-238, R-229: `scope ring(slots: u64 = 8) requires slots > 0;` and the import
//! that sets them, `scope "lib/ring"(.{ slots = 1024 })`. In: the scope line and the import's literal. Out: the file
//! under the arguments, a `SourceFile` of its own, whose declarations are others than those of the file as written.
//!
//! 1. `scope_head_build` reads what the scope line takes. Each parameter is a constant of the file.
//! 2. `import_instance_build` checks an import against it, as a struct's literal is checked against its fields.
//! 3. Each argument is a constant that the import holds. `argument_body` checks it against its parameter's type, as the
//!    file under the arguments before it gives that type, `import_prefix_build`.
//! 4. `arguments_reduce` drops each argument that its parameter's default equals, so that every import with equal
//!    arguments gives one file, however it writes them, and one with the defaults the file as written.
//! 5. `clause_error` checks the line's `requires` in that file, at the import, R-240.
//! 6. `program_scopes_build` finds every such file the program holds. `ScopesMade` ends the search, and `ScopeTable`
//!    every other one, where an import gives its own file ever new arguments.
//! 7. `argument_given` is what a parameter's value is in such a file, in place of its default.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::clauses::{ENTRY_SPAN_LABEL, entry_span, requirement_missed};
use super::generics::{Members, members_of};
use super::names::{Scope, import_split, path_names, scope_bound};
use super::scopes::{Use, import_scope, imports_circled, pattern_scope, stable_key, statement_first};
use super::show::{value_shown, value_symbol};
use super::signatures::{is_value_literal, string_value, tagged_read_error};
use super::{
    Block, BodyChecker, CheckedBody, Db, Scalar, SignatureKind, Type, TypeKey, View, constant_type,
    declaration_name_span, declaration_table, program_files, scope_name, sizes_checked,
};
use crate::database::{
    self as queries, Declaration, DeclarationKind, ImportPrefix, Instance, ScopeArgument, ScopeTarget, SourceDirectory,
    SourceFile, declaration_index, declaration_name, file_id, name_intern, target_gives_arguments,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::expand;
use crate::interpret::{Cause, Code as FunctionCode, Value, circle_give_up, is_wanting, value_foresee};
use crate::precedence;
use crate::query::{Seen, Target};
use crate::syntax::{NodeIndex, NodeKind, SyntaxTree};

/// The name of the constant an argument is, which no name in the source finds and a message shows.
pub(super) const ARGUMENT_NAME: &str = "scope(...)";

/// What a scope line takes, in the file as written. One that `is_single` has `@single` on the line, which refuses a
/// second set of arguments.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct ScopeHead {
    pub parameters: Vec<ScopeParameter>,
    pub clause: Option<Declaration>,
    pub is_single: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct ScopeParameter {
    pub declaration: Declaration,
    pub has_default: bool,
}
const _: () = assert!(size_of::<ScopeParameter>() == 8);

impl ScopeHead {
    fn parameter_named(&self, db: Db<'_>, name: &str) -> Option<usize> {
        self.parameters.iter().position(|parameter| declaration_name(db, parameter.declaration) == name)
    }

    /// Whether the file as written has a value for each parameter.
    pub fn has_every_default(&self) -> bool {
        self.parameters.iter().all(|parameter| parameter.has_default)
    }
}

/// What an import that sets parameters names: the file under the arguments, `None` where one of them is in error, and
/// those that `failed`, whose evaluation gave no value and which the constants of the file report. `endless` is what the
/// search for this one ended at, `ScopeTable`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ImportInstance {
    pub file: Option<SourceFile>,
    pub diagnostics: Vec<Diagnostic>,
    pub failed: Vec<Instance>,
    pub endless: Option<EndlessImport>,
}

/// `scope_head`'s body: `None` for a file whose scope line takes no parameters.
pub(crate) fn scope_head_build(db: Db<'_>, file: SourceFile) -> Option<Arc<ScopeHead>> {
    if queries::is_outlined(db, file) {
        return None;
    }
    let summary = queries::file_summary(db, file.written(db));
    let parameter_count = summary.scope_parameter_count as usize;
    if parameter_count == 0 {
        return None;
    }
    let has_default = |parameter: Declaration| {
        let syntax = queries::declaration_syntax(db, parameter);
        syntax.is_some_and(|syntax| syntax.tree.slot(crate::syntax::SyntaxTree::ROOT, 2).is_some())
    };
    let parameters = summary.declarations[..parameter_count].iter();
    let parameters =
        parameters.map(|&declaration| ScopeParameter { declaration, has_default: has_default(declaration) });
    let clause = summary.entries.get(parameter_count).filter(|entry| entry.kind == DeclarationKind::Clause);
    Some(Arc::new(ScopeHead {
        parameters: parameters.collect(),
        clause: clause.map(|_| summary.declarations[parameter_count]),
        is_single: summary.is_single,
    }))
}

// ---------------------------------------------------------------------------------------------------------- the import

/// An import's nodes in its declaration's copy.
struct ImportSyntax {
    import: NodeIndex,
    arguments: NodeIndex,
    path: NodeIndex,
}

impl ImportSyntax {
    /// `None` for a declaration that is no import with arguments.
    fn read(view: &View<'_>) -> Option<Self> {
        let import = view.slot(view.declaration()?, 2).filter(|&value| view.kind(value) == NodeKind::ScopeImport)?;
        Some(Self { import, arguments: view.slot(import, 1)?, path: view.slot(import, 0)? })
    }

    /// The one literal without a type that sets the parameters.
    fn literal(&self, view: &View<'_>) -> Option<NodeIndex> {
        let [literal] = view.children(self.arguments)[..] else { return None };
        (view.kind(literal) == NodeKind::Literal && view.slot(literal, 0).is_none()).then_some(literal)
    }
}

/// The literal by which an import sets parameters, in a copy that holds the import.
#[derive(Clone, Copy)]
pub(super) struct ImportLiteral<'read> {
    import: Declaration,
    view: &'read View<'read>,
    literal: NodeIndex,
}

impl<'read> ImportLiteral<'read> {
    /// The literal of `import` in `view`, `None` for an import without one.
    pub(super) fn read(import: Declaration, view: &'read View<'read>) -> Option<Self> {
        let literal = ImportSyntax::read(view)?.literal(view)?;
        Some(Self { import, view, literal })
    }

    fn span(&self) -> Span {
        self.view.span(self.literal)
    }

    /// Whether a place in the import's copy stands in the literal.
    pub(super) fn holds(&self, place: Span) -> bool {
        let own = self.span();
        own.start <= place.start && place.end <= own.end
    }

    pub(super) fn items(&self) -> Vec<NodeIndex> {
        self.view.slot(self.literal, 1).map(|list| self.view.children(list)).unwrap_or_default()
    }
}

/// The name an item of the literal sets, `slots` of `slots = 1024` and of `slots` alone.
fn item_name(view: &View<'_>, item: NodeIndex) -> Option<NodeIndex> {
    let is_name = |&node: &NodeIndex| view.kind(node) == NodeKind::Identifier;
    if view.kind(item) != NodeKind::Chain {
        return Some(item).filter(is_name);
    }
    let children = view.children(item);
    let [name, operator, ..] = children[..] else { return None };
    Some(name).filter(is_name).filter(|_| view.token_text(operator) == "=")
}

/// The nodes of the value that an item gives, `n`, `+` and `1` of `slots = n + 1` and `slots` of `slots` alone.
pub(super) fn item_value(view: &View<'_>, item: NodeIndex) -> Vec<NodeIndex> {
    let is_set = view.kind(item) == NodeKind::Chain && item_name(view, item).is_some();
    if is_set { view.children(item).split_off(2) } else { vec![item] }
}

/// What is evaluated of a scope line for an import that sets its parameters, each used where the import stands: the
/// parameters it sets, whose types it reads and whose defaults it compares, and the `requires`. None for any other
/// declaration.
pub(super) fn scope_line_uses(db: Db<'_>, declaration: Declaration, view: &View<'_>) -> Vec<Use> {
    let Some(literal) = ImportLiteral::read(declaration, view) else { return Vec::new() };
    let path = ImportSyntax::read(view).and_then(|nodes| string_value(view, nodes.path));
    let Some(ScopeTarget::File(target)) = path.and_then(|path| import_scope(db, &path)) else { return Vec::new() };
    let Some(head) = queries::scope_head(db, target) else { return Vec::new() };
    let mut uses = Vec::new();
    for item in literal.items() {
        let Some(name) = item_name(view, item) else { continue };
        let Some(parameter) = head.parameter_named(db, view.token_text(name)) else { continue };
        uses.push((head.parameters[parameter].declaration, view.token_span(name)));
    }
    uses.extend(head.clause.map(|clause| (clause, literal.span())));
    uses
}

/// The index of a place among the items of one declaration.
fn place_index(place: usize) -> u32 {
    u32::try_from(place).expect("a declaration holds under 2^32 items")
}

/// The constant that the item of an import's literal is, by its place.
fn argument_constant(db: Db<'_>, import: Declaration, item: usize) -> Instance {
    let name = name_intern(db, ARGUMENT_NAME);
    Instance::of(db, Declaration::new(db, import.file(db), Some(import), name, 0, place_index(item)))
}

/// For each parameter the item of the literal that sets it; `None` with an error where the literal does not fit the
/// scope line.
struct ItemsMatched {
    items: Vec<Option<usize>>,
    diagnostics: Vec<Diagnostic>,
}

/// The scope line of a file with parameters, as an import of it is checked against it.
struct ScopeLine<'read> {
    db: Db<'read>,
    file: SourceFile,
    head: Arc<ScopeHead>,
}

impl<'read> ScopeLine<'read> {
    /// `None` for a file whose scope line takes no parameters.
    fn read(db: Db<'read>, file: SourceFile) -> Option<Self> {
        Some(Self { db, file, head: queries::scope_head(db, file)? })
    }

    fn items_match(&self, literal: &ImportLiteral<'_>) -> ItemsMatched {
        let view = literal.view;
        // Asked for a message alone: the name is read off the file's whole summary.
        let scope = || scope_name(self.db, self.file);
        let mut matched = ItemsMatched { items: vec![None; self.head.parameters.len()], diagnostics: Vec::new() };
        let mut error = |code: Code, message: String, span: Span, label: &str| {
            matched.diagnostics.push(Diagnostic::error(code, message).with_primary(span, label));
        };
        for (place, &item) in literal.items().iter().enumerate() {
            let Some(name) = item_name(view, item) else {
                let message = format!("the parameters of `{}` are set by name, `name = value`", scope());
                error(Code::FieldMissing, message, view.span(item), "without a name");
                continue;
            };
            let text = view.token_text(name);
            let span = view.token_span(name);
            let Some(parameter) = self.head.parameter_named(self.db, text) else {
                let message = format!("`{}` has no parameter `{text}`", scope());
                error(Code::FieldUnknown, message, span, "no such parameter");
                continue;
            };
            if matched.items[parameter].replace(place).is_some() {
                error(Code::NameTaken, format!("this import sets `{text}` twice"), span, "set twice");
            }
        }
        let is_set = |parameter: usize| matched.items[parameter].is_some();
        if matched.diagnostics.is_empty() {
            let missed = self.missing_error(&is_set, literal.span());
            matched.diagnostics.extend(missed);
        }
        matched
    }

    /// The error of an import, at `span`, that leaves parameters without a default unset.
    fn missing_error(&self, is_set: &dyn Fn(usize) -> bool, span: Span) -> Option<Diagnostic> {
        let unset = unset_names(self.db, &self.head, is_set);
        if unset.is_empty() {
            return None;
        }
        let message = format!(
            "this import of `{}` leaves out {unset}; it sets every parameter without a default",
            scope_name(self.db, self.file),
        );
        Some(Diagnostic::error(Code::FieldMissing, message).with_primary(span, "a parameter is missing"))
    }

    /// The arguments without each that equals what its parameter's default gives beside the others. The values the
    /// file's parameters have stay as they are, so the arguments left are the same in whatever order they are looked
    /// at.
    fn arguments_reduce(&self, import: Declaration, mut arguments: Vec<ScopeArgument>) -> Vec<ScopeArgument> {
        let db = self.db;
        for (index, parameter) in self.head.parameters.iter().enumerate() {
            if !parameter.has_default {
                continue;
            }
            let name = parameter.declaration.name(db);
            let Some(place) = arguments.iter().position(|argument| argument.name == name) else { continue };
            let argument = arguments.remove(place);
            let mut default = parameter.declaration;
            if !is_default_fixed(db, default) {
                let file = SourceFile::new(db, self.file.input(db), arguments.clone());
                let made = ScopeMade { file, under: Under::DefaultOf(place_index(index)) };
                queries::scope_table(db).scope_made(db, import, made);
                default = default.within(db, file);
            }
            let by_default = Instance::of(db, default);
            if constant_type(db, by_default).is_none()
                || queries::constant_count_value(db, by_default).outcome.as_ref() != Ok(&argument.value)
            {
                arguments.insert(place, argument);
            }
        }
        arguments
    }

    /// The error of an argument whose parameter has another type in the file than the one the argument was checked
    /// against: the type needs a parameter that stands behind it.
    fn types_changed_error(&self, literal: &ImportLiteral<'_>, file: SourceFile) -> Option<Diagnostic> {
        let db = self.db;
        let items = literal.items();
        self.head.parameters.iter().enumerate().find_map(|(place, parameter)| {
            let item = parameter_set_by(db, literal.import, place)?.item;
            let checked = argument_type(db, literal.import, place)?;
            let given = parameter_type(db, parameter.declaration.within(db, file))?;
            if types_alike(db, checked, given) {
                return None;
            }
            let name = declaration_name(db, parameter.declaration);
            let message = format!("the type of `{name}` needs a parameter that stands behind it");
            let error = Diagnostic::error(Code::TypeMismatch, message);
            let error = error.with_primary(literal.view.span(items[item]), "set before its type is known");
            Some(error.with_help("write the parameter that the type needs before it on the scope line"))
        })
    }

    /// The error of the first entry of the scope line's `requires` that the file's parameters do not meet, at the
    /// import.
    fn clause_error(&self, file: SourceFile, import: Span) -> Option<Diagnostic> {
        let db = self.db;
        let clause = self.head.clause?;
        let signature = queries::declaration_signature(db, clause.within(db, file));
        signature.requirements.iter().find_map(|requirement| {
            let missed = requirement_missed(db, [file; 2], std::slice::from_ref(requirement), &[])?;
            let error = missed.error(&format!("`{}`", scope_name(db, file)), import, "set here");
            let entry = entry_span(db, clause, requirement);
            Some(match entry {
                Some(entry) => error.with_secondary(entry, ENTRY_SPAN_LABEL),
                None => error,
            })
        })
    }
}

/// Whether a parameter has the same default under any arguments, by its syntax alone: a literal of a scalar type.
fn is_default_fixed(db: Db<'_>, parameter: Declaration) -> bool {
    let Some(syntax) = queries::declaration_syntax(db, parameter) else { return false };
    let view = View::new(&syntax);
    let [written, default] = [1, 2].map(|slot| view.slot(SyntaxTree::ROOT, slot));
    let is_scalar = |written: NodeIndex| {
        view.kind(written) == NodeKind::Identifier && Scalar::from_name(view.token_text(written)).is_some()
    };
    written.is_some_and(is_scalar) && default.is_some_and(|default| is_value_literal(view.kind(default)))
}

/// The parameters without a default that nothing sets, as a message lists them.
fn unset_names(db: Db<'_>, head: &ScopeHead, is_set: &dyn Fn(usize) -> bool) -> String {
    let unset = head.parameters.iter().enumerate();
    let unset = unset.filter(|&(place, parameter)| !parameter.has_default && !is_set(place));
    let names = unset.map(|(_, parameter)| format!("`{}`", declaration_name(db, parameter.declaration)));
    names.collect::<Vec<String>>().join(", ")
}

/// The parameters of a file as written that only an import sets, as a message lists them.
pub(crate) fn parameters_unset(db: Db<'_>, file: SourceFile) -> String {
    queries::scope_head(db, file).map_or(String::new(), |head| unset_names(db, &head, &|_| false))
}

/// An error at a declaration, its places in the declaration's copy.
pub(crate) struct DeclarationError {
    pub declaration: Declaration,
    pub error: Diagnostic,
}
const _: () = assert!(size_of::<DeclarationError>() == size_of::<Diagnostic>() + 8);

/// The error of a program's root file with a parameter that has no default, since no import sets it, at the first one.
pub(crate) fn root_unset_error(db: Db<'_>, root: SourceFile) -> Option<DeclarationError> {
    let head = queries::scope_head(db, root)?;
    let parameter = head.parameters.iter().find(|parameter| !parameter.has_default)?.declaration;
    let message = format!("nothing sets `{}` of the program's root file", declaration_name(db, parameter));
    let span = Span { file: FileId(0), ..declaration_name_span(db, parameter)? };
    let error = Diagnostic::error(Code::FieldMissing, message).with_primary(span, "without a default");
    Some(DeclarationError { declaration: parameter, error: error.with_help("give it a default") })
}

/// The error of an import without arguments, at `span`, of a file with a parameter that has no default.
pub(super) fn bare_import_error(db: Db<'_>, target: Option<ScopeTarget>, span: Span) -> Option<Diagnostic> {
    let Some(ScopeTarget::File(file)) = target else { return None };
    ScopeLine::read(db, file)?.missing_error(&|_| false, span)
}

/// The file that the import of an alias's statement names under the arguments it sets. The signature of the alias says
/// why there is none, and so stands itself on the circle of an argument that needs the alias, which it reports, R-198.
pub(super) fn import_under_arguments(db: Db<'_>, alias: Declaration) -> Option<ScopeTarget> {
    let file = queries::import_instance(db, statement_first(db, alias)?).file;
    if file.is_none() {
        queries::declaration_signature(db, alias);
    }
    file.map(ScopeTarget::File)
}

/// The scope that the import of a declaration's statement names, as its file is written.
pub(super) fn import_as_written(db: Db<'_>, declaration: Declaration) -> Option<ScopeTarget> {
    let names = declaration_table(db, declaration);
    let entry = names.entry(declaration_name(db, declaration), declaration)?;
    let (path, bound) = import_split(names.text_of(entry.target))?;
    pattern_scope(db, path, bound)
}

/// Whether a declaration holds the arguments of an import: the import's name, or the first of its scope pattern.
pub(crate) fn holds_arguments(db: Db<'_>, declaration: Declaration) -> bool {
    let names = declaration_table(db, declaration);
    if !names.gives_arguments {
        return false;
    }
    let entry = names.entry(declaration_name(db, declaration), declaration);
    entry.is_some_and(|entry| entry.binding == 0 && target_gives_arguments(names.text_of(entry.target)))
}

/// `import_instance`'s body. An import whose arguments need it, or what it gives under others, has no file.
pub(crate) fn import_instance_build(db: Db<'_>, import: Declaration) -> ImportInstance {
    if queries::needs_too_long(db, import) {
        return ImportInstance::default();
    }
    let table = queries::scope_table(db);
    let ended_by = |blamed: EndlessImport| {
        // No query sees what the table knows.
        db.report_untracked_read();
        circle_give_up(db);
        ImportInstance { endless: Some(blamed), ..ImportInstance::default() }
    };
    if let Some(blamed) = table.ended_at(db, import).filter(|_| import.file(db).is_instance()) {
        return ended_by(blamed);
    }
    let before = table.blamed(db).len();
    let found = import_check(db, import);
    // One that ended a search within this one leaves it without all it needs.
    match table.blamed(db).get(before) {
        Some(&blamed) => ended_by(blamed),
        None => found,
    }
}

/// What an import's literal gives the scope line of the file it names.
fn import_check(db: Db<'_>, import: Declaration) -> ImportInstance {
    let Some(syntax) = queries::signature_syntax(db, import) else { return ImportInstance::default() };
    let view = View::new(&syntax);
    let Some(nodes) = ImportSyntax::read(&view) else { return ImportInstance::default() };
    let Some(path) = string_value(&view, nodes.path) else { return ImportInstance::default() };
    let refused = |message: String, span: Span, label: &str| {
        let error = Diagnostic::error(Code::ArgumentsInvalid, message).with_primary(span, label);
        ImportInstance { diagnostics: vec![error], ..ImportInstance::default() }
    };
    // A path that names no scope is the loader's error.
    let Some(target) = import_scope(db, &path) else { return ImportInstance::default() };
    let ScopeTarget::File(target) = target else {
        let message = format!("`{path}` is a directory, whose scope takes no parameters");
        return refused(message, view.span(nodes.arguments), "set here");
    };
    if queries::is_outlined(db, target) {
        harness::not_supported("P5");
    }
    let Some(line) = ScopeLine::read(db, target) else {
        let message = format!("the scope line of `{}` takes no parameters", scope_name(db, target));
        return refused(message, view.span(nodes.arguments), "set here");
    };
    let Some(literal) = ImportLiteral::read(import, &view) else {
        let message =
            format!("the parameters of `{}` are set by one literal, `.{{ name = value }}`", scope_name(db, target));
        return refused(message, view.span(nodes.arguments), "no such literal");
    };

    let matched = line.items_match(&literal);
    let mut found = ImportInstance { diagnostics: matched.diagnostics, ..ImportInstance::default() };
    let is_matched = found.diagnostics.is_empty();
    let mut is_known = is_matched;
    let mut arguments: Vec<ScopeArgument> = Vec::with_capacity(matched.items.len());
    for (parameter, item) in matched.items.iter().enumerate() {
        let Some(item) = *item else { continue };
        let constant = argument_constant(db, import, item);
        if value_foresee(db, constant) {
            is_known = false;
            continue;
        }
        let body = queries::body_check(db, constant);
        for diagnostic in &body.diagnostics {
            if !found.diagnostics.contains(diagnostic) {
                found.diagnostics.push(diagnostic.clone());
            }
        }
        if !body.is_clean() {
            is_known = false;
            continue;
        }
        let evaluation = queries::constant_count_value(db, constant);
        if evaluation.reads_tagged {
            is_known = false;
            found.diagnostics.push(tagged_read_error(literal.span()));
            continue;
        }
        let failure = match &evaluation.outcome {
            Ok(value) => {
                let name = line.head.parameters[parameter].declaration.name(db);
                arguments.push(ScopeArgument { name, value: value.clone() });
                continue;
            }
            Err(failure) => failure,
        };
        is_known = false;
        if matches!(failure.cause, Cause::NeedsItself) {
            let name = declaration_name(db, line.head.parameters[parameter].declaration);
            let error =
                Diagnostic::error(Code::NeedsItself, format!("the value of `{name}` needs itself to be computed"));
            found.diagnostics.push(error.with_primary(literal.span(), "set here"));
        } else {
            found.failed.push(constant);
        }
    }
    if !is_known {
        return found;
    }
    let arguments = line.arguments_reduce(import, arguments);
    // One that is only looked at read a default that is not known yet.
    if is_wanting() {
        return found;
    }

    let file = SourceFile::new(db, target.input(db), arguments);
    // What the clause needs may lead to the next one.
    queries::scope_table(db).scope_made(db, import, ScopeMade { file, under: Under::All });
    let error = line.types_changed_error(&literal, file);
    let error = error.or_else(|| line.clause_error(file, view.span(nodes.import)));
    match error {
        Some(error) => found.diagnostics.push(error),
        None => found.file = Some(file),
    }
    harness::counter!("check.scope_instances", 1);
    found
}

/// The arguments that an import gives the first `count` parameters.
fn arguments_before(db: Db<'_>, import: Declaration, count: usize) -> Arc<Vec<ScopeArgument>> {
    queries::import_prefix(db, ImportPrefix::new(db, import, place_index(count)))
}

/// `import_prefix`'s body: the arguments an import gives the first `count` parameters, one that it leaves out or that
/// has no value left out.
pub(crate) fn import_prefix_build(db: Db<'_>, prefix: ImportPrefix) -> Vec<ScopeArgument> {
    let import = prefix.import(db);
    if queries::needs_too_long(db, import) {
        return Vec::new();
    }
    let Some(parameter) = (prefix.count(db) as usize).checked_sub(1) else { return Vec::new() };
    let mut arguments = arguments_before(db, import, parameter).as_ref().clone();
    arguments.extend(parameter_set(db, import, parameter));
    arguments
}

/// What the import gives a parameter, by the parameter's place.
fn parameter_set(db: Db<'_>, import: Declaration, parameter: usize) -> Option<ScopeArgument> {
    let ParameterSet { declaration, item } = parameter_set_by(db, import, parameter)?;
    let constant = argument_constant(db, import, item);
    if value_foresee(db, constant) || !queries::body_check(db, constant).is_clean() {
        return None;
    }
    let value = queries::constant_count_value(db, constant).outcome.as_ref().ok()?.clone();
    Some(ScopeArgument { name: declaration.name(db), value })
}

/// A parameter of the file an import names, and the item of the import's literal that sets it, by its place there.
struct ParameterSet {
    declaration: Declaration,
    item: usize,
}

/// The parameter at a place of the scope line that an import sets.
fn parameter_set_by(db: Db<'_>, import: Declaration, parameter: usize) -> Option<ParameterSet> {
    let syntax = queries::signature_syntax(db, import)?;
    let view = View::new(&syntax);
    let nodes = ImportSyntax::read(&view)?;
    let ScopeTarget::File(target) = import_scope(db, &string_value(&view, nodes.path)?)? else { return None };
    let declaration = queries::scope_head(db, target)?.parameters.get(parameter)?.declaration;
    let name = declaration_name(db, declaration);
    let items = view.children(view.slot(nodes.literal(&view)?, 1)?);
    let is_set_by = |&item: &NodeIndex| item_name(&view, item).is_some_and(|set| view.token_text(set) == name);
    Some(ParameterSet { declaration, item: items.iter().position(is_set_by)? })
}

// ------------------------------------------------------------------------------------------------------- the arguments

/// The type of the constant that an argument is: its parameter's.
pub(super) fn argument_type_of(db: Db<'_>, argument: Declaration) -> Option<Type> {
    let import = argument.owner(db).filter(|&import| !queries::needs_too_long(db, import))?;
    let item = argument.ordinal(db) as usize;
    let parameter = item_parameter(db, import, item)?;
    argument_type(db, import, parameter)
}

/// The place of the parameter that an item of an import's literal sets.
fn item_parameter(db: Db<'_>, import: Declaration, item: usize) -> Option<usize> {
    let syntax = queries::signature_syntax(db, import)?;
    let view = View::new(&syntax);
    let nodes = ImportSyntax::read(&view)?;
    let ScopeTarget::File(target) = import_scope(db, &string_value(&view, nodes.path)?)? else { return None };
    let items = view.children(view.slot(nodes.literal(&view)?, 1)?);
    let name = item_name(&view, *items.get(item)?)?;
    queries::scope_head(db, target)?.parameter_named(db, view.token_text(name))
}

/// The type an argument is checked against: the parameter's in the file as written, which an import can name, or, where
/// an argument before it changes what the type holds, the one in the file under those.
fn argument_type(db: Db<'_>, import: Declaration, parameter: usize) -> Option<Type> {
    let declaration = parameter_set_by(db, import, parameter)?.declaration;
    let written = parameter_type(db, declaration)?;
    // Most types name nothing that an argument could change.
    if parameter == 0 || queries::declaration_needs(db, declaration).is_empty() {
        return Some(written);
    }
    let prefix = arguments_before(db, import, parameter);
    if prefix.is_empty() {
        return Some(written);
    }
    let file = SourceFile::new(db, declaration.file(db).input(db), prefix.as_ref().clone());
    queries::scope_table(db).scope_made(db, import, ScopeMade { file, under: Under::TypeOf(place_index(parameter)) });
    let under_prefix = parameter_type(db, declaration.within(db, file))?;
    Some(if types_alike(db, written, under_prefix) { written } else { under_prefix })
}

fn parameter_type(db: Db<'_>, parameter: Declaration) -> Option<Type> {
    queries::declaration_signature(db, parameter).constant()
}

/// The checked body of the constant that an argument is, in the scope of its import.
pub(super) fn argument_body(db: Db<'_>, argument: Instance, seen: Seen<'_>) -> CheckedBody {
    let refused = || CheckedBody::refused(Vec::new());
    let constant = argument.declaration(db);
    let import = constant.owner(db).expect("an argument has the import that gives it");
    let Some(expanded) = expand::expanded_build(db, import) else { return refused() };
    if expanded.is_cut || !expanded.diagnostics.is_empty() {
        return CheckedBody::refused(expanded.diagnostics);
    }
    let view = View::core(&expanded);
    let literal = ImportSyntax::read(&view).and_then(|nodes| nodes.literal(&view));
    // A parameter whose type is in error has its report there.
    let Some((literal, wanted)) = literal.zip(argument_type_of(db, constant)) else { return refused() };

    let folded = precedence::copy_chains_fold(db, &expanded.syntax);
    let mut checker = BodyChecker::new(db, argument, Scope::of(db, import), view, &folded, wanted, seen);
    checker.in_constant = true;
    let items = checker.literal_items(literal);
    let Some(item) = items.into_iter().nth(constant.ordinal(db) as usize) else { return refused() };
    let value = checker.fold_check(item.value, Some(wanted));
    // An import has no body of its own to wait for a phase.
    if let Some(phase) = checker.body.waits_for {
        harness::not_supported(phase);
    }
    let statements = [place_index(checker.body.statements.len()); 2];
    checker.body.blocks.push(Block { statements, value: Some(value) });
    sizes_checked(db, argument, Some(wanted), checker.body)
}

/// Records what the arguments of an import name: each parameter by its name, and the uses in each value.
pub(super) fn arguments_seen(db: Db<'_>, literal: ImportLiteral<'_>, seen: Seen<'_>) {
    if !seen.is_recording() {
        return;
    }
    let ImportLiteral { import, view, .. } = literal;
    for (place, item) in literal.items().into_iter().enumerate() {
        let Some(name) = item_name(view, item) else { continue };
        let parameter = item_parameter(db, import, place).and_then(|place| parameter_set_by(db, import, place));
        let Some(parameter) = parameter else { continue };
        seen.uses(view.token_span(name), Target::Declaration(parameter.declaration));
        argument_body(db, argument_constant(db, import, place), seen);
    }
}

// ------------------------------------------------------------------------------------------- the scopes of the program

/// How many scopes of one file a written import may lead to by an import that stands on the way already, each under
/// other arguments: a program writes as many sets of arguments as it likes, and what follows from itself has to end.
/// So one written import that has no end is refused after at most this many for each file that takes parameters.
pub(crate) const SCOPES_REPEATED_MAX: usize = 256;

/// How many scopes that repeat a program may make on ways that start where a type or a default is read. One import of 256
/// steps with a way from each of them makes half as many.
const SCOPES_UNDER_FIRST_MAX: usize = SCOPES_REPEATED_MAX * SCOPES_REPEATED_MAX;

/// Which of its arguments an import gives a scope: all, or those that the type or the default of the parameter at a place
/// is read under, which no written import need give.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Under {
    All,
    TypeOf(u32),
    DefaultOf(u32),
}

/// A file under arguments of an import.
#[derive(Clone, Copy)]
struct ScopeMade {
    file: SourceFile,
    under: Under,
}

/// Which import made a scope first: as it stands and as its file is written, and the place of the scope it stands in,
/// before its own, `None` for an import of a file as written; `under` as in `ScopeMade`.
#[derive(Clone, Copy)]
struct Maker {
    import: Declaration,
    written: Declaration,
    within: Option<u32>,
    under: Under,
}
const _: () = assert!(size_of::<Maker>() == 24);

/// Where a way of imports from scope to scope starts: at an import of a file as written, or at the scope that a type or
/// a default is read in, since no written import need give what that leads to.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Start {
    import: u32,
    under: Under,
}

/// A file that the start of a way leads to again and again under other arguments.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Repeated {
    start: Start,
    scope: FileId,
    under: Under,
}

/// Which bound the scopes met that an import leads to without an end: `SCOPES_REPEATED_MAX` of one file, as many steps
/// of one way through several files, or `SCOPES_UNDER_FIRST_MAX` of the program.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScopesBound {
    OneFile,
    Steps,
    Program,
}

/// An import without an end, of a file as written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EndlessImport {
    pub import: Declaration,
    pub bound: ScopesBound,
}
const _: () = assert!(size_of::<EndlessImport>() == 8);

/// An import of a file as written that no search follows any more, and the one to blame for it.
#[derive(Clone, Copy)]
struct Dropped {
    import: Declaration,
    blamed: EndlessImport,
}
const _: () = assert!(size_of::<Dropped>() == 12);

/// The start of the first way that is long, and by which bound.
#[derive(Clone, Copy)]
struct LongStart {
    start: Start,
    bound: ScopesBound,
}

/// The scopes under arguments that a search made, each after the one that its import stands in, and how many of one
/// file the import that a way starts at led to by one that repeats. An import that adds 1 to a parameter of its own
/// file leads to one after the other, and two of them to twice as many at each level, which all count for that start.
///
/// The end: a start is long once more than `SCOPES_REPEATED_MAX` scopes of one file repeat, or one import on one way,
/// since each scope of it may be a start, and refused once more than `refused_max` do. With it is dropped every import
/// that repeats on that way, of which one is blamed. What the other starts repeat counts together from the first long
/// one on, whether that is refused or ends just before, and no scope is made once `refused_max` for each file of the
/// program are, `is_spent`. So the first long start and all that comes after it make at most `2 * files * refused_max`
/// scopes that repeat, however the imports lead to each other, and what came before is at most `SCOPES_REPEATED_MAX` of
/// a file for a start.
///
/// Each step of a way may read a type or a default in a scope that starts a way of its own, so a legal import of `n`
/// steps leads to half of `n * n` scopes, `under_first`. They end together at `SCOPES_UNDER_FIRST_MAX`, and once there
/// are a sixty-fourth of that, a way is long by its steps through all files.
struct ScopesMade {
    places: BTreeMap<FileId, u32>,
    makers: Vec<Maker>,
    repeated: BTreeMap<Repeated, usize>,
    refused_max: usize,
    dropped: Vec<Dropped>,
    long_start: Option<LongStart>,
    left: usize,
    under_first: usize,
}

impl ScopesMade {
    fn new(refused_max: usize) -> Self {
        Self {
            places: BTreeMap::new(),
            makers: Vec::new(),
            repeated: BTreeMap::new(),
            refused_max,
            dropped: Vec::new(),
            long_start: None,
            left: 0,
            under_first: 0,
        }
    }

    fn holds(&self, scope: SourceFile) -> bool {
        self.places.contains_key(&file_id(scope))
    }

    /// Notes the scope that an import made, and gives the import to blame, of a file as written, where the way there
    /// has no end: of all that repeat on it the one with the smallest stable key.
    fn add(&mut self, db: Db<'_>, import: Declaration, made: ScopeMade) -> Option<EndlessImport> {
        let scope = made.file;
        if !scope.is_instance() || self.holds(scope) {
            return None;
        }
        let within = self.places.get(&file_id(import.file(db))).copied();
        let maker = Maker { import, written: import.written(db), within, under: made.under };
        self.places.insert(file_id(scope), place_index(self.makers.len()));
        self.makers.push(maker);
        let repeats_on_way = self.way_before(maker).filter(|other| other.written == maker.written).count();
        if repeats_on_way == 0 {
            return None;
        }
        let start = self.way_start(maker);
        if start.under != Under::All && self.long_start.is_none() {
            self.under_first += 1;
            if self.under_first > SCOPES_UNDER_FIRST_MAX {
                self.long_start = Some(LongStart { start, bound: ScopesBound::Program });
                return self.way_drop(db, maker, ScopesBound::Program);
            }
        }
        if let Some(long) = self.long_start.filter(|long| long.start != start) {
            self.left = self.left.saturating_sub(1);
            // The long start may have ended, and then none is blamed yet.
            if self.left == 0 && self.dropped.is_empty() {
                return self.way_drop(db, maker, long.bound);
            }
        }
        let repeated = Repeated { start, scope: file_id(scope.written(db)), under: made.under };
        let count = self.repeated.entry(repeated).or_default();
        *count += 1;
        // Each scope of a way may be a start of its own.
        let count = repeats_on_way.max(*count);
        let bound = if count > SCOPES_REPEATED_MAX { ScopesBound::OneFile } else { ScopesBound::Steps };
        let are_many = self.under_first > SCOPES_UNDER_FIRST_MAX / 64;
        let is_deep = are_many && self.way_before(maker).count() > SCOPES_REPEATED_MAX;
        if count <= SCOPES_REPEATED_MAX && !is_deep {
            return None;
        }
        let is_refused = count > self.refused_max;
        if self.long_start.is_none() {
            self.long_start = Some(LongStart { start, bound });
            self.left = program_files(db).len() * self.refused_max;
        }
        if is_refused { self.way_drop(db, maker, bound) } else { None }
    }

    /// Drops every import that stands more than once on the way that ends at `last`, and gives the one to blame.
    fn way_drop(&mut self, db: Db<'_>, last: Maker, bound: ScopesBound) -> Option<EndlessImport> {
        let mut written: Vec<Declaration> = vec![last.written];
        written.extend(self.way_before(last).map(|maker| maker.written));
        written.sort_by_cached_key(|&import| stable_key(db, import));
        let mut repeated: Vec<Declaration> =
            written.windows(2).filter(|pair| pair[0] == pair[1]).map(|pair| pair[0]).collect();
        repeated.dedup();
        let blamed = EndlessImport { import: *repeated.first()?, bound };
        self.dropped.extend(repeated.into_iter().map(|import| Dropped { import, blamed }));
        Some(blamed)
    }

    /// The innermost scope a type or a default is read in that the import of `maker` stands in, or else the first import.
    fn way_start(&self, maker: Maker) -> Start {
        let mut first = Maker { under: Under::All, ..maker };
        for around in self.way_before(maker) {
            first = around;
            if around.under != Under::All {
                break;
            }
        }
        Start { import: declaration_index(first.import), under: first.under }
    }

    /// The import of a file as written that a way to `import` starts at.
    fn first_import(&self, db: Db<'_>, import: Declaration) -> Declaration {
        self.places.get(&file_id(import.file(db))).map_or(import, |&place| self.first_import_of(place))
    }

    fn first_import_to(&self, scope: SourceFile) -> Option<Declaration> {
        self.places.get(&file_id(scope)).map(|&place| self.first_import_of(place))
    }

    fn first_import_of(&self, place: u32) -> Declaration {
        let maker = self.makers[place as usize];
        self.way_before(maker).last().unwrap_or(maker).import
    }

    /// The makers of the scopes that the import of `maker` stands in, the innermost first.
    fn way_before(&self, maker: Maker) -> impl Iterator<Item = Maker> {
        let maker_at = |place: Option<u32>| place.map(|place| self.makers[place as usize]);
        std::iter::successors(maker_at(maker.within), move |around| maker_at(around.within))
    }

    /// Whether no more scopes are made, whatever leads to them.
    fn is_spent(&self) -> bool {
        self.long_start.is_some() && self.left == 0
    }

    /// The import to blame where no search follows `import`: it is dropped, or one that led to the scope it stands in.
    fn dropped_by(&self, db: Db<'_>, import: Declaration) -> Option<EndlessImport> {
        if self.dropped.is_empty() {
            return None;
        }
        let within = self.places.get(&file_id(import.file(db))).copied();
        let maker = Maker { import, written: import.written(db), within, under: Under::All };
        let dropped = |written: Declaration| self.dropped.iter().find(|dropped| dropped.import == written);
        let on_way = std::iter::once(maker).chain(self.way_before(maker));
        on_way.map(|maker| maker.written).find_map(dropped).map(|dropped| dropped.blamed)
    }

    /// Whether a dropped import led to a scope.
    fn is_dropped(&self, db: Db<'_>, scope: SourceFile) -> bool {
        let place = self.places.get(&file_id(scope));
        place.is_some_and(|&place| self.dropped_by(db, self.makers[place as usize].import).is_some())
    }
}

/// What ends each search that follows imports from scope to scope, whatever query makes it, in one revision:
/// `program_scopes` finds the same end in the order of the program, and mostly before. Where it does not, the bound of
/// `ScopesMade` holds for its `refused_max`, which is twice as many here.
///
/// `made_before` holds what each import gave last, in whatever revision: a query whose answer still stands makes its
/// scope no second time, and `ScopesMade` misses it.
#[derive(Default)]
pub struct ScopeTable {
    kept: Mutex<ScopesKept>,
    made_before: Mutex<BTreeMap<ScopeKey, ScopeGiven>>,
}

/// An import by the file it stands in, and which of its arguments it gives.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct ScopeKey {
    file: FileId,
    import: u32,
    under: Under,
}
const _: () = assert!(size_of::<ScopeKey>() == 16);

#[derive(Clone, Copy)]
struct ScopeGiven {
    import: Declaration,
    importer: SourceFile,
    scope: SourceFile,
}
const _: () = assert!(size_of::<ScopeGiven>() == 20);

struct ScopesKept {
    revision: Option<salsa::Revision>,
    made: ScopesMade,
    blamed: Vec<EndlessImport>,
}

/// Its searches end later than that of `program_scopes`, which says where the end is.
impl Default for ScopesKept {
    fn default() -> Self {
        Self { revision: None, made: ScopesMade::new(2 * SCOPES_REPEATED_MAX), blamed: Vec::new() }
    }
}

impl ScopeTable {
    fn kept(&self, db: Db<'_>) -> MutexGuard<'_, ScopesKept> {
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        let revision = Some(salsa::plumbing::current_revision(db));
        if kept.revision != revision {
            *kept = ScopesKept { revision, ..ScopesKept::default() };
        }
        kept
    }

    /// The import to blame where a search ends at `import`, which stands in a scope under arguments.
    fn ended_at(&self, db: Db<'_>, import: Declaration) -> Option<EndlessImport> {
        let kept = self.kept(db);
        let dropped = kept.made.dropped_by(db, import);
        dropped.or_else(|| kept.blamed.last().copied().filter(|_| kept.made.is_spent()))
    }

    /// The imports blamed so far.
    fn blamed(&self, db: Db<'_>) -> Vec<EndlessImport> {
        self.kept(db).blamed.clone()
    }

    /// How many scopes the queries of this revision made.
    pub(crate) fn scopes_made(&self, db: Db<'_>) -> usize {
        self.kept(db).made.makers.len()
    }

    /// Notes the scope that an import made, before anything in it is asked for.
    fn scope_made(&self, db: Db<'_>, import: Declaration, made: ScopeMade) {
        if made.file.is_instance() {
            let importer = import.file(db);
            let key = ScopeKey { file: file_id(importer), import: declaration_index(import), under: made.under };
            self.given().insert(key, ScopeGiven { import, importer, scope: made.file });
        }
        let mut kept = self.kept(db);
        let blamed = kept.made.add(db, import, made);
        kept.blamed.extend(blamed);
    }

    fn given(&self) -> MutexGuard<'_, BTreeMap<ScopeKey, ScopeGiven>> {
        self.made_before.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether an import that stands in a scope under arguments gave another one, in whatever revision.
    pub(crate) fn has_scopes_in_scopes(&self) -> bool {
        self.given().values().any(|given| given.importer.is_instance())
    }

    /// Whether the imports that lead back to themselves may give so many scopes that a bound of `ScopesMade` ends a
    /// search. Each of those bounds needs more than `SCOPES_REPEATED_MAX` that such imports made in other scopes, so
    /// their number is enough, whichever import made one first.
    pub(crate) fn may_have_met_bound(&self, db: Db<'_>) -> bool {
        // Copied, since the queries below may give scopes.
        let given = self.given().clone();
        if given.values().filter(|given| given.importer.is_instance()).count() <= SCOPES_REPEATED_MAX {
            return false;
        }
        let mut reached: BTreeSet<FileId> = BTreeSet::new();
        let mut written: BTreeMap<FileId, BTreeSet<FileId>> = BTreeMap::new();
        let mut to_follow: Vec<ScopeGiven> =
            given.values().filter(|given| !given.importer.is_instance()).copied().collect();
        let mut in_scopes: Vec<ScopeGiven> = Vec::new();
        while let Some(step) = to_follow.pop() {
            // One that an edit removed gives nothing any more.
            if queries::declaration_start(db, step.import.written(db)).is_none() {
                continue;
            }
            let importer = file_id(step.importer.written(db));
            written.entry(importer).or_default().insert(file_id(step.scope.written(db)));
            in_scopes.extend(step.importer.is_instance().then_some(step));
            let scope = file_id(step.scope);
            if reached.insert(scope) {
                let start = ScopeKey { file: scope, import: 0, under: Under::All };
                to_follow
                    .extend(given.range(start..).take_while(|(key, _)| key.file == scope).map(|(_, given)| *given));
            }
        }
        let repeating: BTreeSet<FileId> = written.keys().copied().filter(|&file| leads_back(&written, file)).collect();
        let repeats = |step: &&ScopeGiven| repeating.contains(&file_id(step.importer.written(db)));
        in_scopes.iter().filter(repeats).count() > SCOPES_REPEATED_MAX
    }
}

/// Whether a file's imports lead back to it.
fn leads_back(imports: &BTreeMap<FileId, BTreeSet<FileId>>, file: FileId) -> bool {
    let mut reached: BTreeSet<FileId> = BTreeSet::new();
    let mut to_follow = vec![file];
    while let Some(next) = to_follow.pop() {
        for &imported in imports.get(&next).into_iter().flatten() {
            if imported == file {
                return true;
            }
            if reached.insert(imported) {
                to_follow.push(imported);
            }
        }
    }
    false
}

/// The files under arguments that the program's imports name, R-229, by the path of the file, then in the order an
/// import first names them. No scope that an `endless` import led to is among the instances.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct ProgramScopes {
    pub instances: Vec<SourceFile>,
    pub endless: Vec<EndlessImport>,
}

/// `program_scopes`' body:
///
/// 1. The walk from each import of the files as written, in path and source order, to the end of all that it leads to
///    before the next one, so that the same program gives the same order.
///    It ends at the first import whose own check has no end, `walk_end`: from there on, what the queries find follows
///    from what they were asked before.
/// 2. `walk_alone` from each import that led to a scope of one before it, which that one alone counted: whether an
///    import has an end does not follow from what stands above it.
///
/// An import of an outlined file is none of them: it costs and says something only where the program reads it.
pub(crate) fn program_scopes_build(db: Db<'_>) -> ProgramScopes {
    let giving = queries::parameter_files(db).iter().filter(|known| known.used.gives_arguments);
    let giving: Vec<SourceFile> =
        giving.map(|known| known.file).filter(|&file| !queries::is_outlined(db, file)).collect();
    let mut walk = ScopesWalk::new(db, &giving);
    walk.follow(giving.iter().flat_map(|&importer| imports_giving(db, importer)).collect());
    walk.found.instances.sort_by(|left, right| left.path(db).cmp(right.path(db)));
    let mut of_one_file = walk.found.instances.chunk_by(|left, right| left.input(db) == right.input(db));
    if !walk.has_ended && of_one_file.any(|scopes| scopes.len() > SCOPES_REPEATED_MAX) {
        for start in std::mem::take(&mut walk.cut) {
            walk.walk_alone(start);
        }
    }
    let ScopesWalk { made, mut found, .. } = walk;
    found.instances.retain(|&scope| !made.is_dropped(db, scope));
    found
}

/// The imports of a file that give arguments, in source order.
fn imports_giving(db: Db<'_>, importer: SourceFile) -> Vec<Declaration> {
    queries::declarations(db, importer).into_iter().filter(|&import| holds_arguments(db, import)).collect()
}

/// The imports, of files as written, that lead to `import` and that it leads to, itself among them.
fn imports_around(db: Db<'_>, import: Declaration) -> Vec<Declaration> {
    let mut around = vec![import];
    let mut led_by: Vec<Vec<usize>> = vec![Vec::new()];
    let mut places = BTreeMap::from([(declaration_index(import), 0)]);
    let mut looked = 0;
    while let Some(&from) = around.get(looked) {
        if let Some(ScopeTarget::File(file)) = import_as_written(db, from) {
            for next in imports_giving(db, file) {
                let place = *places.entry(declaration_index(next)).or_insert(around.len());
                if place == around.len() {
                    around.push(next);
                    led_by.push(Vec::new());
                }
                led_by[place].push(looked);
            }
        }
        looked += 1;
    }
    let mut leads_back = BTreeSet::from([0]);
    let mut open = vec![0];
    while let Some(place) = open.pop() {
        open.extend(led_by[place].iter().copied().filter(|&from| leads_back.insert(from)));
    }
    leads_back.into_iter().map(|place| around[place]).collect()
}

/// A walk of the scopes that imports lead to. `cut` are the imports of a file as written that led to a scope of another
/// one.
struct ScopesWalk<'db> {
    db: Db<'db>,
    giving: &'db [SourceFile],
    made: ScopesMade,
    found: ProgramScopes,
    cut: Vec<Declaration>,
    has_ended: bool,
}

impl<'db> ScopesWalk<'db> {
    fn new(db: Db<'db>, giving: &'db [SourceFile]) -> Self {
        let made = ScopesMade::new(SCOPES_REPEATED_MAX);
        Self { db, giving, made, found: ProgramScopes::default(), cut: Vec::new(), has_ended: false }
    }

    /// Follows `open`, each to its end before the next.
    fn follow(&mut self, mut open: Vec<Declaration>) {
        let db = self.db;
        // The next one is the last.
        open.reverse();
        while let Some(import) = open.pop().filter(|_| !self.made.is_spent()) {
            if self.made.dropped_by(db, import).is_some() {
                continue;
            }
            // An import that a form of a later phase stops is reported by its own check.
            let Ok(instance) = queries::supported(|| queries::import_instance(db, import)) else { continue };
            if let Some(blamed) = instance.endless {
                return self.walk_end(blamed);
            }
            let Some(file) = instance.file else { continue };
            if !file.is_instance() {
                continue;
            }
            if self.made.holds(file) {
                let start = self.made.first_import(db, import);
                if self.made.first_import_to(file) != Some(start) && self.cut.last() != Some(&start) {
                    self.cut.push(start);
                }
                continue;
            }
            if let Some(blamed) = self.made.add(db, import, ScopeMade { file, under: Under::All }) {
                self.found.endless.push(blamed);
                continue;
            }
            self.found.instances.push(file);
            if self.giving.contains(&file.written(db)) {
                let first = open.len();
                open.extend(imports_giving(db, file));
                open[first..].reverse();
            }
        }
    }

    /// Ends the walk where the search of a query did, `ScopeTable`. Which of the imports that repeat together it blamed
    /// follows from the order of the queries, so the one with the smallest stable key takes the error.
    fn walk_end(&mut self, blamed: EndlessImport) {
        let db = self.db;
        let around = imports_around(db, blamed.import);
        let first = around.iter().copied().min_by_key(|&import| stable_key(db, import)).unwrap_or(blamed.import);
        let blamed = EndlessImport { import: first, ..blamed };
        self.made.dropped.extend(around.into_iter().map(|import| Dropped { import, blamed }));
        if self.found.endless.iter().all(|endless| endless.import != first) {
            self.found.endless.push(blamed);
        }
        self.has_ended = true;
    }

    /// Follows one import as if no other stood in the program, and takes over what it has without an end.
    fn walk_alone(&mut self, start: Declaration) {
        let mut alone = Self::new(self.db, self.giving);
        alone.made.dropped.clone_from(&self.made.dropped);
        alone.follow(vec![start]);
        self.made.dropped = alone.made.dropped;
        self.found.endless.extend(alone.found.endless);
    }
}

/// Every scope of the program that is read whole or by its outline: each file as written, then it under each set of
/// arguments.
pub(crate) fn scopes_all(db: Db<'_>) -> Cow<'_, [SourceFile]> {
    let files = program_files(db);
    if !queries::program_gives_arguments(db) {
        return Cow::Borrowed(files);
    }
    let scopes = queries::program_scopes(db);
    let mut all = Vec::with_capacity(files.len() + scopes.instances.len());
    let mut instances = scopes.instances.iter().copied().peekable();
    for &file in files {
        all.push(file);
        while let Some(instance) = instances.next_if(|instance| instance.input(db) == file.input(db)) {
            all.push(instance);
        }
    }
    Cow::Owned(all)
}

/// The scopes of a file that has parameters under each set of arguments; none of any other file, for which nothing of
/// the program is asked.
pub(crate) fn file_instances(db: Db<'_>, file: SourceFile) -> Vec<SourceFile> {
    if file.is_instance() || queries::scope_head(db, file).is_none() {
        return Vec::new();
    }
    let instances = &queries::program_scopes(db).instances;
    let first = instances.partition_point(|instance| instance.path(db) < file.path(db));
    let own = instances[first..].iter().copied();
    own.take_while(|instance| instance.input(db) == file.input(db)).collect()
}

/// Whether a declaration of a file as written is a parameter of its scope line.
pub(crate) fn is_parameter_of_scope(db: Db<'_>, declaration: Declaration) -> bool {
    let head = queries::scope_head(db, declaration.file(db));
    head.is_some_and(|head| head.parameters.iter().any(|parameter| parameter.declaration == declaration))
}

/// Whether each parameter of the scope has a value, so that its functions lower: not of a file as written with a
/// parameter that only an import can set.
pub(crate) fn has_every_parameter(db: Db<'_>, file: SourceFile) -> bool {
    file.is_instance() || queries::scope_head(db, file).is_none_or(|head| head.has_every_default())
}

/// Whether `endless_diagnostics` has the error of an import, whatever its arguments come to on the way.
pub(crate) fn is_import_endless(db: Db<'_>, import: Declaration) -> bool {
    let written = import.written(db);
    queries::program_scopes(db).endless.iter().any(|endless| endless.import == written)
        || imports_circled(db).contains(&written)
}

/// The errors of a file's imports of a scope that has no end of arguments, and of those that give what they need again
/// under other arguments, R-198.
pub(crate) fn endless_diagnostics(db: Db<'_>, file: SourceFile) -> Vec<DeclarationError> {
    let error_of = |import: Declaration, message: String, label: &str| {
        let span = Span { file: FileId(0), ..declaration_name_span(db, import)? };
        let error = Diagnostic::error(Code::InstancesTooDeep, message).with_primary(span, label);
        Some(DeclarationError { declaration: import, error })
    };
    let is_own = |import: &Declaration| import.file(db) == file;
    let endless = &queries::program_scopes(db).endless;
    let endless_errors = endless.iter().filter(|endless| is_own(&endless.import)).filter_map(|endless| {
        let message = match endless.bound {
            ScopesBound::OneFile => {
                format!("this import leads to more than {SCOPES_REPEATED_MAX} sets of arguments for one scope")
            }
            ScopesBound::Steps => {
                format!(
                    "this import repeats on a way of more than {SCOPES_REPEATED_MAX} imports through several scopes"
                )
            }
            ScopesBound::Program => {
                format!("types and defaults of parameters lead to more than {SCOPES_UNDER_FIRST_MAX} sets of arguments")
            }
        };
        error_of(endless.import, message, "each of them sets another")
    });
    let is_endless = |import: &Declaration| endless.iter().any(|endless| endless.import == *import);
    let circled = imports_circled(db).into_iter().filter(|import| is_own(import) && !is_endless(import));
    let circled_errors = circled.filter_map(|import| {
        let message = "what this import gives needs the import again under other arguments".to_owned();
        error_of(import, message, "without an end")
    });
    endless_errors.chain(circled_errors).collect()
}

// ----------------------------------------------------------------------------------------- one set of arguments alone

/// Two imports that give one `@single` scope other arguments: one line under two sets of arguments of its own file may
/// be both.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SingleBroken {
    pub earlier: SingleSet,
    pub later: SingleSet,
}
const _: () = assert!(size_of::<SingleBroken>() == 24);

/// A `@single` scope under the arguments that an import gave it, the import in its file as written.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct SingleSet {
    pub scope: SourceFile,
    pub import: Declaration,
}
const _: () = assert!(size_of::<SingleSet>() == 12);

/// An import met on the walk, and the scope it names.
#[derive(Clone, Copy)]
struct ImportMet {
    import: Declaration,
    target: ScopeTarget,
}
const _: () = assert!(size_of::<ImportMet>() == 16);

/// `singles_broken`'s body: each program of the roots by itself, depth first in the order of the import lines, R-229.
pub(crate) fn singles_broken_build(db: Db<'_>) -> Vec<SingleBroken> {
    let is_single = |file: SourceFile| queries::scope_head(db, file).is_some_and(|head| head.is_single);
    let is_scoped = |file: &SourceFile| !queries::is_outlined(db, *file);
    let scopes = queries::program_scopes(db);
    if scopes.instances.iter().all(|&file| !is_single(file)) {
        return Vec::new();
    }
    let instances: BTreeSet<FileId> = scopes.instances.iter().map(|&file| file_id(file)).collect();
    let mut found: Vec<SingleBroken> = Vec::new();
    let mut reached: BTreeSet<FileId> = BTreeSet::new();
    let roots = queries::program_roots(db);
    for &root in roots.iter().filter(|file| is_scoped(file)) {
        // The program of a root that another imports is a part of that one's.
        if reached.contains(&file_id(root)) {
            continue;
        }
        let mut walked: BTreeSet<FileId> = BTreeSet::from([file_id(root)]);
        let mut first: BTreeMap<FileId, SingleSet> = BTreeMap::new();
        let mut open = imports_met(db, root);
        open.reverse();
        while let Some(ImportMet { import, target }) = open.pop() {
            let file = match target {
                ScopeTarget::File(file) => file,
                ScopeTarget::Directory(directory) => {
                    let mut held = directory_imports(db, import, directory);
                    held.reverse();
                    open.extend(held);
                    continue;
                }
            };
            // What an import without an end leads to is no part of the program.
            if !is_scoped(&file) || file.is_instance() && !instances.contains(&file_id(file)) {
                continue;
            }
            if is_single(file) {
                let later = SingleSet { scope: file, import: import.written(db) };
                let earlier = *first.entry(file_id(file.written(db))).or_insert(later);
                let is_told =
                    |known: &SingleBroken| known.earlier.import == earlier.import && known.later.import == later.import;
                if earlier.scope != file && !found.iter().any(is_told) {
                    found.push(SingleBroken { earlier, later });
                }
            }
            if walked.insert(file_id(file)) {
                let mut inner = imports_met(db, file);
                inner.reverse();
                open.extend(inner);
            }
        }
        reached.extend(walked);
    }
    found
}

/// The imports of a file in source order, one in error left out.
fn imports_met(db: Db<'_>, file: SourceFile) -> Vec<ImportMet> {
    let met = |import: Declaration| {
        let names = declaration_table(db, import);
        let entry = names.entry(declaration_name(db, import), import)?;
        let target = match entry.kind {
            DeclarationKind::Import => scope_bound(db, entry).flatten(),
            DeclarationKind::Alias => pattern_import(db, import, names.text_of(entry.target)),
            DeclarationKind::Constant
            | DeclarationKind::Function
            | DeclarationKind::Type
            | DeclarationKind::Tag
            | DeclarationKind::Clause => None,
        };
        target.map(|target| ImportMet { import, target })
    };
    queries::declarations(db, file).into_iter().filter_map(met).collect()
}

/// The scope that an alias's own import names, under its arguments or bare.
fn pattern_import(db: Db<'_>, alias: Declaration, target: &str) -> Option<ScopeTarget> {
    let (path, bound) = import_split(target)?;
    if target_gives_arguments(target) { import_under_arguments(db, alias) } else { pattern_scope(db, path, bound) }
}

/// The files that the importing file names through a directory's scope, `lib.ring`, each as an import of its own.
fn directory_imports(db: Db<'_>, import: Declaration, directory: SourceDirectory) -> Vec<ImportMet> {
    let binding = declaration_name(db, import);
    let mut found: Vec<ImportMet> = Vec::new();
    let mut path_read = |names: &mut dyn Iterator<Item = &str>| {
        let file = names.next().filter(|&first| first == binding).and_then(|_| file_within(db, directory, names));
        if let Some(target) = file.map(ScopeTarget::File)
            && found.iter().all(|known| known.target != target)
        {
            found.push(ImportMet { import, target });
        }
    };
    for declaration in queries::declarations(db, import.file(db)) {
        let names = declaration_table(db, declaration);
        if let Some(entry) = names.entry(declaration_name(db, declaration), declaration) {
            path_read(&mut names.text_of(entry.target).split('.'));
        }
        let Some(syntax) = queries::declaration_syntax(db, declaration) else { continue };
        let view = View::new(&syntax);
        let nodes = (0..place_index(view.tree.kinds.len())).map(NodeIndex);
        for node in nodes.filter(|&node| view.kind(node) == NodeKind::Member) {
            let path = path_names(&view, node).unwrap_or_default();
            path_read(&mut path.iter().map(|name| name.text));
        }
    }
    found
}

/// The first file on the way that names lead from a directory's scope.
fn file_within(
    db: Db<'_>,
    mut directory: SourceDirectory,
    names: &mut dyn Iterator<Item = &str>,
) -> Option<SourceFile> {
    loop {
        let scopes = queries::directory_scopes(db, directory);
        let [entry] = scopes.named(names.next()?) else { return None };
        match entry.target {
            ScopeTarget::File(file) => return Some(file),
            ScopeTarget::Directory(inner) => directory = inner,
        }
    }
}

/// The errors of a file's imports that give a `@single` scope other arguments than one before them, R-229.
pub(crate) fn single_diagnostics(db: Db<'_>, file: SourceFile) -> Vec<DeclarationError> {
    let broken = queries::singles_broken(db);
    let own = broken.iter().filter(|broken| broken.later.import.file(db) == file);
    own.filter_map(|&SingleBroken { earlier, later }| {
        let span = declaration_name_span(db, later.import)?;
        let name = scope_name(db, later.scope);
        let message = format!("`{name}` is `@single`, and this import gives it a second set of arguments");
        let label_of = |which: &str, set: SingleSet| format!("the {which} set, `{}`", scope_name_shown(db, set.scope));
        let mut error = Diagnostic::error(Code::NameTaken, message)
            .with_primary(Span { file: FileId(0), ..span }, label_of("second", later));
        if let Some(first) = declaration_name_span(db, earlier.import) {
            error = error.with_secondary(first, label_of("first", earlier));
        }
        Some(DeclarationError { declaration: later.import, error })
    })
    .collect()
}

// ------------------------------------------------------------------------------------------ a parameter under arguments

/// What the import gave a declaration that is a parameter of a file under arguments; `None` for one that takes its
/// default and for every other declaration.
pub(crate) fn argument_given(db: Db<'_>, declaration: Declaration) -> Option<&Value> {
    let arguments = declaration.file(db).arguments(db);
    if arguments.is_empty() || declaration.owner(db).is_some() || declaration.ordinal(db) != 0 {
        return None;
    }
    let argument = arguments.iter().find(|argument| argument.name == declaration.name(db))?;
    let is_parameter = queries::scope_head(db, declaration.file(db).written(db))?
        .parameters
        .iter()
        .any(|parameter| parameter.declaration.signature(db) == declaration.signature(db));
    is_parameter.then_some(&argument.value)
}

/// The arguments a file stands under as its symbols write them, `(slots = 1024)`, R-025, in the order of the scope
/// line.
pub(crate) fn arguments_symbol_build(db: Db<'_>, file: SourceFile) -> String {
    arguments_format(db, file, value_symbol)
}

/// The name a message gives a scope beside others of its file: with the arguments it stands under.
pub(crate) fn scope_name_shown(db: Db<'_>, file: SourceFile) -> String {
    let name = scope_name(db, file);
    if file.is_instance() { format!("{name}{}", arguments_format(db, file, value_shown)) } else { name }
}

fn arguments_format(db: Db<'_>, file: SourceFile, value_format: fn(Db<'_>, Type, &Value) -> String) -> String {
    let Some(head) = queries::scope_head(db, file.written(db)) else { return String::new() };
    let mut shown = Vec::with_capacity(file.arguments(db).len());
    for parameter in &head.parameters {
        let declaration = parameter.declaration.within(db, file);
        let Some(value) = argument_given(db, declaration) else { continue };
        let written = parameter_type(db, declaration).unwrap_or(Type::ERROR);
        shown.push(format!("{} = {}", declaration_name(db, declaration), value_format(db, written, value)));
    }
    format!("({})", shown.join(", "))
}

/// The body of such a parameter: nothing runs for it, and it names the functions its value holds.
pub(super) fn given_body(value: &Value) -> CheckedBody {
    let callees = value.objects().iter().filter_map(|object| object.function).collect();
    CheckedBody { callees, ..CheckedBody::default() }
}

/// The body of a constant whose value the compiler writes, which reads what that value refers to.
pub(super) fn described_body(db: Db<'_>, instance: Instance) -> CheckedBody {
    let FunctionCode::Constant(given) = queries::function_bytecode(db, instance) else { return CheckedBody::default() };
    given.outcome.as_ref().map_or_else(|_| CheckedBody::default(), given_body)
}

/// Two types that are to be alike.
#[derive(Clone, Copy)]
struct TypePair {
    left: Type,
    right: Type,
}
const _: () = assert!(size_of::<TypePair>() == 8);

/// The types of two lists, one with the other; `None` where the lists are of other lengths.
fn types_pair(left: Vec<Type>, right: Vec<Type>) -> Option<Vec<TypePair>> {
    let is_equal = left.len() == right.len();
    is_equal.then(|| left.into_iter().zip(right).map(|(left, right)| TypePair { left, right }).collect())
}

/// Whether two types hold the same bytes with the same meaning: the same type but for declarations of one file under
/// two sets of arguments, whose members are looked at in turn.
fn types_alike(db: Db<'_>, left: Type, right: Type) -> bool {
    let mut met: BTreeSet<[u32; 2]> = BTreeSet::new();
    let mut open = vec![TypePair { left, right }];
    while let Some(pair) = open.pop() {
        if pair.left == pair.right || !met.insert([pair.left.index(), pair.right.index()]) {
            continue;
        }
        let Some(needed) = pairs_needed(db, pair) else { return false };
        open.extend(needed);
    }
    true
}

/// The types that have to be alike so that two are; `None` for two that differ by themselves.
fn pairs_needed(db: Db<'_>, TypePair { left, right }: TypePair) -> Option<Vec<TypePair>> {
    let Some((left_declaration, left_arguments)) = left.as_declared(db) else {
        if !keys_alike(db, left, right) {
            return None;
        }
        return types_pair(left.parts(db).collect(), right.parts(db).collect());
    };
    let (right_declaration, right_arguments) = right.as_declared(db)?;
    if left_declaration.written(db) != right_declaration.written(db) {
        return None;
    }
    let mut needed = types_pair(left_arguments.types(db).collect(), right_arguments.types(db).collect())?;
    needed.extend(members_pair(db, left, right)?);
    Some(needed)
}

/// Whether two types that are no declared ones differ in their parts alone.
fn keys_alike(db: Db<'_>, left: Type, right: Type) -> bool {
    let left = left.key(db);
    let right = right.key(db);
    if std::mem::discriminant(left) != std::mem::discriminant(right) {
        return false;
    }
    match left {
        TypeKey::Pointer { mutable, .. } => {
            matches!(right, TypeKey::Pointer { mutable: other, .. } if other == mutable)
        }
        TypeKey::Variant { name, .. } => matches!(right, TypeKey::Variant { name: other, .. } if other == name),
        TypeKey::Function { .. }
        | TypeKey::CFunction(_)
        | TypeKey::Union(_)
        | TypeKey::Tuple(_)
        | TypeKey::Storage { .. } => true,
        // Equal ones are one type.
        TypeKey::Error
        | TypeKey::Scalar(_)
        | TypeKey::Lanes(_)
        | TypeKey::Named(_)
        | TypeKey::VariantBare(_)
        | TypeKey::ListEnd
        | TypeKey::List { .. }
        | TypeKey::Instance { .. }
        | TypeKey::Parameter(_)
        | TypeKey::Value(_)
        | TypeKey::KnownFunction(_)
        | TypeKey::Member { .. } => false,
    }
}

/// The types of the members of one declared type in two files, pair by pair; `None` where their members differ.
fn members_pair(db: Db<'_>, left: Type, right: Type) -> Option<Vec<TypePair>> {
    let left_members = members_of(db, left);
    let right_members = members_of(db, right);
    if let (Members::Values(left), Members::Values(right)) = (&left_members, &right_members) {
        return (left == right).then(Vec::new);
    }
    let types_of = |members: &Members, declared: Type| {
        let mut types = member_types(members);
        types.extend(base_type(db, declared));
        types
    };
    types_pair(types_of(&left_members, left), types_of(&right_members, right))
}

/// The type that a distinct type is made of.
fn base_type(db: Db<'_>, declared: Type) -> Option<Type> {
    let (declaration, _) = declared.as_declared(db)?;
    let signature = queries::declaration_signature(db, declaration);
    if let SignatureKind::Distinct { base, .. } = signature.kind { Some(base) } else { None }
}

fn member_types(members: &Members) -> Vec<Type> {
    match members {
        Members::Fields(fields) | Members::Overlaid(fields) => fields.iter().map(|field| field.field_type).collect(),
        // A variant without a payload stands beside itself, since both files write the same variants.
        Members::Variants(variants) => variants.iter().filter_map(|variant| variant.payload).collect(),
        Members::Values(_) | Members::Error | Members::None => Vec::new(),
    }
}
