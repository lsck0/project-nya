//! Names, R-258, and what they give: the lookup in a file, the prelude and the scalars, a path through scopes, an alias
//! followed to what it names, a local's scope, a declaration used as a value, and `let`.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use harness::intern::NameId;

use super::candidates::{AttachedKey, attached_in, attachment_unreached};
use super::clauses::is_declared_as;
use super::generics::{self, CompileTimeKind, CompileTimeParameter, Members, ParameterMeaning, members_of};
use super::open_values::OpenPart;
use super::operators::is_alike;
use super::patterns::variant_find;
use super::scope_parameters::{
    has_every_parameter, holds_arguments, import_as_written, import_under_arguments, parameters_unset,
};
use super::scopes::{self, Told, signature_told};
use super::shaders::GpuMark;
use super::{
    AttachedSignature, BodyChecker, BodyConstants, CONTEXT_NAME, Db, Expression, Implementation, Local, NEEDS_MAX,
    Owner, Place, SignatureKind, Statement, Type, View, name_lost, prelude,
};
use super::{declaration_kind, declaration_name_span, declaration_table, scope_name};
use crate::database::{
    self as queries, BLOCK_NONE, Declaration, DeclarationKind, DeclarationTable, Expands, Instance, LITERAL_NAME,
    LocalUse, NameEntry, ScopeTarget, SourceFile, TAG_NAME_START, declaration_index, declaration_name, name_intern,
    name_text,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::exact::{FoldValue, Form};
use crate::expand::Expansion;
use crate::interpret::{body_asks, body_asks_set};
use crate::lang::{self, Lanes, Scalar, TYPE_OF_TYPES};
use crate::query::{Seen, Target};
use crate::syntax::{NodeIndex, NodeKind, TokenIndex, TokenKind};

/// Where a name is looked up: in a file and, inside a function, in the constants of the blocks around it first. In a tag
/// `context` is the scope `std/context`, R-200.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Scope {
    pub(super) file: SourceFile,
    /// The file of `language/core`, whose public names every scope sees, asked for once rather than for each name.
    prelude: Option<SourceFile>,
    /// The function and the block of its body, by its index in the function's `BodyTable`.
    pub(super) block: Option<(Declaration, u32)>,
    /// The entry in that `BodyTable` of the constant whose own type, signature or value looks the name up: a local
    /// around it hides the prelude's names from it, R-210.
    constant: Option<u32>,
    /// The function whose body is being checked, which reads its own compile time parameters by their arguments.
    checked_function: Option<Declaration>,
    is_tag: bool,
}

impl Scope {
    /// A file's scope, outside any body.
    pub(super) fn whole(db: Db<'_>, file: SourceFile) -> Self {
        Self { file, prelude: prelude(db), block: None, constant: None, checked_function: None, is_tag: false }
    }

    /// The scope a declaration's body looks names up in, past the locals of its own: no local of a body around it.
    pub(super) fn around(db: Db<'_>, declaration: Declaration) -> Self {
        Self { constant: None, ..Self::of(db, declaration) }
    }

    /// The scope a declaration stands in, as its own type, signature and value see it.
    pub(super) fn of(db: Db<'_>, declaration: Declaration) -> Self {
        let place = declaration.owner(db).and_then(|owner| {
            let table = queries::body_declarations(db, owner);
            let mut positions = table.names.named(declaration_name(db, declaration));
            let position = positions.find(|&position| table.names.ordered(position).declaration == declaration)?;
            let entry = table.names.order[position];
            Some((owner, table.entry_blocks[entry as usize], entry))
        });
        Self {
            file: declaration.file(db),
            prelude: prelude(db),
            block: place.map(|(owner, block, _)| (owner, block)),
            constant: place.map(|(.., entry)| entry),
            checked_function: None,
            is_tag: declaration_name(db, declaration).starts_with(TAG_NAME_START),
        }
    }

    /// Whether `name` is that of a local the constant looking it up stands under.
    fn is_local(self, db: Db<'_>, name: &str) -> bool {
        let Some(((owner, _), entry)) = self.block.zip(self.constant) else { return false };
        queries::body_declarations(db, owner).is_local(entry, name)
    }

    /// The constants of the innermost block that declares `name`, through the functions around it.
    pub(super) fn constants_find(self, db: Db<'_>, name: &str) -> Option<Named> {
        let mut scope = self;
        while let Some((owner, innermost)) = scope.block {
            let table = queries::body_declarations(db, owner);
            let mut block = innermost;
            while block != BLOCK_NONE {
                let positions = table.named(name, block);
                if !positions.is_empty() {
                    return Some(Named {
                        names: table.names.clone(),
                        positions: Positions::Run(positions),
                        public_only: false,
                    });
                }
                block = table.parents[block as usize];
            }
            scope = Self::of(db, owner);
        }
        None
    }

    /// Whether `name` is a compile time parameter, `$T`, of a function around the one being checked, R-051.
    pub(super) fn is_function_parameter(self, db: Db<'_>, name: &str) -> bool {
        let mut scope = self;
        while let Some((owner, _)) = scope.block {
            // A constant takes none.
            let is_function = declaration_kind(db, owner) == Some(DeclarationKind::Function);
            if is_function && self.checked_function != Some(owner) && declares_parameter(db, owner, name) {
                return true;
            }
            scope = Self::of(db, owner);
        }
        false
    }

    /// Asks for the signatures of the functions around, whose forms of a later phase come before the error of a name
    /// that nothing declares.
    fn functions_around_read(self, db: Db<'_>) {
        let mut scope = self;
        while let Some((owner, _)) = scope.block {
            let is_function = declaration_kind(db, owner) == Some(DeclarationKind::Function);
            if is_function && self.checked_function != Some(owner) {
                queries::declaration_signature(db, owner);
            }
            scope = Self::of(db, owner);
        }
    }
}

/// Whether a function declares `$name` or `name: type` in its signature.
fn declares_parameter(db: Db<'_>, function: Declaration, name: &str) -> bool {
    let names = queries::compile_time_names(db, function);
    names.binary_search_by(|&parameter| name_text(db, parameter).cmp(name)).is_ok()
}

/// Whether a node is the type of a type, `type` or an alias of it, in parentheses or not, as `scope` sees it, R-210.
pub(super) fn names_type_of_types(db: Db<'_>, scope: Scope, view: &View<'_>, node: NodeIndex) -> bool {
    let mut written = node;
    while view.kind(written) == NodeKind::Paren {
        let Some(inside) = view.slot(written, 0) else { return false };
        written = inside;
    }
    if !matches!(view.kind(written), NodeKind::Identifier | NodeKind::Member) {
        return false;
    }
    // Most names of types are the language's own, which need no search.
    let text = view.token_text(written);
    if view.kind(written) == NodeKind::Identifier && lang::is_type_name(text) {
        return text == TYPE_OF_TYPES;
    }
    if view.kind(written) == NodeKind::Identifier {
        // A type that the file declares hides no alias, R-210, and the search of the prelude is spared.
        let is_own_type =
            Named::find(db, scope.file, text, false).is_some_and(|own| own.kind() != DeclarationKind::Alias);
        return !is_own_type && name_find(db, scope, text) == Found::TypeOfTypes;
    }
    let Some(names) = path_names(view, written) else { return false };
    let walk = texts_walk(db, scope, names.iter().map(|name| name.text));
    walk.found == Found::TypeOfTypes && walk.steps.len() == names.len()
}

/// `compile_time_names`' body.
pub(crate) fn compile_time_names_build(db: Db<'_>, function: Declaration) -> Arc<[NameId]> {
    let Some(syntax) = queries::signature_syntax(db, function) else { return Arc::default() };
    let view = View::new(&syntax);
    let scope = Scope::of(db, function);
    let nodes = (0..scopes::row_number(syntax.tree.kinds.len())).map(NodeIndex);
    let is_type =
        |node: NodeIndex| view.slot(node, 1).is_some_and(|written| names_type_of_types(db, scope, &view, written));
    let declared = nodes.filter(|&node| {
        let kind = view.kind(node);
        kind == NodeKind::CompileTime || kind == NodeKind::Parameter && is_type(node)
    });
    let written = declared.filter_map(|node| view.slot(node, 0));
    let mut names: Vec<NameId> = written.map(|written| name_intern(db, view.token_text(written))).collect();
    names.sort_unstable_by_key(|&name| name_text(db, name));
    names.into()
}

/// The declarations a name found in one file, in source order, its public ones alone when `public_only`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Named {
    names: Arc<DeclarationTable>,
    positions: Positions,
    public_only: bool,
}

/// Where a table's order holds a name's declarations: side by side, or, for a type's member, whose declarations may
/// name the type by any alias of it, one by one.
#[derive(Clone, PartialEq, Eq, Debug)]
enum Positions {
    Run(Range<usize>),
    Listed(Vec<u32>),
}

impl Positions {
    fn get(&self, index: usize) -> Option<usize> {
        match self {
            Self::Run(range) => range.clone().nth(index),
            Self::Listed(positions) => positions.get(index).map(|&position| position as usize),
        }
    }

    fn iter(&self) -> impl Iterator<Item = usize> {
        (0..).map_while(|index| self.get(index))
    }
}

impl Named {
    /// The declarations of `name` in a file; `None` when it has none.
    pub(super) fn find(db: Db<'_>, file: SourceFile, name: &str, public_only: bool) -> Option<Self> {
        let names = queries::names_of(db, file, name);
        let positions = names.named(name);
        let first = positions.clone().find(|&position| names.ordered(position).public || !public_only)?;
        Some(Self { positions: Positions::Run(first..positions.end), names, public_only })
    }

    /// The declarations at `positions`; `None` when there is none to see.
    fn listed(names: Arc<DeclarationTable>, positions: &[u32], public_only: bool) -> Option<Self> {
        let seen = |position: &u32| names.ordered(*position as usize).public || !public_only;
        let positions: Vec<u32> = positions.iter().copied().filter(seen).collect();
        (!positions.is_empty()).then_some(Self { names, positions: Positions::Listed(positions), public_only })
    }

    /// A declaration by itself, whatever else has its name.
    fn one(db: Db<'_>, declaration: Declaration) -> Self {
        let names = declaration_table(db, declaration);
        let mut positions = names.named(declaration_name(db, declaration));
        let position = positions.find(|&position| names.ordered(position).declaration == declaration);
        let first = position.expect("a declaration stands in its own table");
        Self { positions: Positions::Run(first..first + 1), names, public_only: false }
    }

    pub(super) fn first_entry(&self) -> &NameEntry {
        let first = self.positions.get(0).expect("a name found has a declaration");
        self.names.ordered(first)
    }

    pub(crate) fn entries(&self) -> impl Iterator<Item = &NameEntry> {
        let public_only = self.public_only;
        self.positions
            .iter()
            .map(|position| self.names.ordered(position))
            .filter(move |entry| entry.public || !public_only)
    }

    /// The functions among them, the overloads of one name.
    pub(super) fn functions(&self) -> Vec<Declaration> {
        let functions = self.entries().filter(|entry| entry.kind == DeclarationKind::Function);
        functions.map(|entry| entry.declaration).collect()
    }

    /// The first declaration in source order, which a type, a value or a scope name means.
    pub(super) fn first(&self) -> Declaration {
        self.first_entry().declaration
    }

    pub(super) fn kind(&self) -> DeclarationKind {
        self.first_entry().kind
    }
}

/// What a name finds, an alias followed to what it names. `Unset` is a file that a directory's scope holds and whose
/// scope line has a parameter without a default, which an import has to set, R-229.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Found {
    Declarations(Named),
    /// A scope no declaration of its own binds: one a directory's scope holds, R-021.
    Scope(ScopeTarget),
    Scalar(Scalar),
    /// A built-in vector or matrix, R-045.
    Lanes(Lanes),
    TypeOfTypes,
    /// A declaration of an imported file that is not `pub`, R-022.
    Private(Declaration),
    Unset(SourceFile),
    /// A mark of `std/gpu`, R-092.
    Mark(GpuMark),
    /// Nothing; `silent` when a diagnostic elsewhere says why, a syntax error or a failed read that could have lost it
    /// among them.
    Nothing {
        silent: bool,
    },
}

