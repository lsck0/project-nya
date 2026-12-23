//! Names, R-258, and what they give: the lookup in a file, the prelude and the scalars, a path through scopes, an alias
//! followed to what it names, a local's scope, a declaration used as a value, and `let`.

use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::Arc;

use super::{
    BodyChecker, Db, Expression, Local, NEEDS_MAX, Place, SignatureKind, Statement, Type, View, file_broken, prelude,
};
use super::{declaration_kind, declaration_name_span, declaration_table, scope_name, scopes};
use crate::database::{
    self as queries, BLOCK_NONE, Declaration, DeclarationKind, DeclarationTable, NameEntry, ScopeTarget, SourceFile,
    declaration_index, declaration_name,
};
use crate::diagnostic::{Code, Diagnostic, FileId, Span};
use crate::lang::Scalar;
use crate::syntax::{NodeIndex, NodeKind, TokenIndex};

/// Where a name is looked up: in a file and, inside a function, in the constants of the blocks around it first.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Scope {
    pub(super) file: SourceFile,
    /// The function and the block of its body, by its index in the function's `BodyTable`.
    pub(super) block: Option<(Declaration, u32)>,
}

impl Scope {
    /// The scope a declaration stands in.
    pub(super) fn of(db: Db<'_>, declaration: Declaration) -> Self {
        let block = declaration.owner(db).and_then(|owner| {
            let table = queries::body_declarations(db, owner);
            let mut positions = table.names.named(declaration_name(db, declaration));
            let position = positions.find(|&position| table.names.ordered(position).declaration == declaration)?;
            Some((owner, table.entry_blocks[table.names.order[position] as usize]))
        });
        Self { file: declaration.file(db), block }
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
        let names = queries::scope_declarations(db, file);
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

    fn first_entry(&self) -> &NameEntry {
        let first = self.positions.get(0).expect("a name found has a declaration");
        self.names.ordered(first)
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = &NameEntry> {
        let public_only = self.public_only;
        self.positions
            .iter()
            .map(|position| self.names.ordered(position))
            .filter(move |entry| entry.public || !public_only)
    }

    /// The first declaration in source order, which a type, a value or a scope name means.
    pub(super) fn first(&self) -> Declaration {
        self.first_entry().declaration
    }

    fn kind(&self) -> DeclarationKind {
        self.first_entry().kind
    }
}

/// What a name finds, an alias followed to what it names.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Found {
    Declarations(Named),
    /// A scope no declaration of its own binds: one a directory's scope holds, R-021.
    Scope(ScopeTarget),
    Scalar(Scalar),
    /// A declaration of an imported file that is not `pub`, R-022.
    Private(Declaration),
    /// Nothing; `silent` when a diagnostic elsewhere says why, a file that did not read or parse among them.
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

    /// The scope this names, its target `None` when a diagnostic elsewhere says why it has none; `None` for what is no
    /// scope.
    pub(super) fn scope(&self, db: Db<'_>) -> Option<Option<ScopeTarget>> {
        match self {
            Self::Scope(target) => Some(Some(*target)),
            Self::Nothing { silent: true } => Some(None),
            Self::Declarations(named) if named.kind() == DeclarationKind::Import => {
                match queries::declaration_signature(db, named.first()).kind {
                    SignatureKind::Import(target) => Some(target),
                    _ => Some(None),
                }
            }
            _ => None,
        }
    }

    /// The error of a name that finds nothing its file may name, `what` the kind of thing wanted; `None` for any other
    /// name and for one reported elsewhere.
    pub(super) fn missing(&self, db: Db<'_>, what: &str, name: &str, span: Span) -> Option<Diagnostic> {
        match self {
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
            _ => None,
        }
    }
}

/// A name in a scope, R-258: the constants of the blocks around it, innermost first, the file's own declarations, then
/// the prelude's public ones, then the scalars.
pub(super) fn name_find(db: Db<'_>, scope: Scope, name: &str) -> Found {
    alias_follow(db, name_declared(db, scope, name))
}

/// `name_find` before an alias it finds is followed. `_` declares no name, R-064, and a name that shadows the prelude's
/// or the language's own has its error where it is declared, R-210, and no other where it is used.
fn name_declared(db: Db<'_>, scope: Scope, name: &str) -> Found {
    if name == "_" {
        return Found::Nothing { silent: false };
    }
    let file = scope.file;
    let core = prelude(db);
    let outer = || {
        let core = core.filter(|&core| core != file);
        let public = core.and_then(|core| Named::find(db, core, name, true)).map(Found::Declarations);
        public.or_else(|| Scalar::from_name(name).map(Found::Scalar))
    };
    match scope.constants_find(db, name).or_else(|| Named::find(db, file, name, false)) {
        Some(_) if outer().is_some() => Found::Nothing { silent: true },
        Some(own) => Found::Declarations(own),
        None => outer().unwrap_or_else(|| Found::Nothing {
            silent: file_broken(db, file) || core.is_some_and(|core| file_broken(db, core)),
        }),
    }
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
                None => Found::Nothing { silent: file_broken(db, file) },
            },
        },
        Some(ScopeTarget::Directory(directory)) => {
            let held = queries::directory_scopes(db, directory);
            match held.named(name) {
                [entry] => Found::Scope(entry.target),
                [] => Found::Nothing { silent: held.broken },
                // Two scopes of one name are an error at their stated names, R-021.
                _ => Found::Nothing { silent: true },
            }
        }
    }
}

/// What an alias names, anything else unchanged.
fn alias_follow(db: Db<'_>, found: Found) -> Found {
    match alias_of(&found) {
        Some(alias) => queries::alias_target(db, alias),
        None => found,
    }
}

/// The alias a name found, before it is followed.
fn alias_of(found: &Found) -> Option<Declaration> {
    match found {
        Found::Declarations(named) if named.kind() == DeclarationKind::Alias => Some(named.first()),
        _ => None,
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
            let member = member_of(db, file, &found, name, &|alias| Some(queries::alias_target(db, alias)));
            let Ok(Some(member)) = member else { break };
            steps.push(member.declaration());
            found = alias_follow(db, member);
        }
        Self { steps, found }
    }
}

/// What an alias names, `None` when it is still to be followed.
type Followed<'follow> = &'follow dyn Fn(Declaration) -> Option<Found>;

/// A name after `found.` as a file sees it, an alias itself; `None` when `found` is no scope and no type, and the
/// error an alias to follow first.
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
            type_member(db, file, named.first(), name, followed).map(Some)
        }
        _ => Ok(None),
    }
}

/// A member of a declared type, `const Counter.doubled := ...`, R-210, which stands in the type's own scope; seen from
/// another file when it is `pub`, R-022.
fn type_member(
    db: Db<'_>,
    file: SourceFile,
    owner: Declaration,
    name: &str,
    followed: Followed<'_>,
) -> Result<Found, Declaration> {
    let positions = type_members(db, owner, name, followed)?;
    let table = declaration_table(db, owner);
    let declared = owner.file(db);
    let seen = Named::listed(table.clone(), &positions, declared != file);
    Ok(match (seen, Named::listed(table, &positions, false)) {
        (Some(named), _) => Found::Declarations(named),
        (None, Some(private)) => Found::Private(private.first()),
        (None, None) => Found::Nothing { silent: file_broken(db, declared) },
    })
}

/// The positions in the order of a type's scope of its members named `name`, in source order: those declared by the
/// type's own name or by any alias of it.
pub(super) fn type_members(
    db: Db<'_>,
    owner: Declaration,
    name: &str,
    followed: Followed<'_>,
) -> Result<Vec<u32>, Declaration> {
    let scope = Scope::of(db, owner);
    let table = declaration_table(db, owner);
    let blocks = scope.block.map(|(function, block)| (queries::body_declarations(db, function), block));
    let mut members = Vec::new();
    for &position in table.members_named(name) {
        let is_here = blocks
            .as_ref()
            .is_none_or(|(body, block)| body.entry_blocks[table.order[position as usize] as usize] == *block);
        let Some((holder, _)) = table.text_of(table.ordered(position as usize).name).rsplit_once('.') else { continue };
        let is_own = is_here
            && (holder == declaration_name(db, owner)
                || match alias_of(&name_declared(db, scope, holder)) {
                    Some(alias) => followed(alias).ok_or(alias)?.declaration() == Some(owner),
                    None => false,
                });
        if is_own {
            members.push(position);
        }
    }
    Ok(members)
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

/// The names of a path from a scope, its first found as `name_find` finds one.
pub(super) fn path_walk(db: Db<'_>, scope: Scope, names: &[&str]) -> Walk {
    let first = names.first().map_or(Found::Nothing { silent: true }, |name| name_declared(db, scope, name));
    Walk::over(db, scope.file, first, names.iter().copied().skip(1), true)
}

/// What an alias's path, `NameEntry::target`, starts from, the import it quotes or what its first name declares, and
/// the names after it.
fn target_open<'target>(db: Db<'_>, scope: Scope, target: &'target str) -> (Found, std::str::Split<'target, char>) {
    if let Some((path, names)) = target.strip_prefix('"').and_then(|quoted| quoted.rsplit_once('"')) {
        let import = scopes::import_scope(db, path).map_or(Found::Nothing { silent: true }, Found::Scope);
        // The names after an import start with a `.`.
        let mut names = names.split('.');
        names.next();
        return (import, names);
    }
    let mut names = target.split('.');
    let first = names.next().map_or(Found::Nothing { silent: true }, |name| name_declared(db, scope, name));
    (first, names)
}