impl Found {
    /// The declaration this means as a type, a value or a scope.
    pub(super) fn declaration(&self) -> Option<Declaration> {
        match self {
            Self::Declarations(named) => Some(named.first()),
            _ => None,
        }
    }

    /// Every declaration this is, the overloads of a function each; none for what is no declaration.
    pub(super) fn declarations(&self) -> Vec<Declaration> {
        match self {
            Self::Declarations(named) => named.entries().map(|entry| entry.declaration).collect(),
            _ => Vec::new(),
        }
    }

    fn is_declared_type(&self) -> bool {
        matches!(self, Self::Declarations(named) if named.kind() == DeclarationKind::Type)
    }

    /// Whether a syntax error stands in the declaration this means, so it may not be what the text says.
    pub(super) fn is_faulty(&self) -> bool {
        matches!(self, Self::Declarations(named) if named.first_entry().faulty)
    }

    /// Whether `declaration` of a file as written is this under any arguments, or one of the overloads it is.
    pub(crate) fn means(&self, db: Db<'_>, declaration: Declaration) -> bool {
        let is_it = |entry: &NameEntry| entry.declaration.written(db) == declaration;
        matches!(self, Self::Declarations(named) if named.entries().any(is_it))
    }

    /// The scope this names, its target `None` when a diagnostic elsewhere says why it has none; `None` for what is no
    /// scope.
    pub(crate) fn scope(&self, db: Db<'_>) -> Option<Option<ScopeTarget>> {
        match self {
            Self::Scope(target) => Some(Some(*target)),
            Self::Nothing { silent: true } => Some(None),
            Self::Declarations(named) if named.kind() == DeclarationKind::Import => {
                Some(import_scope_named(db, named.first()))
            }
            _ => None,
        }
    }

    /// The error of a name that finds nothing its file may name, `what` the kind of thing wanted; `None` for any other
    /// name and for one reported elsewhere.
    pub(super) fn missing(&self, db: Db<'_>, what: &str, name: &str, span: Span) -> Option<Diagnostic> {
        let is_value = what == "declaration" || what.ends_with("value");
        match self {
            Self::Nothing { silent: false } if is_value && name == CONTEXT_NAME && has_context(db) => {
                let message = "a constant is computed at compile time, and only a function has a `context`".to_owned();
                Some(Diagnostic::error(Code::KindWrong, message).with_primary(span, "outside every function"))
            }
            Self::Nothing { silent: false } => {
                let message = format!("no {what} named `{name}`");
                Some(Diagnostic::error(Code::NameUnknown, message).with_primary(span, "not found"))
            }
            Self::Private(declaration) => {
                let scope = scope_name(db, declaration.file(db));
                let mut error = Diagnostic::error(Code::NameUnknown, format!("`{name}` is not `pub` in `{scope}`"))
                    .with_primary(span, "seen only inside its scope");
                if let Some(declared) = declaration_name_span(db, *declaration) {
                    error = error.with_secondary(declared, "declared here without `pub`");
                }
                Some(error)
            }
            Self::Unset(file) => {
                let unset = parameters_unset(db, *file);
                let message = format!("`{name}` has no value here for {unset}, which only an import sets");
                let error = Diagnostic::error(Code::FieldMissing, message).with_primary(span, "read without it");
                Some(error.with_help(format!("import the file of `{name}` by its path with an argument for each")))
            }
            _ => None,
        }
    }
}

/// A name in a scope, R-258: the constants of the blocks around it, innermost first, the compile time parameters of the
/// functions around it, the file's own declarations, then the prelude's public ones, then the scalars and the vectors.
pub(super) fn name_find(db: Db<'_>, scope: Scope, name: &str) -> Found {
    alias_follow(db, name_declared(db, scope, name))
}

/// `name_find` before an alias it finds is followed. `_` declares no name, R-064, and a name that shadows the prelude's
/// or the language's own has its error where it is declared, R-210, and no other where it is used; so has a local's name
/// in a constant, in the check of the body that holds both.
pub(super) fn name_declared(db: Db<'_>, scope: Scope, name: &str) -> Found {
    if name == "_" {
        return Found::Nothing { silent: false };
    }
    let Scope { file, prelude: core, .. } = scope;
    let of_blocks = scope.constants_find(db, name);
    // A body's constant reads the parameter, R-210, once it is instantiated with the function around it.
    if of_blocks.is_none() && scope.is_function_parameter(db, name) {
        harness::not_supported("P5");
    }
    let outer = || {
        // Most names of types are a scalar's, which the prelude declares none of, R-210, and need no search of it.
        if let Some(scalar) = Scalar::from_name(name) {
            return Some(Found::Scalar(scalar));
        }
        let core = core.filter(|&core| core != file);
        let public = core.and_then(|core| Named::find(db, core, name, true)).map(Found::Declarations);
        public
            .or_else(|| Lanes::from_name(name).map(Found::Lanes))
            .or_else(|| (name == TYPE_OF_TYPES).then_some(Found::TypeOfTypes))
    };
    match of_blocks.or_else(|| Named::find(db, file, name, false)) {
        Some(_) if outer().is_some() => Found::Nothing { silent: true },
        Some(own) => Found::Declarations(own),
        None if !lang::is_type_name(name) && scope.is_local(db, name) => Found::Nothing { silent: true },
        None => outer().or_else(|| context_scope(db, scope, name)).unwrap_or_else(|| Found::Nothing {
            silent: name_lost(db, file, name) || core.is_some_and(|core| name_lost(db, core, name)),
        }),
    }
}

/// The scope `std/context` under the name that a tag gives it, `#context.Field`, without an import, R-200.
fn context_scope(db: Db<'_>, scope: Scope, name: &str) -> Option<Found> {
    if !scope.is_tag || name != CONTEXT_NAME {
        return None;
    }
    let context = queries::language_item(db, CONTEXT_NAME)?;
    Some(Found::Scope(ScopeTarget::File(context.file(db))))
}

/// Whether the program holds the type of `context`.
fn has_context(db: Db<'_>) -> bool {
    queries::language_item(db, CONTEXT_NAME).is_some()
}

/// A name of an imported scope: a file's public declarations or a directory's scopes; nothing to say when the import
/// names no scope of the program.
fn member_declared(db: Db<'_>, target: Option<ScopeTarget>, name: &str) -> Found {
    match target {
        None => Found::Nothing { silent: true },
        Some(_) if name == "_" => Found::Nothing { silent: false },
        Some(ScopeTarget::File(file)) => match Named::find(db, file, name, true) {
            Some(public) => Found::Declarations(public),
            None => match Named::find(db, file, name, false) {
                Some(private) => Found::Private(private.first()),
                None => match GpuMark::find(db, file, name) {
                    Some(mark) => Found::Mark(mark),
                    None => Found::Nothing { silent: name_lost(db, file, name) },
                },
            },
        },
        Some(ScopeTarget::Directory(directory)) => {
            let held = queries::directory_scopes(db, directory);
            match held.named(name) {
                [entry] => match entry.target {
                    ScopeTarget::File(file) if !has_every_parameter(db, file) => Found::Unset(file),
                    ScopeTarget::File(_) | ScopeTarget::Directory(_) => Found::Scope(entry.target),
                },
                [] => Found::Nothing { silent: held.name_lost },
                // Two scopes of one name are an error at their stated names, R-021.
                _ => Found::Nothing { silent: true },
            }
        }
    }
}

/// What an alias names, anything else unchanged.
fn alias_follow(db: Db<'_>, found: Found) -> Found {
    match alias_of(&found) {
        Some(alias) => alias_named(db, alias),
        None => found,
    }
}

/// Whether the names this thread follows lead through an import with arguments into the file as written, whose
/// declarations have the names and the syntax that they have under any arguments, `names_as_written`.
pub(crate) fn are_names_as_written(db: Db<'_>) -> bool {
    body_asks().reads_as_written && queries::program_gives_arguments(db)
}

/// Runs `read` with the names it follows read as written, so that it asks for no argument's value: what a declaration
/// needs is the same under any arguments, and finite where the scopes are not. A program that gives none reads them
/// so anyway.
pub(crate) fn names_as_written<Answer, Read>(read: Read) -> Answer
where
    Read: FnOnce() -> Answer,
{
    /// What the names were read as before, also where a phase's end unwinds.
    struct Before {
        reads_as_written: bool,
    }
    impl Drop for Before {
        fn drop(&mut self) {
            body_asks_set(body_asks().reading_as_written(self.reads_as_written));
        }
    }
    let asks = body_asks();
    let _before = Before { reads_as_written: asks.reads_as_written };
    body_asks_set(asks.reading_as_written(true));
    read()
}

/// What an alias names, as the names of this thread are read.
pub(super) fn alias_named(db: Db<'_>, alias: Declaration) -> Found {
    if are_names_as_written(db) {
        queries::alias_as_written(db, alias.written(db))
    } else {
        queries::alias_target(db, alias)
    }
}

/// The scope an import names, as the names of this thread are read; `None` when a diagnostic elsewhere says why it has
/// none.
fn import_scope_named(db: Db<'_>, import: Declaration) -> Option<ScopeTarget> {
    if are_names_as_written(db) && holds_arguments(db, import) {
        return import_as_written(db, import);
    }
    match queries::declaration_signature(db, import).kind {
        SignatureKind::Import(target) => target,
        _ => None,
    }
}

/// The alias a name found, before it is followed.
fn alias_of(found: &Found) -> Option<Declaration> {
    match found {
        Found::Declarations(named) if named.kind() == DeclarationKind::Alias => Some(named.first()),
        _ => None,
    }
}

/// The scope a declaration binds, as an import or as an alias of one, its target `None` when a diagnostic elsewhere
/// says why it has none; `None` for a declaration of anything else.
pub(crate) fn scope_bound(db: Db<'_>, entry: &NameEntry) -> Option<Option<ScopeTarget>> {
    match entry.kind {
        DeclarationKind::Import => Some(import_scope_named(db, entry.declaration)),
        DeclarationKind::Alias => alias_named(db, entry.declaration).scope(db),
        DeclarationKind::Function
        | DeclarationKind::Constant
        | DeclarationKind::Type
        | DeclarationKind::Tag
        | DeclarationKind::Clause => None,
    }
}

/// How far a path of names, `scope.inner.name`, leads.
pub(super) struct Walk {
    /// What each name reached declares, an alias itself rather than what it names; `None` for one that finds no
    /// declaration of its own. Shorter than the path when a name before the last is no scope.
    pub steps: Vec<Option<Declaration>>,
    /// What the last name reached finds.
    pub found: Found,
}

impl Walk {
    /// Follows `names` from what `found` is, for a file, and counts `found`'s own step when `whole`.
    fn over<'name>(
        db: Db<'_>,
        file: SourceFile,
        mut found: Found,
        names: impl Iterator<Item = &'name str>,
        whole: bool,
    ) -> Self {
        let mut steps = if whole { vec![found.declaration()] } else { Vec::new() };
        found = alias_follow(db, found);
        for name in names {
            let member = member_of(db, file, &found, name, &|alias| Some(alias_named(db, alias)));
            let Ok(Some(member)) = member else { break };
            steps.push(member.declaration());
            found = alias_follow(db, member);
        }
        Self { steps, found }
    }
}

/// What an alias names, `None` when it is still to be followed.
type Followed<'follow> = &'follow dyn Fn(Declaration) -> Option<Found>;