/// The path an alias states from its scope: after an import's quoted path, the names in it.
pub(super) fn target_walk(db: Db<'_>, scope: Scope, target: &str) -> Walk {
    let (first, names) = target_open(db, scope, target);
    Walk::over(db, scope.file, first, names, !target.starts_with('"'))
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
/// takes none of the thread's. A path that stops early or finds nothing is its alias's own error, once, R-380.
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
            let table = declaration_table(db, alias);
            let target = table.entry(declaration_name(db, alias), alias).map(|entry| table.text_of(entry.target));
            let (found, names) = target_open(db, Scope::of(db, alias), target.unwrap_or_default());
            let names: Vec<String> = names.map(str::to_owned).collect();
            open.push(Following { alias, found, names, next: 0 });
            known.insert(declaration_index(alias), None);
        }
        let Some(path) = open.last_mut() else { return Some(nothing) };
        if let Some(step) = alias_of(&path.found) {
            match known.get(&declaration_index(step)) {
                Some(Some(found)) => path.found = found.clone(),
                // It needs itself.
                Some(None) => return Some(nothing),
                None => waiting = Some(step),
            }
            continue;
        }
        let is_missing = matches!(path.found, Found::Nothing { .. } | Found::Private(_));
        if let Some(name) = path.names.get(path.next).filter(|_| !is_missing) {
            // An alias still being followed is taken for none of the type's: it cannot name the type it needs.
            let followed = |alias: Declaration| {
                known.get(&declaration_index(alias)).map(|found| found.clone().unwrap_or_else(|| nothing.clone()))
            };
            match member_of(db, path.alias.file(db), &path.found, name, &followed) {
                Ok(member) => {
                    path.found = member.unwrap_or_else(|| nothing.clone());
                    path.next += 1;
                }
                Err(alias) => waiting = Some(alias),
            }
            continue;
        }
        let found = if is_missing { nothing.clone() } else { path.found.clone() };
        known.insert(declaration_index(path.alias), Some(found.clone()));
        open.pop();
        if open.is_empty() {
            return Some(found);
        }
    }
}

/// The declarations an alias's path names as far as no other alias has to be followed.
pub(super) fn first_names(db: Db<'_>, alias: Declaration) -> Vec<Declaration> {
    let table = declaration_table(db, alias);
    let Some(entry) = table.entry(declaration_name(db, alias), alias) else { return Vec::new() };
    let (mut found, names) = target_open(db, Scope::of(db, alias), table.text_of(entry.target));
    let mut steps: Vec<Declaration> = found.declaration().into_iter().collect();
    for name in names {
        let member = match alias_of(&found) {
            Some(_) => break,
            None => member_of(db, alias.file(db), &found, name, &|_| None),
        };
        let Ok(Some(member)) = member else { break };
        found = member;
        steps.extend(found.declaration());
    }
    steps
}

/// The names of `name` or `scope.name` with their spans, R-143; `None` for any other expression.
pub(super) fn path_names<'syntax>(view: &View<'syntax>, node: NodeIndex) -> Option<Vec<(&'syntax str, Span)>> {
    let name = |token: TokenIndex| {
        let range = view.tree.tokens.range(token);
        let text = std::str::from_utf8(view.tree.tokens.text(token, view.source)).unwrap_or_default();
        (text, Span::new(FileId(0), range.start, range.end))
    };
    queries::path_tokens(view.tree, node).map(|tokens| tokens.into_iter().map(name).collect())
}

/// A name bound in a body: its text, the local it is and where it is bound.
#[derive(Clone, Copy)]
pub(super) struct Bound<'checker> {
    pub text: &'checker str,
    pub local: u32,
    pub span: Span,
}

/// The local a name means in a scope, `None` when none has it or when its binding is R-210's error, which it names.
pub(super) fn local_named<'names>(
    db: Db<'_>,
    scope: Scope,
    names: &'names [Bound<'names>],
    name: &str,
) -> Option<&'names Bound<'names>> {
    let bound = names.iter().rfind(|bound| bound.text == name)?;
    scopes::local_shadow_error(db, scope, name, bound.span).is_none().then_some(bound)
}

/// The error of a type that names a local, R-210.
pub(super) fn local_type_error(bound: &Bound<'_>, span: Span) -> Diagnostic {
    Diagnostic::error(Code::KindWrong, format!("`{}` is a local, no type", bound.text))
        .with_primary(span, "a type goes here")
        .with_secondary(bound.span, "bound here")
}

/// The paths a declaration writes in source order: the type its own name is a member of, and those of its type and its
/// value. The body of a function is left out: it sees no local of the body around it.
fn constant_paths(view: &View<'_>, constant: NodeIndex) -> Vec<NodeIndex> {
    let mut paths = Vec::new();
    let owner = view.slot(constant, 0).filter(|&name| view.kind(name) == NodeKind::Member);
    let mut stack: Vec<NodeIndex> =
        [view.slot(constant, 2), view.slot(constant, 1), owner].into_iter().flatten().collect();
    while let Some(node) = stack.pop() {
        match view.kind(node) {
            NodeKind::Identifier | NodeKind::Member => paths.push(node),
            NodeKind::Block => {}
            // The name of a member or a parameter is none it looks up; a function type's may be its type alone.
            NodeKind::Field | NodeKind::Parameter if view.slot(node, 1).is_some() => {
                stack.extend([view.slot(node, 2), view.slot(node, 1)].into_iter().flatten());
            }
            NodeKind::Field => stack.extend(view.slot(node, 2)),
            _ => stack.extend(view.children(node).into_iter().rev()),
        }
    }
    paths
}

impl<'checker> BodyChecker<'checker> {
    /// Enters a block's scope, its constants visible from its first statement on, since order says nothing, R-198;
    /// returns the scope around it. A constant bound twice in the block or shadowing a name around it is R-210's error.
    pub(super) fn scope_enter(&mut self, block: NodeIndex) -> Scope {
        let around = self.scope;
        let Some((owner, summary)) = &self.constants else { return around };
        let Some(index) = summary.blocks.iter().position(|declaring| declaring.node == block) else { return around };
        let (owner, index) = (*owner, index as u32);
        self.scope.block = Some((owner, index));
        let shadowed = |name: &str, span: Span| match self.names.iter().rfind(|bound| bound.text == name) {
            Some(bound) => Some(
                Diagnostic::error(Code::NameTaken, format!("`{name}` shadows a local"))
                    .with_primary(span, "bound again here")
                    .with_secondary(bound.span, "first bound here"),
            ),
            None => scopes::shadow_error(self.db, around, name, span),
        };
        let table = queries::body_declarations(self.db, owner);
        let errors = scopes::names_diagnostics(self.db, &table.names, |name| table.named(name, index), shadowed);
        self.body.diagnostics.extend(errors);
        around
    }

    /// Binds a name to a local in the block being checked, a parameter's in the function's own. What R-210 refuses is
    /// an error naming both bindings, and the name still binds, so its uses are not errors too: a name bound twice in
    /// one block, one shadowing an outer `let mut`, one shadowing a constant. A name of the prelude it may take.
    pub(super) fn name_bind(&mut self, name: NodeIndex, local: u32) {
        let text = self.view.token_text(name);
        // The discard binds nothing, R-061.
        if text == "_" {
            return;
        }
        let span = self.view.token_span(name);
        let outer = self.names.iter().rposition(|bound| bound.text == text);
        let refused = outer.and_then(|position| {
            let bound = self.names[position];
            if position >= self.block_names {
                return Some((format!("`{text}` is bound twice in one block"), bound.span));
            }
            let mutable = self.body.locals[bound.local as usize].mutable;
            mutable.then(|| (format!("`{text}` shadows an outer `let mut`"), bound.span))
        });
        if let Some((message, first)) = refused {
            let error = Diagnostic::error(Code::NameTaken, message)
                .with_primary(span, "bound again here")
                .with_secondary(first, "first bound here");
            self.body.diagnostics.push(error);
        } else if let Some(error) = scopes::local_shadow_error(self.db, self.scope, text, span) {
            self.body.diagnostics.push(error);
        }
        self.names.push(Bound { text, local, span });
    }