/// A name after `found.` as a file sees it, an alias itself; `None` when `found` is no scope and no type, or the name is
/// that of a value of the enum `found`, and the error an alias to follow first.
fn member_of(
    db: Db<'_>,
    file: SourceFile,
    found: &Found,
    name: &str,
    followed: Followed<'_>,
) -> Result<Option<Found>, Declaration> {
    match (found.scope(db), found) {
        (Some(target), _) => Ok(Some(member_declared(db, target, name))),
        (None, Found::Declarations(named)) if named.kind() == DeclarationKind::Type => {
            let member = type_member(db, file, named.first(), name, followed)?;
            let is_unknown = member == (Found::Nothing { silent: false });
            if !is_unknown || !is_declared_as(db, named.first(), NodeKind::Enum) {
                return Ok(Some(member));
            }
            let values = queries::enum_value_names(db, named.first());
            let is_value = values.binary_search_by(|&value| name_text(db, value).cmp(name)).is_ok();
            Ok((!is_value).then_some(member))
        }
        (None, Found::Scalar(scalar)) => Ok(Some(scalar_member(db, file, *scalar, name))),
        _ => Ok(None),
    }
}

/// A member of a declared type, `const Counter.doubled := ...`, R-210, which stands in the type's own scope; seen from
/// another file when it is `pub`, R-022.
pub(super) fn type_member(
    db: Db<'_>,
    file: SourceFile,
    owner: Declaration,
    name: &str,
    followed: Followed<'_>,
) -> Result<Found, Declaration> {
    let OwnMembers { table, positions } = type_members(db, owner, name, followed)?;
    let declared = owner.file(db);
    let Some(&first) = positions.first() else {
        return Ok(Found::Nothing { silent: name_lost(db, declared, name) });
    };
    let private = table.ordered(first as usize).declaration;
    Ok(Named::listed(table, &positions, declared != file).map_or(Found::Private(private), Found::Declarations))
}

/// The declarations a type's members named `name` stand among: its scope's or, in an outlined file, those of the member's
/// whole name, `Counter.doubled`.
fn member_table(db: Db<'_>, owner: Declaration, name: &str) -> Arc<DeclarationTable> {
    match owner.owner(db) {
        None => queries::names_of_parts(db, owner.file(db), [declaration_name(db, owner), ".", name]),
        Some(function) => queries::body_declarations(db, function).names.clone(),
    }
}

/// A type's members of one name. `positions` says where the table's order holds them.
pub(super) struct OwnMembers {
    pub table: Arc<DeclarationTable>,
    pub positions: Vec<u32>,
}

/// A type's members named `name` in their `member_table`, in source order: those declared by the type's own name or, in
/// a file read whole, by any alias of it.
pub(super) fn type_members(
    db: Db<'_>,
    owner: Declaration,
    name: &str,
    followed: Followed<'_>,
) -> Result<OwnMembers, Declaration> {
    let scope = Scope::around(db, owner);
    let table = member_table(db, owner, name);
    let blocks = scope.block.map(|(function, block)| (queries::body_declarations(db, function), block));
    // What the file itself declares as a type is no alias, which its entries tell without a lookup.
    let is_type_of_file = |holder: &str| {
        let mut named = table.named(holder).map(|position| table.ordered(position)).peekable();
        blocks.is_none()
            && named.peek().is_some()
            && named.all(|entry| entry.kind == DeclarationKind::Type && !entry.faulty)
    };
    let mut positions = Vec::new();
    for &position in table.members_named(name) {
        let is_here = blocks
            .as_ref()
            .is_none_or(|(body, block)| body.entry_blocks[table.order[position as usize] as usize] == *block);
        let Some((holder, _)) = table.text_of(table.ordered(position as usize).name).rsplit_once('.') else { continue };
        if holder != declaration_name(db, owner) && is_type_of_file(holder) {
            continue;
        }
        let is_own = is_here
            && (holder == declaration_name(db, owner)
                || match alias_of(&name_declared(db, scope, holder)) {
                    Some(alias) => followed(alias).ok_or(alias)?.declaration() == Some(owner),
                    None => false,
                });
        if is_own {
            positions.push(position);
        }
    }
    Ok(OwnMembers { table, positions })
}

/// The functions that the scope of `attached`, another than its type `owner`'s, attaches to that type under its name, in
/// source order, whichever alias of the type each declares.
fn foreign_attachments(db: Db<'_>, attached: Declaration, owner: Declaration) -> OwnMembers {
    let table = declaration_table(db, attached);
    let name = declaration_name(db, attached).rsplit_once('.').map_or("", |(_, member)| member);
    let body = attached.owner(db).map(|function| queries::body_declarations(db, function));
    let block_of = |position: u32| body.as_ref().map(|body| body.entry_blocks[table.order[position as usize] as usize]);
    let named = table.members_named(name);
    let own = named.iter().find(|&&position| table.ordered(position as usize).declaration == attached);
    let block = own.and_then(|&position| block_of(position));
    let is_attached = |&position: &u32| {
        block_of(position) == block && member_owner(db, table.ordered(position as usize).declaration) == Some(owner)
    };
    let positions = named.iter().copied().filter(is_attached).collect();
    OwnMembers { table, positions }
}

/// The type a member's declaration names, `None` for no member and for one whose holder is no type.
pub(super) fn member_owner(db: Db<'_>, member: Declaration) -> Option<Declaration> {
    let (holder, _) = declaration_name(db, member).rsplit_once('.')?;
    let holder: Vec<&str> = holder.split('.').collect();
    let owner = path_walk(db, Scope::of(db, member), &holder).found.declaration()?;
    (declaration_kind(db, owner) == Some(DeclarationKind::Type)).then_some(owner)
}

/// A member's name after its type's own, whichever alias of the type its declaration names, so its symbol is one,
/// R-025.
pub(super) fn member_name(db: Db<'_>, member: Declaration) -> Option<String> {
    let owner = member_owner(db, member)?;
    let (_, name) = declaration_name(db, member).rsplit_once('.')?;
    Some(format!("{}.{name}", declaration_name(db, owner)))
}

/// A member of a scalar type, `u32.maximum`, which the prelude's file declares, since no file declares the type.
fn scalar_member(db: Db<'_>, file: SourceFile, owner: Scalar, name: &str) -> Found {
    let Some(core) = prelude(db) else { return Found::Nothing { silent: true } };
    let member = format!("{}.{name}", owner.name());
    if let Some(visible) = Named::find(db, core, &member, core != file) {
        return Found::Declarations(visible);
    }
    match Named::find(db, core, &member, false) {
        Some(private) => Found::Private(private.first()),
        None => Found::Nothing { silent: name_lost(db, core, &member) },
    }
}

/// The constant or type `name` attached to a type, an alias followed to what it names, as the file `asking` sees it,
/// one that is not `pub` being private to its own, R-222.
pub(super) fn type_constant_seen(db: Db<'_>, asking: SourceFile, owner: Type, name: &str) -> Found {
    let found = match (owner.as_scalar(), owner.as_declared(db)) {
        (Some(scalar), _) => scalar_member(db, asking, scalar, name),
        (None, Some((declaration, _))) => {
            let member = type_member(db, asking, declaration, name, &|alias| Some(alias_named(db, alias)));
            member.unwrap_or(Found::Nothing { silent: true })
        }
        (None, None) => Found::Nothing { silent: owner.is_error() },
    };
    alias_follow(db, found)
}

/// The attachment `name` of a type that none of `files` sees, R-222; `None` for one that a file sees and where the type
/// has none.
pub(super) fn attachment_unseen(db: Db<'_>, files: &[SourceFile], owner: Type, name: &str) -> Option<Declaration> {
    let mut unseen = None;
    for &file in files {
        let Found::Private(declaration) = type_constant_seen(db, file, owner, name) else { return None };
        unseen = Some(declaration);
    }
    unseen
}

/// The type attached to a type as `name`, R-223, a built-in vector's `Lane` the language's own; `None` for one that
/// attaches no such type. It is found whoever asks: `attachment_unseen` says whether they may name it.
pub(super) fn type_member_find(db: Db<'_>, owner: Type, name: &str) -> Option<Type> {
    if let Some(lanes) = owner.as_lanes(db) {
        return (lanes.columns == 1 && name == "Lane").then(|| Type::scalar(lanes.lane));
    }
    let declaring = owner.as_declared(db).map(|(declaration, _)| declaration.file(db)).or_else(|| prelude(db))?;
    attached_type(db, type_constant_seen(db, declaring, owner, name).declaration()?)
}

/// Where the path that is an attached constant's value leads.
enum AttachedPath {
    Type(Type),
    /// To another constant, or with `is_member` to a member of one.
    Constant {
        constant: Declaration,
        is_member: bool,
    },
}

/// The type that an attached constant names by a path, `const Countdown.Item := u32;`, or by that of another such
/// constant, `const Outer.Item := Inner.Item;`, read from syntax alone, so a signature may ask while another is read;
/// `None` for a constant that is a value and for one that needs itself, which its own check reports, R-198.
pub(super) fn attached_type(db: Db<'_>, constant: Declaration) -> Option<Type> {
    let mut followed = vec![constant];
    let mut names_member = false;
    let mut constant = constant;
    loop {
        match attached_path(db, constant)? {
            // A type attached to an attached type, `const Outer.Item := Inner.Item.Part;`.
            AttachedPath::Type(_) if names_member => harness::not_supported("P5"),
            AttachedPath::Type(written) => return Some(written),
            AttachedPath::Constant { constant: next, is_member } => {
                if followed.contains(&next) {
                    return None;
                }
                followed.push(next);
                names_member |= is_member;
                constant = next;
            }
        }
    }
}