    /// `let name := value`, `let mut` when it may be written, R-047.
    pub(super) fn let_check(&mut self, statement: NodeIndex) -> Statement {
        for slot in [3, 4] {
            if self.view.slot(statement, slot).is_some() {
                harness::not_supported("P1b");
            }
        }
        let Some(name) = self.view.slot(statement, 0).filter(|&name| self.view.kind(name) == NodeKind::Identifier)
        else {
            harness::not_supported("P6")
        };
        let text = self.view.token_text(name);
        // The discard, R-061.
        if text == "_" {
            harness::not_supported("P6");
        }
        let mutable = self.view.follows_mut(name);
        let declared = self.view.slot(statement, 1).map(|node| self.type_read(node));
        let checked = match self.view.slot(statement, 2) {
            Some(value) => {
                if mutable && declared.is_none() && self.is_untyped(value) {
                    self.untyped_mut_check(name, value)
                } else {
                    self.expression_check(value, declared)
                }
            }
            None => {
                let message = format!("`let {text}` takes a value, `let {text} := ...`");
                self.error(Code::BodyMissing, message, self.view.token_span(name), "no value");
                self.error_expression()
            }
        };
        let local_type = declared.unwrap_or(self.type_of(checked));
        self.body.locals.push(Local { local_type, mutable, addressed: false });
        let local = (self.body.locals.len() - 1) as u32;
        self.name_bind(name, local);
        Statement::Let { local, value: checked }
    }