/// Where the value of an attached constant leads; `None` for one that is no path or leads to neither a type nor a
/// constant.
fn attached_path(db: Db<'_>, constant: Declaration) -> Option<AttachedPath> {
    let syntax = queries::signature_syntax(db, constant)?;
    let view = View::new(&syntax);
    let node = view.declaration()?;
    let name = view.slot(node, 0).filter(|&name| view.kind(name) == NodeKind::Member)?;
    let has_declared_type = view.slot(node, 1).is_some();
    if has_declared_type {
        return None;
    }
    let scope = Scope::of(db, constant);
    let owner = path_names(&view, name)?;
    let value = path_names(&view, view.slot(node, 2)?)?;
    let texts = path_texts(&value);
    // A constructor's names the constructor's own parameters, `const Mapped.Item := B;`.
    if let Some(constructor) = path_walk(db, scope, &[owner[0].text]).found.declaration() {
        let parameters = &queries::type_parameters(db, constructor).parameters;
        if parameters.iter().any(|parameter| name_text(db, parameter.name) == texts[0]) {
            harness::not_supported("P5");
        }
    }
    let walk = path_walk(db, scope, &texts);
    let is_whole = walk.steps.len() == texts.len();
    match walk.found {
        Found::Scalar(scalar) if is_whole => Some(AttachedPath::Type(Type::scalar(scalar))),
        Found::Lanes(lanes) if is_whole => Some(AttachedPath::Type(Type::lanes(db, lanes))),
        Found::Declarations(named) => match declaration_kind(db, named.first())? {
            DeclarationKind::Constant => Some(AttachedPath::Constant { constant: named.first(), is_member: !is_whole }),
            DeclarationKind::Type if is_whole => {
                let is_generic = !queries::type_parameters(db, named.first()).parameters.is_empty();
                (!is_generic).then(|| AttachedPath::Type(Type::named(db, named.first())))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The names of a path from a scope, its first found as `name_find` finds one.
pub(super) fn path_walk(db: Db<'_>, scope: Scope, names: &[&str]) -> Walk {
    let mut walk = texts_walk(db, scope, names.iter().copied());
    if walk.found == (Found::Nothing { silent: false }) {
        let reached = walk.steps.len().checked_sub(2).and_then(|index| walk.steps[index]);
        let is_lost = match reached {
            Some(reached) => enum_is_in_error(db, reached),
            None => {
                scope.functions_around_read(db);
                false
            }
        };
        walk.found = Found::Nothing { silent: is_lost };
    }
    walk
}

/// Whether a declaration is an enum in error, or names one: a name it lacks may be one that the error lost.
fn enum_is_in_error(db: Db<'_>, named: Declaration) -> bool {
    let is_alias = declaration_kind(db, named) == Some(DeclarationKind::Alias);
    let named = if is_alias { alias_named(db, named).declaration() } else { Some(named) };
    named.filter(|&named| is_declared_as(db, named, NodeKind::Enum)).is_some_and(|named| {
        queries::needs_too_long(db, named) || queries::declaration_signature(db, named).kind == SignatureKind::Error
    })
}

/// `path_walk` of the names as they are written, for a search that a signature may wait for: it asks for none, so a
/// name that finds nothing may be one that an error elsewhere lost.
pub(super) fn written_walk(db: Db<'_>, scope: Scope, names: &[PathName<'_>]) -> Walk {
    texts_walk(db, scope, names.iter().map(|name| name.text))
}

fn texts_walk<'name, Names>(db: Db<'_>, scope: Scope, mut names: Names) -> Walk
where
    Names: Iterator<Item = &'name str>,
{
    let first = names.next().map_or(Found::Nothing { silent: true }, |name| name_declared(db, scope, name));
    Walk::over(db, scope.file, first, names, true)
}

/// The macros a file calls as `name` or `scope.name`, R-255, by that path.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct MacroNames {
    paths: Vec<(String, Declaration)>,
    /// The scopes it binds whose files are outlined or stand under arguments, R-229, and its aliases of what those
    /// hold, where `queries::macro_at` looks up each name called.
    unread: Vec<String>,
    /// Whether the file is outlined itself, so that no path is known here.
    is_unread: bool,
}

impl MacroNames {
    pub(crate) fn is_empty(&self) -> bool {
        self.paths.is_empty() && self.unread.is_empty() && !self.is_unread
    }

    /// Whether a path leads through one of `unread`.
    pub(crate) fn is_unread(&self, path: &str) -> bool {
        let leads_through = |unread: &String| {
            path.strip_prefix(unread.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        };
        self.is_unread || self.unread.iter().any(leads_through)
    }

    pub(crate) fn find(&self, path: &str) -> Option<Declaration> {
        let found = self.paths.binary_search_by(|(known, _)| known.as_str().cmp(path)).ok()?;
        Some(self.paths[found].1)
    }
}

/// `macro_names`'s body: the file's own macros and those its aliases name, then the public ones of each file it binds
/// a scope of. The prelude declares none. It reads names as written, so it asks for no argument of a scope, which may
/// need these names, R-229.
pub(crate) fn macro_names_build(db: Db<'_>, file: SourceFile) -> MacroNames {
    names_as_written(|| macro_names_as_written(db, file))
}

fn macro_names_as_written(db: Db<'_>, file: SourceFile) -> MacroNames {
    if prelude(db) == Some(file) {
        return MacroNames::default();
    }
    if queries::is_outlined(db, file) {
        return MacroNames { is_unread: true, ..MacroNames::default() };
    }
    let mut paths = Vec::new();
    let mut unread = Vec::new();
    macros_add(db, file, None, &mut paths, &mut unread);
    let names = queries::scope_declarations(db, file);
    for entry in &names.entries {
        let scope = names.text_of(entry.name);
        if leads_through_arguments(&names, entry) {
            unread.push(scope.to_owned());
            continue;
        }
        let Some(Some(ScopeTarget::File(target))) = scope_bound(db, entry) else { continue };
        if queries::is_outlined(db, target) || may_stand_under_arguments(db, entry, target) {
            unread.push(scope.to_owned());
        } else {
            macros_add(db, target, Some(scope), &mut paths, &mut unread);
        }
    }
    paths.sort_by(|left, right| left.0.cmp(&right.0));
    // A name bound twice means its first, and its second is an error of its own.
    paths.dedup_by(|later, earlier| later.0 == earlier.0);
    MacroNames { paths, unread, is_unread: false }
}

/// Whether an import sets parameters of what it names, or an alias of the same file starts from one that does. What
/// such a name means follows from values, and what computes them asks for the file's macros too.
fn leads_through_arguments(names: &DeclarationTable, entry: &NameEntry) -> bool {
    if !names.gives_arguments {
        return false;
    }
    let mut entry = entry;
    // As many aliases follow each other as are followed, or one leads back to itself.
    for _ in 0..NEEDS_MAX {
        let target = names.text_of(entry.target);
        if queries::target_gives_arguments(target) {
            return true;
        }
        if entry.kind != DeclarationKind::Alias {
            return false;
        }
        let first = target.split('.').next().unwrap_or_default();
        let Some(position) = names.named(first).next() else { return false };
        entry = names.ordered(position);
    }
    false
}

/// Whether an alias that leads to a file as written may mean the file under arguments, where one on the way sets them.
fn may_stand_under_arguments(db: Db<'_>, entry: &NameEntry, file: SourceFile) -> bool {
    let is_alias = entry.kind == DeclarationKind::Alias;
    is_alias && queries::program_gives_arguments(db) && queries::scope_head(db, file).is_some()
}

/// Adds the macros of a file as it calls them itself, or as another file does that binds its scope as `scope`.
fn macros_add(
    db: Db<'_>,
    file: SourceFile,
    scope: Option<&str>,
    paths: &mut Vec<(String, Declaration)>,
    unread: &mut Vec<String>,
) {
    let names = queries::scope_declarations(db, file);
    for entry in &names.entries {
        if entry.expands != Expands::Call && entry.kind != DeclarationKind::Alias {
            continue;
        }
        let name = declaration_name(db, entry.declaration);
        if leads_through_arguments(&names, entry) {
            unread.push(scope.map_or(name.to_owned(), |scope| format!("{scope}.{name}")));
            continue;
        }
        let first = Named::find(db, file, name, scope.is_some()).filter(|named| named.first() == entry.declaration);
        let Some(named) = first else { continue };
        let Some(declaration) = macro_found(&alias_follow(db, Found::Declarations(named))) else { continue };
        let path = scope.map_or(name.to_owned(), |scope| format!("{scope}.{name}"));
        if may_stand_under_arguments(db, entry, declaration.file(db)) {
            unread.push(path);
        } else {
            paths.push((path, declaration));
        }
    }
}

/// The macro a name found, the first of its declarations, R-186.
fn macro_found(found: &Found) -> Option<Declaration> {
    match found {
        Found::Declarations(named) if named.first_entry().expands == Expands::Call => Some(named.first()),
        _ => None,
    }
}

/// `macro_at`'s body. Whether a macro is called is the same under any arguments, so it is asked of the names as written:
/// what the arguments on the way are may follow from the body that asks. Only a macro is then found in the scope that
/// they give, whose parameters it reads.
pub(crate) fn macro_at_build(db: Db<'_>, file: SourceFile, path: &str) -> Option<Declaration> {
    let names: Vec<&str> = path.split('.').collect();
    macro_as_written(db, file, path)?;
    macro_found(&path_walk(db, Scope::whole(db, file), &names).found)
}

/// The macro a path names with the names on its way read as written: the one a scope declares under any arguments.
pub(crate) fn macro_as_written(db: Db<'_>, file: SourceFile, path: &str) -> Option<Declaration> {
    let names: Vec<&str> = path.split('.').collect();
    names_as_written(|| macro_found(&path_walk(db, Scope::whole(db, file), &names).found))
}

/// Records the macros a declaration calls, whose callees its core tree no longer holds, R-340.
pub(super) fn macros_seen(
    db: Db<'_>,
    declaration: Declaration,
    expansion: &Expansion,
    written: &View<'_>,
    seen: Seen<'_>,
) {
    for call in expansion.uses.iter().map(|used| used.piece.node).filter(|&it| written.kind(it) == NodeKind::Call) {
        let Some(path) = written.slot(call, 0).and_then(|callee| path_names(written, callee)) else { continue };
        let walk = path_walk(db, Scope::around(db, declaration), &path_texts(&path));
        path_seen(db, seen, path.iter().map(|name| name.span), &walk);
        if let (Some(last), Some(named)) = (path.last(), walk.found.declaration()) {
            seen.uses(last.span, Target::Declaration(named));
        }
    }
}

/// Records the names of a path, each a use of what it declares and, for an alias, of what the alias names too, R-340.
/// What the last name means is recorded by what reads the path, which alone knows the overload it chose.
pub(super) fn path_seen(db: Db<'_>, seen: Seen<'_>, spans: impl ExactSizeIterator<Item = Span>, walk: &Walk) {
    if !seen.is_recording() {
        return;
    }
    let last = spans.len().saturating_sub(1);
    for (index, (span, step)) in spans.zip(&walk.steps).enumerate() {
        let Some(declaration) = *step else { continue };
        let is_alias = declaration_kind(db, declaration) == Some(DeclarationKind::Alias);
        let is_last = index == last;
        if is_alias && !is_last {
            let named = queries::alias_target(db, declaration).declaration();
            named.into_iter().for_each(|named| seen.uses(span, Target::Declaration(named)));
        }
        if is_alias || !is_last {
            seen.uses(span, Target::Declaration(declaration));
        }
    }
}

/// `target_open` of an alias's own path, its names owned; nothing to say for one a syntax error stands in.
fn alias_open(db: Db<'_>, alias: Declaration) -> (Found, Vec<String>) {
    let table = declaration_table(db, alias);
    let entry = table.entry(declaration_name(db, alias), alias).filter(|entry| !entry.faulty);
    let Some(entry) = entry else { return (Found::Nothing { silent: true }, Vec::new()) };
    let (found, names) = target_open(db, alias, table.text_of(entry.target));
    (found, names.map(str::to_owned).collect())
}

/// The import an alias's path, `NameEntry::target`, quotes and the names after it; `None` for a path of names alone.
pub(super) fn import_split(target: &str) -> Option<(&str, std::str::Split<'_, char>)> {
    let (path, names) = target.strip_prefix('"')?.rsplit_once('"')?;
    // The names after an import start with a `.`.
    let mut names = names.split('.');
    names.next();
    Some((path, names))
}

/// What an alias's path, `NameEntry::target`, starts from, the import it quotes or what its first name declares, and
/// the names after it.
fn target_open<'target>(
    db: Db<'_>,
    alias: Declaration,
    target: &'target str,
) -> (Found, std::str::Split<'target, char>) {
    if let Some((path, names)) = import_split(target) {
        let import = match queries::target_gives_arguments(target) {
            true if !are_names_as_written(db) => import_under_arguments(db, alias),
            _ => scopes::import_scope(db, path),
        };
        return (import.map_or(Found::Nothing { silent: true }, Found::Scope), names);
    }
    let scope = Scope::of(db, alias);
    let mut names = target.split('.');
    let first = names.next().map_or(Found::Nothing { silent: true }, |name| name_declared(db, scope, name));
    (first, names)
}

/// The path an alias states, `target`: after an import's quoted path, the names in it.
pub(super) fn target_walk(db: Db<'_>, alias: Declaration, target: &str) -> Walk {
    let (first, names) = target_open(db, alias, target);
    Walk::over(db, alias.file(db), first, names, !target.starts_with('"'))
}

/// An alias being followed: what its path has found so far, and its names, the ones from `next` on still to find.
struct Following {
    alias: Declaration,
    found: Found,
    names: Vec<String>,
    next: usize,
}
const _: () = assert!(size_of::<Following>() == 80);

/// `alias_target`'s body: follows the alias's path and every alias on the way on a stack of its own, so a chain of them
/// takes none of the thread's. A path that finds nothing is its alias's own error, once, R-380, and one that goes on
/// into a value makes the alias a constant, which then names itself.
pub(crate) fn alias_target_build(db: Db<'_>, alias: Declaration) -> Found {
    // Most aliases end within a few. A longer chain is measured before it is followed, since every alias of it would
    // follow it again.
    aliases_follow(db, alias, scopes::NEEDS_NEAR)
        .or_else(|| {
            let is_followed = !scopes::needs_run_past(db, alias, scopes::Needs::FirstNames);
            is_followed.then(|| aliases_follow(db, alias, NEEDS_MAX + 1)).flatten()
        })
        .unwrap_or(Found::Nothing { silent: true })
}

/// `alias_as_written`'s body.
pub(crate) fn alias_as_written_build(db: Db<'_>, alias: Declaration) -> Found {
    names_as_written(|| alias_target_build(db, alias))
}

/// What an alias names, `None` past `open_max` aliases that wait for each other.
fn aliases_follow(db: Db<'_>, alias: Declaration, open_max: usize) -> Option<Found> {
    let nothing = Found::Nothing { silent: true };
    // What each alias met names, `None` while it is followed.
    let mut known: BTreeMap<u32, Option<Found>> = BTreeMap::new();
    let mut open: Vec<Following> = Vec::new();
    let mut waiting = Some(alias);
    loop {
        if let Some(alias) = waiting.take() {
            if open.len() == open_max {
                return None;
            }
            let (found, names) = alias_open(db, alias);
            open.push(Following { alias, found, names, next: 0 });
            known.insert(declaration_index(alias), None);
        }
        let Some(path) = open.last_mut() else { return Some(nothing) };
        let names_itself = |step: &Declaration| {
            let found = known.get(&declaration_index(*step));
            found.is_some_and(|found| found.as_ref().and_then(Found::declaration) == Some(*step))
        };
        if let Some(step) = alias_of(&path.found).filter(|step| !names_itself(step)) {
            match known.get(&declaration_index(step)) {
                Some(Some(found)) => path.found = found.clone(),
                // It needs itself.
                Some(None) => return Some(nothing),
                None => waiting = Some(step),
            }
            continue;
        }
        // `ORIGIN.x` names a part of a value, so the alias is a constant of its own.
        let mut is_value_member = false;
        if matches!(path.found, Found::Nothing { .. } | Found::Private(_) | Found::Unset(_)) {
            path.found = nothing.clone();
        } else if let Some(name) = path.names.get(path.next) {
            // An alias still being followed is taken for none of the type's: it cannot name the type it needs.
            let followed = |alias: Declaration| {
                known.get(&declaration_index(alias)).map(|found| found.clone().unwrap_or_else(|| nothing.clone()))
            };
            match member_of(db, path.alias.file(db), &path.found, name, &followed) {
                Ok(None) if matches!(path.found, Found::Declarations(_)) => is_value_member = true,
                Ok(member) => {
                    path.found = member.unwrap_or_else(|| nothing.clone());
                    path.next += 1;
                    continue;
                }
                Err(alias) => {
                    waiting = Some(alias);
                    continue;
                }
            }
        }
        if is_value_member {
            path.found = Found::Declarations(Named::one(db, path.alias));
        }
        let found = path.found.clone();
        known.insert(declaration_index(path.alias), Some(found.clone()));
        open.pop();
        if open.is_empty() {
            return Some(found);
        }
    }
}

/// The declarations an alias's path names as far as no other alias has to be followed.
pub(super) fn first_names(db: Db<'_>, alias: Declaration) -> Vec<Declaration> {
    let (mut found, names) = alias_open(db, alias);
    let mut steps: Vec<Declaration> = found.declaration().into_iter().collect();
    for name in names {
        let member = match alias_of(&found) {
            Some(_) => break,
            None => member_of(db, alias.file(db), &found, &name, &|_| None),
        };
        let Ok(Some(member)) = member else { break };
        found = member;
        steps.extend(found.declaration());
    }
    steps
}

/// The names of `name` or `scope.name` with their spans, R-143; `None` for any other expression.
pub(super) fn path_names<'syntax>(view: &View<'syntax>, node: NodeIndex) -> Option<Vec<PathName<'syntax>>> {
    let mut names = Vec::new();
    path_read(view, node, &mut names).then_some(names)
}

/// `path_names` into a list that is kept for the next path; `false` for any other expression.
pub(super) fn path_read<'syntax>(view: &View<'syntax>, node: NodeIndex, names: &mut Vec<PathName<'syntax>>) -> bool {
    names.clear();
    let name = |token: TokenIndex| PathName { text: view.text_at(token), span: view.place(token) };
    // Most paths are one name, which needs no walk.
    if view.kind(node) == NodeKind::Identifier {
        let token = view.tree.main_token(node);
        let is_name = view.tree.tokens.kind(token) == TokenKind::Identifier;
        names.extend(is_name.then(|| name(token)));
        return is_name;
    }
    let is_path = queries::path_tokens_walk(view.tree, node, |token| names.push(name(token)));
    names.reverse();
    is_path
}

/// A name of a path as it is written.
#[derive(Clone, Copy)]
pub(super) struct PathName<'syntax> {
    pub(super) text: &'syntax str,
    pub(super) span: Span,
}

pub(super) fn path_texts<'syntax>(names: &[PathName<'syntax>]) -> Vec<&'syntax str> {
    names.iter().map(|name| name.text).collect()
}

/// What a name bound in a body stands for. `Context` is the calling thread's, which every function sees, R-200.
#[derive(Clone, Copy)]
pub(super) enum Binding {
    Local(u32),
    /// A template's eager operand, by its index in `BodyChecker::operands`.
    Operand(u32),
    /// A local or operand of the body around the list's constant being checked, which has no value in it, R-280.
    Enclosing,
    /// What the function literal being checked captures, by its index in the capture list, R-053.
    Capture(u32),
    /// A local that a capture list between it and the name leaves out, R-066, by where it is bound.
    Uncaptured(Span),
    /// A name of a capture list that captures nothing, whose error is given.
    Refused,
    Context,
}

/// What the name of a template's eager operand stands for, R-268: its place, which begins at a root and goes on through
/// fields, each with its type. An operand that is a value is a local of its own.
#[derive(Clone)]
pub(super) struct HeldOperand {
    root: OperandRoot,
    fields: Vec<(u32, Type)>,
}

#[derive(Clone, Copy)]
enum OperandRoot {
    Local(u32),
    /// What the pointer held in a local points to.
    Pointee(u32),
    /// An integer constant its name gave, by its index in `CheckedBody::integers`, and its type.
    Constant(u32, Type),
    /// A constant with a value in memory, by its index in `CheckedBody::callees`, its type and the byte of its name.
    Named {
        callee: u32,
        constant_type: Type,
        site: u32,
    },
}

/// A name bound in a body: its text and the expansion that wrote it, which make its identity, R-271, what it stands for
/// and where it is bound.
#[derive(Clone, Copy)]
pub(super) struct Bound<'checker> {
    pub(super) text: &'checker str,
    pub(super) mark: u32,
    /// Whether it is a `let mut`.
    pub(super) is_mutable: bool,
    pub(super) binding: Binding,
    pub(super) span: Span,
    /// Whether a capture list names it without `mut`, so that its block only reads it, R-066.
    pub(super) is_read_only: bool,
}

impl<'checker> Bound<'checker> {
    pub(super) fn is_named(&self, text: &str, mark: u32) -> bool {
        self.text == text && self.mark == mark
    }

    /// The name and its local, when the user wrote it and it is no template's operand.
    pub(super) fn written_local(&self) -> Option<(&'checker str, u32)> {
        match self.binding {
            Binding::Local(local) if self.mark == 0 => Some((self.text, local)),
            _ => None,
        }
    }
}

/// The local that a name written by the expansion `mark` means in a scope, `None` when none has it or when its binding
/// is R-210's error, which it names.
pub(super) fn local_named<'names>(
    db: Db<'_>,
    scope: Scope,
    names: &'names [Bound<'names>],
    name: &str,
    mark: u32,
) -> Option<&'names Bound<'names>> {
    let bound = names.iter().rfind(|bound| bound.text == name && bound.mark == mark)?;
    scopes::local_shadow_error(db, scope, name, bound.span).is_none().then_some(bound)
}

/// The error of a type that names a local, R-210.
pub(super) fn local_type_error(name: &str, span: Span, bound: Span) -> Diagnostic {
    Diagnostic::error(Code::KindWrong, format!("`{name}` is a local, no type"))
        .with_primary(span, "a type goes here")
        .with_secondary(bound, "bound here")
}

/// The error of a declaration that duplicates one above it, R-186, naming both, or of an attachment no use reaches, R-222.
pub(crate) fn duplicate_error(db: Db<'_>, declaration: Declaration) -> Option<Diagnostic> {
    let Some(earlier) = function_duplicated(db, declaration) else { return attachment_unreached(db, declaration) };
    let own = declaration_name_span(db, declaration)?;
    let own = Span::new(FileId(0), own.start, own.end);
    let is_macro = queries::is_macro(db, declaration) || queries::is_macro(db, earlier);
    let message = if is_macro {
        "a macro is never overloaded, since what it returns is known only once it expands"
    } else {
        "a second function of one name in one scope, whose parameter and result types tell no use of it from the first"
    };
    let diagnostic = Diagnostic::error(Code::NameTaken, message.to_owned()).with_primary(own, "again here");
    Some(diagnostic.with_secondary(declaration_name_span(db, earlier)?, "first here"))
}

/// The first function above `declaration` in its scope that it duplicates, R-186: of its name, a member's whichever alias
/// of its type is written, or of its operator's or conversion's owner and symbol, and equal in parameter and result
/// types. One whose signature is an error and a forward declaration, whose definition stands below it, R-256, duplicate
/// nothing. A macro and a function of its name duplicate each other whatever their parameters, R-255. Another kind of
/// declaration of the name is `names_diagnostics`' error.
pub(crate) fn function_duplicated(db: Db<'_>, declaration: Declaration) -> Option<Declaration> {
    let known = |declaration: Declaration| definition_told(db, declaration);
    let name = declaration_name(db, declaration);
    let named = match name {
        "" => {
            let signature = queries::declaration_signature(db, declaration);
            if let SignatureKind::Attached(attached) = &signature.kind {
                return attached_duplicated(db, declaration, attached);
            }
            let SignatureKind::Operator(operator) = &signature.kind else { return None };
            let operators = queries::file_operators(db, declaration.file(db));
            let named = operators.named(name_text(db, operator.operator), &[Owner::of(db, operator.owner)]);
            let mut above = named.into_iter().take_while(|&other| other != declaration).peekable();
            // One alone has no other to equal, as below.
            above.peek()?;
            known(declaration)?;
            let is_duplicated = |other: Declaration| {
                is_alike(&queries::declaration_signature(db, other), operator) && known(other).is_some()
            };
            return above.find(|&other| is_duplicated(other));
        }
        // Every literal of a body stands under this name, and none is another's overload.
        LITERAL_NAME => return None,
        _ if name.contains('.') => {
            let (_, member) = name.rsplit_once('.')?;
            // A scalar or a type of another scope has its members elsewhere.
            let owner = member_owner(db, declaration).filter(|owner| owner.file(db) == declaration.file(db));
            let Some(owner) = owner else {
                let signature = queries::declaration_signature(db, declaration);
                let SignatureKind::Attached(attached) = &signature.kind else { return None };
                return attached_duplicated(db, declaration, attached);
            };
            let members = type_members(db, owner, member, &|alias| Some(alias_named(db, alias))).ok()?;
            // One that another scope attaches is no member, and `names_diagnostics` says so where it takes a name.
            let is_member = |&position: &u32| members.table.ordered(position as usize).declaration == declaration;
            if members.positions.iter().any(is_member) {
                Named::listed(members.table, &members.positions, false)
            } else if members.positions.is_empty() {
                let foreign = foreign_attachments(db, declaration, owner);
                Named::listed(foreign.table, &foreign.positions, false)
            } else {
                return None;
            }
        }
        _ => match declaration.owner(db) {
            Some(_) => Scope::of(db, declaration).constants_find(db, name),
            None => Named::find(db, declaration.file(db), name, false),
        },
    }?;
    // One function has no other to equal, so its signature is not asked for its name.
    let mut above = named.entries().map(|entry| entry.declaration).take_while(|&other| other != declaration).peekable();
    above.peek()?;
    // A macro's signature is skipped, so `known` says nothing of one.
    if queries::is_macro(db, declaration) {
        return above.find(|&other| queries::is_macro(db, other) || known(other).is_some());
    }
    let told = known(declaration)?;
    above.find(|&other| queries::is_macro(db, other) || known(other).as_ref() == Some(&told))
}