    /// The error of a `let mut` from an untyped value that states no type, R-210, its help naming the first type the
    /// value fits, or `s32` for operators over untyped values, whose fold is P2's, R-261: the type is missing whatever it
    /// gives. A value that fits none is its own error alone.
    fn untyped_mut_check(&mut self, name: NodeIndex, value: NodeIndex) -> u32 {
        let text = self.view.token_text(name);
        let unstated = |view: &View<'_>, scalar: Scalar| {
            let message = format!("`let mut {text}` starts from an untyped value and states no type");
            Diagnostic::error(Code::TypeUnstated, message)
                .with_primary(view.token_span(name), "of which type?")
                .with_help(format!("state it, `let mut {text}: {scalar} = ...`"))
        };
        if !self.is_literal(value) {
            self.body.diagnostics.push(unstated(&self.view, Scalar::S32));
            return self.error_expression();
        }
        let reported = self.body.diagnostics.len();
        for scalar in [Scalar::S32, Scalar::S64, Scalar::U64, Scalar::S128, Scalar::U128] {
            let checked = self.expression_check(value, Some(Type::scalar(scalar)));
            if self.body.diagnostics.len() > reported {
                self.body.diagnostics.truncate(reported);
                continue;
            }
            self.body.diagnostics.push(unstated(&self.view, scalar));
            return checked;
        }
        self.expression_check(value, None)
    }

    /// The errors of a constant of a body that names a local in its type, its signature or its value: a local is no
    /// type, and its value is known only at run time, R-210. The constant's own check knows no local, so it is refused
    /// here and what its own check says is dropped, R-142.
    pub(super) fn constant_locals_check(&mut self, statement: NodeIndex, constant: NodeIndex) {
        let value = self.view.slot(constant, 2);
        let mut errors: Vec<Diagnostic> = Vec::new();
        for node in constant_paths(&self.view, constant) {
            let Some(&(name, span)) = path_names(&self.view, node).unwrap_or_default().first() else { continue };
            let Some(bound) = local_named(self.db, self.scope, &self.names, name) else { continue };
            errors.push(if value == Some(node) {
                let message = format!("a constant is computed at compile time, and `{name}` is a local");
                Diagnostic::error(Code::KindWrong, message)
                    .with_primary(span, "known only at run time")
                    .with_secondary(bound.span, "bound here")
            } else {
                local_type_error(bound, span)
            });
        }
        if errors.is_empty() {
            return;
        }
        self.body.diagnostics.extend(errors);
        if let Some((_, summary)) = &self.constants {
            let names = &summary.names;
            let first = names.entries.partition_point(|entry| entry.start < self.view.start(statement));
            let bound = names.entries[first..].iter().take_while(|entry| entry.node == statement).count();
            self.body.refused.extend(&names.declarations[first..first + bound]);
        }
    }

    pub(super) fn local_find(&self, name: &str) -> Option<u32> {
        self.names.iter().rev().find(|bound| bound.text == name).map(|bound| bound.local)
    }

    pub(super) fn identifier_check(&mut self, node: NodeIndex) -> u32 {
        let name = self.view.token_text(node);
        if let Some(local) = self.local_find(name) {
            let local_type = self.body.locals[local as usize].local_type;
            let place = self.place_push(Place::Local(local), local_type);
            return self.push(Expression::Read(place), local_type);
        }
        let found = name_find(self.db, self.scope, name);
        self.declaration_value(found, name, node)
    }

    /// The value a declaration a name found gives: an integer constant's value; anything else is no value at week 4.
    pub(super) fn declaration_value(&mut self, found: Found, name: &str, node: NodeIndex) -> u32 {
        let span = self.member_name(node).1;
        let named = match found {
            Found::Declarations(named) => named,
            Found::Scalar(_) => {
                let message = format!("`{name}` is a type, used as a value");
                self.error(Code::KindWrong, message, span, "a value goes here");
                return self.error_expression();
            }
            Found::Scope(_) => {
                self.error(Code::KindWrong, format!("`{name}` is a scope, used as a value"), span, "a value goes here");
                return self.error_expression();
            }
            missing @ (Found::Private(_) | Found::Nothing { .. }) => {
                self.body.diagnostics.extend(missing.missing(self.db, "value", name, span));
                return self.error_expression();
            }
        };
        let signature = queries::declaration_signature(self.db, named.first());
        match &signature.kind {
            // An alias is followed before it is asked, so one that stands here names nothing.
            SignatureKind::Error | SignatureKind::Alias(_) => self.error_expression(),
            SignatureKind::Integer { value, declared } => self.integer_into(*value, node, *declared),
            SignatureKind::Float { .. } => harness::not_supported("P1a"),
            SignatureKind::Boolean(truth) => self.push(Expression::Boolean(*truth), Type::scalar(Scalar::B8)),
            SignatureKind::Text { bytes, declared } => self.text_into(bytes, node, *declared),
            SignatureKind::Function(_) | SignatureKind::Operator(_) | SignatureKind::Primitive(_) => {
                harness::not_supported("P3")
            }
            SignatureKind::Struct(_) | SignatureKind::Union(_) | SignatureKind::Skipped => {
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

    /// How far the path a node writes leads; `None` for one whose first name is a local and for any other expression.
    pub(super) fn path_find(&self, node: NodeIndex) -> Option<(Vec<(&'checker str, Span)>, Walk)> {
        let names = path_names(&self.view, node).filter(|names| self.local_find(names[0].0).is_none())?;
        let texts: Vec<&str> = names.iter().map(|(text, _)| *text).collect();
        let walk = path_walk(self.db, self.scope, &texts);
        Some((names, walk))
    }

    /// What `scope.name` or `Type.name` finds; a name before the last that finds nothing is reported here, and `None`
    /// is a member of a value.
    pub(super) fn member_named(&mut self, member: NodeIndex) -> Option<Found> {
        let (names, walk) = self.path_find(member)?;
        if walk.steps.len() == names.len() {
            return Some(walk.found);
        }
        let (name, span) = names[walk.steps.len().saturating_sub(1)];
        let error = walk.found.missing(self.db, "scope or value", name, span)?;
        self.body.diagnostics.push(error);
        Some(Found::Nothing { silent: true })
    }

    /// The name after a member's `.`, which R-143 points at, or any other node's last token, and its span.
    pub(super) fn member_name(&self, node: NodeIndex) -> (&'checker str, Span) {
        let last = self.view.tree.last_token(node);
        let range = self.view.tree.tokens.range(last);
        let text = std::str::from_utf8(self.view.tree.tokens.text(last, self.view.source)).unwrap_or_default();
        (text, Span::new(FileId(0), range.start, range.end))
    }
}