/// What tells a function from its overloads, `None` for one that duplicates nothing.
fn definition_told(db: Db<'_>, declaration: Declaration) -> Option<Option<Told>> {
    let signature = queries::declaration_signature(db, declaration);
    let is_defined = signature.function()?.implementation != Implementation::Missing;
    let is_owned = !matches!(&signature.kind, SignatureKind::Operator(operator) if operator.owner.is_error());
    signature_told(db, declaration).filter(|_| is_defined && is_owned)
}

/// `function_duplicated` of a free operator, or of a function attached to a type that another scope declares.
fn attached_duplicated(db: Db<'_>, declaration: Declaration, attached: &AttachedSignature) -> Option<Declaration> {
    let named = attached_in(
        db,
        &[declaration.file(db)],
        AttachedKey { owner: attached.owner, name: name_text(db, attached.name) },
    );
    let others = named.into_iter().map(|named| named.declaration);
    let mut above = others.take_while(|&other| other != declaration).peekable();
    above.peek()?;
    let told = definition_told(db, declaration)?;
    above.find(|&other| definition_told(db, other).as_ref() == Some(&told))
}

/// The error of a name bound where a compile time parameter of `function` has it, R-210, `$T` and `T: type`, which are
/// names of its body's own block; `None` for any other name. `$step: fn()` is bound as a local too.
pub(super) fn parameter_name_error(
    db: Db<'_>,
    function: Declaration,
    view: &View<'_>,
    parameters: &[CompileTimeParameter],
    name: &str,
    span: Span,
) -> Option<Diagnostic> {
    let parameter = parameters.iter().find(|parameter| name_text(db, parameter.name) == name)?;
    if !matches!(parameter.kind, CompileTimeKind::Type | CompileTimeKind::Value) {
        return None;
    }
    Some(name_bound_twice(name, span, parameter_name_span(db, function, view, name)?))
}

/// Where the signature of a function first writes the compile time parameter `name`.
fn parameter_name_span(db: Db<'_>, function: Declaration, view: &View<'_>, name: &str) -> Option<Span> {
    let scope = Scope::of(db, function);
    let function = view.declaration().and_then(|node| view.slot(node, 2))?;
    let mut open: Vec<NodeIndex> = [2, 1].into_iter().filter_map(|slot| view.slot(function, slot)).collect();
    while let Some(node) = open.pop() {
        let kind = view.kind(node);
        let is_type = || view.slot(node, 1).is_some_and(|written| names_type_of_types(db, scope, view, written));
        let is_declared = kind == NodeKind::CompileTime || kind == NodeKind::Parameter && is_type();
        if is_declared
            && let Some(declared) = view.slot(node, 0)
            && view.token_text(declared) == name
        {
            return Some(view.token_span(declared));
        }
        open.extend(view.tree.children(node).rev());
    }
    None
}

/// The error of a name bound twice in one block or one pattern, R-210.
pub(super) fn name_bound_twice(text: &str, again: Span, first: Span) -> Diagnostic {
    name_bound_again(format!("`{text}` is bound twice in one block"), again, first)
}

fn name_bound_again(message: String, again: Span, first: Span) -> Diagnostic {
    Diagnostic::error(Code::NameTaken, message)
        .with_primary(again, "bound again here")
        .with_secondary(first, "first bound here")
}

impl<'checker> BodyChecker<'checker> {
    /// Enters a block's scope, its constants visible from its first statement on, since order says nothing, R-198;
    /// returns the scope around it. A constant bound twice in the block or shadowing a name around it is R-210's error.
    pub(super) fn scope_enter(&mut self, block: NodeIndex) -> Scope {
        let around = self.scope;
        let Some(constants) = self.constants.filter(|_| self.view.mark(block) == 0) else { return around };
        let Ok(index) = constants.block_starts.binary_search(&self.view.start(block)) else { return around };
        let (owner, index) = (constants.function, index as u32);
        self.scope.block = Some((owner, index));
        self.scope.checked_function = Some(owner);
        let shadowed = |name: &str, span: Span| match self.name_position(name, 0).map(|position| self.names[position]) {
            Some(bound) => Some(
                Diagnostic::error(Code::NameTaken, format!("`{name}` shadows a local"))
                    .with_primary(span, "bound again here")
                    .with_secondary(bound.span, "first bound here"),
            ),
            None => self.parameter_name_error(name, span).or_else(|| scopes::shadow_error(self.db, around, name, span)),
        };
        let table = queries::body_declarations(self.db, owner);
        let errors = scopes::names_diagnostics(self.db, &table.names, |name| table.named(name, index), shadowed);
        self.body.diagnostics.extend(errors);
        around
    }

    /// Where a name of the node is looked up past the locals: the block being checked, or the scope of the template
    /// that wrote it, R-271.
    pub(super) fn scope_at(&self, node: NodeIndex) -> Scope {
        let template = self.view.expanded.and_then(|expanded| expanded.definition(node));
        template.map_or(self.scope, |template| Scope::of(self.db, template))
    }

    /// Where what the checker finds of a node is recorded: nowhere for one a template wrote, whose use alone stands in
    /// the file.
    pub(super) fn seen_at(&self, node: NodeIndex) -> Seen<'checker> {
        if self.seen.is_recording() && self.view.is_written(node) { self.seen } else { Seen::NOTHING }
    }

    /// The name the user wrote for a local, `None` for one of a template's.
    pub(super) fn local_name(&self, local: u32) -> Option<&str> {
        self.local_bound(local).filter(|bound| bound.mark == 0).map(|bound| bound.text)
    }

    /// The innermost name bound to a local of the body being checked.
    pub(super) fn local_bound(&self, local: u32) -> Option<&Bound<'checker>> {
        let own_names = &self.names[self.enclosing_names..];
        own_names.iter().rev().find(|bound| matches!(bound.binding, Binding::Local(at) if at == local))
    }

    /// Where `names` holds the innermost binding of a name that no capture list hides.
    pub(super) fn name_position(&self, text: &str, mark: u32) -> Option<usize> {
        self.names
            .iter()
            .rposition(|bound| bound.is_named(text, mark))
            .filter(|&position| !self.is_name_hidden(position))
    }

    /// What the name at a position of `names` is bound to in the body being checked.
    pub(super) fn binding_at(&self, position: usize) -> Binding {
        if position < self.enclosing_names { Binding::Enclosing } else { self.names[position].binding }
    }

    /// Binds a name in the block being checked, a parameter's in the function's own. What R-210 refuses is an error
    /// naming both bindings, and the name still binds, so its uses are not errors too: a name bound twice in one block,
    /// one shadowing an outer `let mut`, one shadowing a constant. A name of the prelude it may take.
    pub(super) fn name_bind(&mut self, name: NodeIndex, binding: Binding) {
        let (text, mark) = (self.view.token_text(name), self.view.mark(name));
        // The discard binds nothing, R-061.
        if text == "_" {
            return;
        }
        let span = self.view.token_span(name);
        let outer = self.name_position(text, mark);
        let refused = outer.and_then(|position| {
            let bound = self.names[position];
            if position >= self.block_names {
                return Some(name_bound_twice(text, span, bound.span));
            }
            let shadows = || name_bound_again(format!("`{text}` shadows an outer `let mut`"), span, bound.span);
            bound.is_mutable.then(shadows)
        });
        let is_of_function = self.inner_blocks_open == 0 && mark == 0;
        let parameter = || if is_of_function { self.parameter_name_error(text, span) } else { None };
        if let Some(error) = refused.or_else(parameter) {
            self.error_once(error);
        } else if let Some(error) = scopes::local_shadow_error(self.db, self.scope_at(name), text, span) {
            self.error_once(error);
        }
        let is_mutable = matches!(binding, Binding::Local(local) if self.body.locals[local as usize].mutable);
        self.names.push(Bound { text, mark, is_mutable, binding, span, is_read_only: false });
    }

    /// The error of a name bound where a compile time parameter of the function has it, R-210, `$T` and `T: type`, which
    /// are names of its own block; `None` for any other name. `$step: fn()` is bound as a local too.
    fn parameter_name_error(&self, name: &str, span: Span) -> Option<Diagnostic> {
        parameter_name_error(self.db, self.holder.declaration(self.db), &self.view, &self.parameters, name, span)
    }

    /// Adds an error that a template hands on with what it is about: `let pattern := value else { }` binds the names of
    /// its pattern in an arm and again in its block, R-212.
    fn error_once(&mut self, error: Diagnostic) {
        if !self.body.diagnostics.contains(&error) {
            self.body.diagnostics.push(error);
        }
    }

    /// `let name := value`, `let mut` when it may be written, R-047.
    /// `None` for one that only names a place.
    pub(super) fn let_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        for slot in [3, 4] {
            if self.view.slot(statement, slot).is_some() {
                if self.view.is_incomplete() {
                    return Some(Statement::Expression(self.error_expression()));
                }
                harness::not_supported("P5");
            }
        }
        let Some(name) = self.view.slot(statement, 0).filter(|&name| self.view.kind(name) == NodeKind::Identifier)
        else {
            harness::not_supported("P6")
        };
        let text = self.view.token_text(name);
        // The discard, R-061.
        if text == "_" {
            if let Some(value) = self.view.slot(statement, 2) {
                self.expression_check(value, None);
            }
            return Some(Statement::Expression(self.value_waits("P6")));
        }
        let mutable = self.view.follows_mut(name);
        let declared = self.view.slot(statement, 1).map(|node| self.type_read(node));
        let reads_start = self.range_reads_start();
        let checked = self.let_value_check(statement, name, declared);
        let is_operand =
            self.view.expanded.is_some_and(|expanded| expanded.temporaries.binary_search(&statement).is_ok());
        if is_operand {
            return self.operand_hold(name, self.view.slot(statement, 2), checked, declared);
        }
        let local_type = declared.unwrap_or(self.type_of(checked));
        let local = self.local_push(local_type, mutable);
        if declared.is_none() {
            self.range_variable_follow(reads_start, checked, local);
        }
        self.body.locals[local as usize].keeps_temporaries = self.view.mark(name) != 0;
        self.seen_at(name).local(self.view.token_span(name), local, local_type, true);
        self.name_bind(name, Binding::Local(local));
        Some(Statement::Let { local, value: checked })
    }

    /// The value of a `let` that binds `target`, a name or a pattern, of the type `declared` where one is stated.
    pub(super) fn let_value_check(&mut self, statement: NodeIndex, target: NodeIndex, declared: Option<Type>) -> u32 {
        let Some(value) = self.view.slot(statement, 2) else {
            let text = self.view.text(target);
            let message = format!("`let {text}` takes a value, `let {text} := ...`");
            self.error(Code::BodyMissing, message, self.view.token_span(target), "no value");
            return self.error_expression();
        };
        if self.view.follows_mut(target) && declared.is_none() {
            if self.is_untyped(value) && self.view.kind(target) == NodeKind::Identifier {
                return self.untyped_mut_check(target, value);
            }
            if self.is_tuple_with_untyped_part(value) {
                self.untyped_tuple_error(target);
            }
        }
        self.walk_check(target, value, declared)
    }

    /// The error of a `let mut` from an untyped value that states no type, R-210, its help naming the first type a
    /// literal fits. Of operators over untyped values, R-261, it names `b8` alone, for a truth: the type is missing
    /// whatever the value folds to. A literal that fits none is its own error alone.
    fn untyped_mut_check(&mut self, name: NodeIndex, value: NodeIndex) -> u32 {
        let text = self.view.token_text(name);
        let unstated = |view: &View<'_>, type_name: Option<String>| {
            let message = format!("`let mut {text}` starts from an untyped value and states no type");
            let error =
                Diagnostic::error(Code::TypeUnstated, message).with_primary(view.token_span(name), "of which type?");
            match type_name {
                Some(type_name) => error.with_help(format!("state it, `let mut {text}: {type_name} = ...`")),
                None => error,
            }
        };
        if !self.is_literal(value) {
            let type_name = self.is_untyped_truth(value).then(|| Scalar::B8.to_string());
            self.body.diagnostics.push(unstated(&self.view, type_name));
            return self.error_expression();
        }
        // A character that stands alone is a `char`, R-100, and takes no wider type.
        let folded = self.untyped_value(value.into());
        if let Ok(FoldValue::Character(_)) = folded {
            let checked = self.expression_check(value, None);
            if !self.type_of(checked).is_error() {
                self.body.diagnostics.push(unstated(&self.view, Some("char".to_owned())));
            }
            return checked;
        }
        let reported = self.body.diagnostics.len();
        let is_float = matches!(folded, Ok(FoldValue::Number(number)) if number.form != Form::Integer);
        let scalars: &[Scalar] = if is_float {
            &[Scalar::F64]
        } else {
            &[Scalar::S32, Scalar::S64, Scalar::U64, Scalar::S128, Scalar::U128]
        };
        for &scalar in scalars {
            let checked = self.expression_check(value, Some(Type::scalar(scalar)));
            if self.body.diagnostics.len() > reported {
                self.body.diagnostics.truncate(reported);
                continue;
            }
            // A malformed literal has the parser's error alone, R-380.
            if !self.type_of(checked).is_error() {
                self.body.diagnostics.push(unstated(&self.view, Some(scalar.to_string())));
            }
            return checked;
        }
        self.expression_check(value, None)
    }

    /// The errors of a constant of a body that names a local in its type, its signature or its value: a local is no
    /// type, and its value is known only at run time, R-210. The constant's own check finds nothing there and leaves
    /// saying so to this one, which knows where the local is bound.
    pub(super) fn constant_locals_check(&mut self, statement: NodeIndex) {
        let Some(BodyConstants { summary, .. }) = self.constants else { return };
        let start_of = |used: &LocalUse| summary.names.entries[used.entries[0] as usize].start;
        let start = self.view.start(statement);
        let first = summary.local_uses.partition_point(|used| start_of(used) < start);
        for used in summary.local_uses[first..].iter().take_while(|used| start_of(used) == start) {
            let text = summary.names.text_of(used.name);
            // A `T: type` is known at compile time.
            if self.parameters.iter().any(|parameter| name_text(self.db, parameter.name) == text) {
                self.body.waits_for.get_or_insert("P3");
                self.seen.form_waits();
                continue;
            }
            let [span, bound] = [used.span, used.bound].map(|[start, end]| Span::new(FileId(0), start, end));
            if scopes::local_shadow_error(self.db, self.scope, text, bound).is_some() {
                continue;
            }
            self.body.diagnostics.push(if used.is_value {
                let message = format!("a constant is computed at compile time, and `{text}` is a local");
                Diagnostic::error(Code::KindWrong, message)
                    .with_primary(span, "known only at run time")
                    .with_secondary(bound, "bound here")
            } else {
                local_type_error(text, span, bound)
            });
        }
    }

    pub(super) fn local_push(&mut self, local_type: Type, mutable: bool) -> u32 {
        self.body.locals.push(Local::new(local_type, mutable));
        (self.body.locals.len() - 1) as u32
    }

    /// The local that holds a template's operand, whose temporaries last as long as it does.
    fn operand_local_push(&mut self, local_type: Type) -> u32 {
        let local = self.local_push(local_type, false);
        self.body.locals[local as usize].keeps_temporaries = true;
        local
    }

    /// Binds the name of a template's eager operand, written as the node `written`, R-268. What of the operand runs
    /// does so here, once, in the statement this gives, which holds it in a local: the pointer that leads to its place,
    /// or its value. A place without a pointer and a constant run nothing.
    fn operand_hold(
        &mut self,
        name: NodeIndex,
        written: Option<NodeIndex>,
        checked: u32,
        declared: Option<Type>,
    ) -> Option<Statement> {
        let checked = self.converted_read(checked);
        let found = self.type_of(checked);
        // An operand of another type was reported. Its uses read a local of the declared type and are not errors too.
        let is_as_declared = declared.is_none_or(|declared| declared == found);
        let storage = if is_as_declared { self.operand_storage(written, checked) } else { None };
        let (root, fields, run) = match storage {
            Some((Place::Local(local), fields)) => (OperandRoot::Local(local), fields, None),
            Some((Place::Constant(integer), fields)) => (OperandRoot::Constant(integer, found), fields, None),
            Some((Place::Named(callee), fields)) => {
                let constant = super::constant_type(self.db, self.body.callees[callee as usize]);
                let constant_type = constant.expect("a constant with a place has a type");
                let site = self.body.sites[checked as usize];
                (OperandRoot::Named { callee, constant_type, site }, fields, None)
            }
            Some((Place::Pointee(pointer), fields)) => {
                let local = self.operand_local_push(self.type_of(pointer));
                (OperandRoot::Pointee(local), fields, Some(Statement::Let { local, value: pointer }))
            }
            _ => {
                let local = self.operand_local_push(declared.unwrap_or(found));
                (OperandRoot::Local(local), Vec::new(), Some(Statement::Let { local, value: checked }))
            }
        };
        // No statement evaluates the read of a place; each use has its own.
        if !matches!(run, Some(Statement::Let { value, .. }) if value == checked) {
            self.unreached.push(checked);
        }
        self.rows_extra.statements -= isize::from(run.is_none());
        self.operands.push(HeldOperand { root, fields });
        self.name_bind(name, Binding::Operand(self.operands.len() as u32 - 1));
        run
    }

    /// The local, pointee or constant an operand is or is a part of, and the fields that lead from there to it, each
    /// with its type; `None` for a value.
    fn operand_storage(&self, written: Option<NodeIndex>, checked: u32) -> Option<(Place, Vec<(u32, Type)>)> {
        let mut place = match self.body.expressions[checked as usize] {
            Expression::Integer(number) | Expression::Float(number) if self.is_name(written) => {
                return Some((Place::Constant(number), Vec::new()));
            }
            Expression::Read(place) => place,
            _ => return None,
        };
        let mut fields = Vec::new();
        while let Place::Field { place: object, index } = self.body.places[place as usize] {
            fields.push((index, self.body.place_types[place as usize]));
            place = object;
        }
        fields.reverse();
        let root = self.body.places[place as usize];
        // A lane has no address to hold, R-045.
        let is_held = !matches!(root, Place::Value(_) | Place::Lane { .. } | Place::Swizzle { .. });
        is_held.then_some((root, fields))
    }

    /// One use of an operand's name: rows of its own over what `operand_hold` holds, as if the use were written by hand
    /// there. The lowering computes a place at the first row that names it, so no two uses share one: a quote may use
    /// the name on paths that do not meet.
    fn operand_read(&mut self, operand: u32) -> u32 {
        let HeldOperand { root, fields } = self.operands[operand as usize].clone();
        let mut place = match root {
            OperandRoot::Constant(number, written) if written.is_float() => {
                return self.push(Expression::Float(number), written);
            }
            OperandRoot::Constant(number, written) => return self.push(Expression::Integer(number), written),
            OperandRoot::Local(local) => self.local_place(local),
            OperandRoot::Named { callee, constant_type, site } => self.named_place(callee, constant_type, site),
            OperandRoot::Pointee(local) => {
                let held = self.local_place(local);
                let pointer_type = self.body.locals[local as usize].local_type;
                let pointer = self.push(Expression::Read(held), pointer_type);
                let (pointee, _) = pointer_type.pointee(self.db).expect("the pointer of a place has a pointee");
                self.place_push(Place::Pointee(pointer), pointee)
            }
        };
        for (index, field_type) in fields {
            place = self.place_push(Place::Field { place, index }, field_type);
        }
        self.push_at(Expression::Read(place), self.body.place_types[place as usize], self.place_site(place))
    }

    /// The place of the constant `callee`, which the name at the byte `site` reads.
    pub(super) fn named_place(&mut self, callee: u32, constant_type: Type, site: u32) -> u32 {
        let place = self.place_push(Place::Named(callee), constant_type);
        self.named_sites.push((place, site));
        place
    }

    pub(super) fn local_place(&mut self, local: u32) -> u32 {
        self.range_variable_read(local);
        self.place_push(Place::Local(local), self.body.locals[local as usize].local_type)
    }

    /// What the name the node starts with is bound to, innermost first; `None` when no local or operand has it.
    pub(super) fn local_find(&self, node: NodeIndex) -> Option<Binding> {
        let (text, mark) = (self.view.token_text(node), self.view.mark(node));
        let Some(position) = self.names.iter().rposition(|bound| bound.is_named(text, mark)) else {
            return if text == CONTEXT_NAME { self.context_find() } else { None };
        };
        let bound = self.names[position];
        if !self.is_name_hidden(position) {
            return Some(self.binding_at(position));
        }
        // The block sees a constant of its own under the name of a local it does not capture.
        let is_unknown = matches!(name_find(self.db, self.scope_at(node), text), Found::Nothing { .. });
        is_unknown.then_some(Binding::Uncaptured(bound.span))
    }

    /// What `context` means here: no value in a constant that stands in a function's body, R-280.
    fn context_find(&self) -> Option<Binding> {
        if !self.sees_context || !has_context(self.db) {
            return None;
        }
        Some(if self.in_constant { Binding::Enclosing } else { Binding::Context })
    }

    /// The place of the pointer to the context, a local that the function starts with, R-315.
    fn context_place(&mut self) -> u32 {
        if let Some(local) = self.body.context_local {
            return self.local_place(local);
        }
        let context = queries::language_item(self.db, CONTEXT_NAME).expect("a name bound to the context has its type");
        let context_type = Type::named(self.db, context).pointer_to(self.db, true);
        let local = self.local_push(context_type, false);
        self.body.context_local = Some(local);
        // What the context starts as is a constant that this body needs.
        self.callee_index(Instance::of(self.db, context));
        self.local_place(local)
    }

    /// The argument a compile time parameter in scope has in the instance being checked, R-051.
    pub(super) fn parameter_find(&self, node: NodeIndex) -> Option<ParameterMeaning> {
        self.parameter_named(self.view.token_text(node))
    }

    fn parameter_named(&self, name: &str) -> Option<ParameterMeaning> {
        let index = self.parameters.iter().position(|parameter| name_text(self.db, parameter.name) == name)?;
        Some(ParameterMeaning { meaning: *self.arguments.get(index)?, kind: self.parameters[index].kind })
    }

    /// The type argument `object` names, the `T` of `T.zero`, or one attached to it, the `T.Item` of `T.Item.zero`;
    /// `None` for anything else.
    pub(super) fn type_argument_find(&self, object: NodeIndex) -> Option<Type> {
        if self.view.kind(object) == NodeKind::Member {
            let owner = self.type_argument_find(self.view.slot(object, 0)?)?;
            if owner.is_error() {
                return Some(Type::ERROR);
            }
            let name = self.member_name(object).0;
            // One this file does not see is reported where the path is read as a value.
            if attachment_unseen(self.db, &[self.scope.file], owner, name).is_some() {
                return None;
            }
            return type_member_find(self.db, owner, name);
        }
        if self.view.kind(object) != NodeKind::Identifier || self.local_find(object).is_some() {
            return None;
        }
        let parameter = self.parameter_find(object)?;
        (parameter.kind == CompileTimeKind::Type).then_some(parameter.meaning)
    }

    /// The place of a local, a template's operand or a capture; one that is not captured has none.
    pub(super) fn binding_place(&mut self, binding: Binding) -> u32 {
        match binding {
            Binding::Local(local) => self.local_place(local),
            Binding::Operand(operand) => {
                let read = self.operand_read(operand);
                self.place_of(read)
            }
            Binding::Capture(index) => self.captured_place(index),
            Binding::Context => self.context_place(),
            Binding::Enclosing | Binding::Uncaptured(_) | Binding::Refused => self.error_place(),
        }
    }

    /// The type a template's operand has where its name is read.
    pub(super) fn operand_type_held(&self, operand: u32) -> Type {
        let HeldOperand { root, fields } = &self.operands[operand as usize];
        if let Some(&(_, field_type)) = fields.last() {
            return field_type;
        }
        match *root {
            OperandRoot::Local(local) => self.body.locals[local as usize].local_type,
            OperandRoot::Pointee(local) => {
                let pointer_type = self.body.locals[local as usize].local_type;
                pointer_type.pointee(self.db).map_or(Type::ERROR, |(pointee, _)| pointee)
            }
            OperandRoot::Constant(_, written) => written,
            OperandRoot::Named { constant_type, .. } => constant_type,
        }
    }

    /// Whether what a template's operand names may be written.
    pub(super) fn is_operand_writable(&self, operand: u32) -> bool {
        match self.operands[operand as usize].root {
            OperandRoot::Local(local) => self.body.locals[local as usize].mutable && !self.is_captured_read_only(local),
            OperandRoot::Pointee(local) => {
                let pointer_type = self.body.locals[local as usize].local_type;
                pointer_type.pointee(self.db).is_some_and(|(_, mutable)| mutable)
            }
            OperandRoot::Constant(..) | OperandRoot::Named { .. } => false,
        }
    }

    pub(super) fn identifier_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let name = self.view.token_text(node);
        if let Some(binding) = self.local_find(node) {
            if let Binding::Enclosing = binding {
                return self.enclosing_name_read(node);
            }
            if let Binding::Uncaptured(declared) = binding {
                self.local_uncaptured_report(name, self.view.token_span(node), declared);
                return self.error_expression();
            }
            if let Binding::Local(local) = binding {
                let local_type = self.body.locals[local as usize].local_type;
                self.seen_at(node).local(self.view.token_span(node), local, local_type, false);
            }
            if let Some(known) = self.known_function_parameter(node) {
                return self.known_parameter_value(known, binding);
            }
            if let Binding::Operand(operand) = binding {
                return self.operand_read(operand);
            }
            if expected.is_some()
                && let Some(argument) = self.range_variable_open(node)
            {
                return self.open_value_build(OpenPart { node: node.into(), argument }, expected);
            }
            let place = self.binding_place(binding);
            return self.place_value(place);
        }
        if let Some(parameter) = self.parameter_find(node) {
            if parameter.kind == CompileTimeKind::Value && parameter.meaning.is_error() {
                return self.value_unknown(Type::scalar(Scalar::U64));
            }
            let Some(value) = parameter.meaning.as_value(self.db) else {
                let message = format!("`{name}` is a type, used as a value");
                self.error(Code::KindWrong, message, self.view.token_span(node), "a value goes here");
                return self.error_expression();
            };
            return self.literal_push(u128::from(value), Type::scalar(Scalar::U64));
        }
        let found = self.name_resolve(node);
        self.declaration_value(found, name, node, expected)
    }

    /// A read, in a list's constant, of a name of the body around it, which has no value there, R-280.
    fn enclosing_name_read(&mut self, node: NodeIndex) -> u32 {
        let parameter = self.parameter_find(node);
        if parameter.is_some_and(|parameter| parameter.meaning.as_known_function(self.db).is_some()) {
            // A function known at compile time is a constant all the same.
            return self.value_waits("P5");
        }
        self.enclosing_reads.push(self.view.token_span(node));
        self.error_expression()
    }

    /// What a name that is no local finds, a use of the alias it goes through recorded.
    pub(super) fn name_resolve(&self, node: NodeIndex) -> Found {
        let declared = name_declared(self.db, self.scope_at(node), self.view.token_text(node));
        if let Some(alias) = alias_of(&declared) {
            self.seen_at(node).uses(self.view.token_span(node), Target::Declaration(alias));
        }
        alias_follow(self.db, declared)
    }

    /// The value a declaration a name found gives: a constant's or a function; `expected` chooses among several
    /// functions of one name, R-186.
    pub(super) fn declaration_value(
        &mut self,
        found: Found,
        name: &str,
        node: NodeIndex,
        expected: Option<Type>,
    ) -> u32 {
        let span = self.member_name(node).1;
        let named = match found {
            Found::Declarations(named) => named,
            Found::Scalar(_) | Found::Lanes(_) | Found::TypeOfTypes => {
                let message = format!("`{name}` is a type, used as a value");
                self.error(Code::KindWrong, message, span, "a value goes here");
                return self.error_expression();
            }
            Found::Scope(_) => {
                self.error(Code::KindWrong, format!("`{name}` is a scope, used as a value"), span, "a value goes here");
                return self.error_expression();
            }
            Found::Nothing { .. } if generics::is_parameter_around(self.db, self.holder.declaration(self.db), name) => {
                return self.value_waits("P5");
            }
            Found::Mark(_) => {
                self.error(Code::KindWrong, format!("`{name}` is a mark, used as a value"), span, "a value goes here");
                return self.error_expression();
            }
            missing @ (Found::Private(_) | Found::Unset(_) | Found::Nothing { .. }) => {
                self.body.diagnostics.extend(missing.missing(self.db, "value", name, span));
                return self.error_expression();
            }
        };
        // Which function a name means `function_name_check` tells.
        if named.functions().is_empty() {
            self.seen_at(node).uses(self.view.last_token_span(node), Target::Declaration(named.first()));
        }
        let signature = queries::declaration_signature(self.db, named.first());
        match &signature.kind {
            // An alias is followed before it is asked, so one that stands here names nothing.
            SignatureKind::Error | SignatureKind::Alias(_) => self.error_expression(),
            SignatureKind::Integer { value, declared } => self.integer_into(*value, self.view.span(node), *declared),
            SignatureKind::Float { literal, declared } => {
                self.number_into(name_text(self.db, *literal), self.view.span(node), *declared)
            }
            SignatureKind::Character(character) => self.character_into(*character, self.view.span(node), None),
            SignatureKind::Boolean(truth) => self.push(Expression::Boolean(*truth), Type::scalar(Scalar::B8)),
            SignatureKind::Text { bytes, declared } => self.text_into(bytes, node, *declared),
            &SignatureKind::Constant(written) => self.constant_read_push(named.first(), written, span.start),
            SignatureKind::Function(_) | SignatureKind::Operator(_) | SignatureKind::Attached(_) => {
                self.function_name_check(&named.functions(), node, expected)
            }
            SignatureKind::Skipped if queries::is_macro(self.db, named.first()) => {
                // An expansion that gave its error leaves its calls as written, a macro among their arguments.
                if self.view.is_incomplete() {
                    return self.error_expression();
                }
                let message = format!("`{name}` is a macro, used as a value");
                self.error(Code::KindWrong, message, span, "only a call of it expands");
                self.error_expression()
            }
            SignatureKind::Primitive(_)
            | SignatureKind::TypeFunction
            | SignatureKind::Hook
            | SignatureKind::RequiredConstant(_)
            | SignatureKind::RequiredType => self.value_waits("P5"),
            SignatureKind::Struct(_)
            | SignatureKind::Union(_)
            | SignatureKind::Enum(_)
            | SignatureKind::CUnion(_)
            | SignatureKind::Distinct { .. }
            | SignatureKind::Type(_)
            | SignatureKind::Skipped => {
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

    /// A read of a constant whose value a body gives, at the byte `site` of the copy.
    pub(super) fn constant_read_push(&mut self, constant: Declaration, written: Type, site: u32) -> u32 {
        let callee = self.callee_index(Instance::of(self.db, constant));
        let place = self.named_place(callee, written, site);
        self.push_at(Expression::Read(place), written, site)
    }

    /// The names of the path a node writes and how far it leads; `None` for one whose first name is a local or a
    /// compile time parameter and for any other expression.
    pub(super) fn path_follow(&self, node: NodeIndex) -> Option<(Vec<PathName<'checker>>, Walk)> {
        // Nearly every node asked starts with a local, so the names are read only once it is known to start with none.
        let root = queries::path_root(self.view.tree, node)?;
        if self.local_find(node).is_some() {
            return None;
        }
        let root_name = self.view.text_at(root);
        if self.parameters.iter().any(|parameter| name_text(self.db, parameter.name) == root_name) {
            return None;
        }
        let names = path_names(&self.view, node)?;
        debug_assert_eq!(names[0].text, root_name, "the root of a path is its first name");
        let walk = path_walk(self.db, self.scope_at(node), &path_texts(&names));
        Some((names, walk))
    }

    /// `path_follow`, its names recorded.
    pub(super) fn path_find(&self, node: NodeIndex) -> Option<(Vec<PathName<'checker>>, Walk)> {
        let (names, walk) = self.path_follow(node)?;
        path_seen(self.db, self.seen_at(node), names.iter().map(|name| name.span), &walk);
        Some((names, walk))
    }

    /// What `scope.name` or `Type.name` finds, nothing for a value that an enum names; a name before the last that finds
    /// nothing is reported here, and `None` is a member of a value.
    pub(super) fn member_named(&mut self, member: NodeIndex) -> Option<Found> {
        let (names, walk) = self.path_find(member)?;
        if walk.steps.len() == names.len() {
            return Some(walk.found);
        }
        // `Direction.north`, where a walk ends before a value that an enum names.
        if walk.steps.len() + 1 == names.len() && walk.found.is_declared_type() {
            let enumeration = walk.found.declaration();
            let in_error = enumeration
                .is_some_and(|named| queries::declaration_signature(self.db, named).kind == SignatureKind::Error);
            return Some(Found::Nothing { silent: in_error });
        }
        let is_unknown = walk.found == (Found::Nothing { silent: false });
        if is_unknown && self.path_names_variant(member, &names[..walk.steps.len()]) {
            self.value_waits("P3");
            return Some(Found::Nothing { silent: true });
        }
        let PathName { text: name, span } = names[walk.steps.len().saturating_sub(1)];
        let error = walk.found.missing(self.db, "scope or value", name, span)?;
        self.body.diagnostics.push(error);
        Some(Found::Nothing { silent: true })
    }

    /// Whether the path a member writes stops at a declaration an error reported elsewhere left without a value.
    pub(super) fn object_failed(&self, member: NodeIndex) -> bool {
        let object = self.path_follow(member).and_then(|(_, walk)| walk.found.declaration());
        object.is_some_and(|object| queries::declaration_signature(self.db, object).kind == SignatureKind::Error)
    }

    /// Whether a member writes a variant through its union, `Shape.circle`, which R-118 brings at P3, or a value
    /// through its enum.
    pub(super) fn names_variant(&self, member: NodeIndex) -> bool {
        // `T.dark`, of the type a parameter stands for in this instance.
        if let Some(argument) = self.view.slot(member, 0).and_then(|object| self.type_argument_find(object)) {
            let name = self.member_name(member).0;
            return match members_of(self.db, argument) {
                Members::Variants(variants) => variants.iter().any(|variant| name_text(self.db, variant.name) == name),
                Members::Values(signature) => {
                    signature.values.iter().any(|value| name_text(self.db, value.name) == name)
                }
                _ => false,
            };
        }
        self.path_follow(member).is_some_and(|(names, _)| self.path_names_variant(member, &names))
    }

    /// Whether the last name of a path is a variant of the union, or a value of the enum, that the names before it lead
    /// to.
    fn path_names_variant(&self, node: NodeIndex, names: &[PathName<'_>]) -> bool {
        let Some((variant, union)) = names.split_last() else { return false };
        let walk = path_walk(self.db, self.scope_at(node), &path_texts(union));
        walk.steps.len() == union.len()
            && walk.found.declaration().is_some_and(|union| variant_find(self.db, union, variant.text).is_some())
    }

    /// The name after a member's `.`, which R-143 points at, or any other node's last token, and its span.
    pub(super) fn member_name(&self, node: NodeIndex) -> (&'checker str, Span) {
        let last = self.view.tree.last_token(node);
        let text = std::str::from_utf8(self.view.tree.tokens.text(last, self.view.source)).unwrap_or_default();
        (text, self.view.place(last))
    }
}
