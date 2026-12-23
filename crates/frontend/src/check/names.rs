//! Names, R-258, and what they give: the lookup in a file, the prelude and the scalars, a path through scopes, an alias
//! followed to what it names, a local's scope, a declaration used as a value, and `let`.

use std::ops::Range;
use std::sync::Arc;

use super::{BodyChecker, Db, Expression, Local, Place, SignatureKind, Statement, Type, View, file_broken, prelude};
use super::{declaration_name_span, declaration_table, scope_name, scopes};
use crate::database::{
    self as queries, BLOCK_NONE, Declaration, DeclarationKind, DeclarationTable, NameEntry, ScopeTarget, SourceFile,
    declaration_name,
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
                    return Some(Named { names: table.names.clone(), positions, public_only: false });
                }
                block = table.parents[block as usize];
            }
            scope = Self::of(db, owner);
        }
        None
    }
}

/// The declarations a name found in one file, in source order: a run of its declaration table, its public ones alone
/// when `public_only`.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Named {
    names: Arc<DeclarationTable>,
    positions: Range<usize>,
    public_only: bool,
}

impl Named {
    /// The declarations of `name` in a file; `None` when it has none.
    pub(super) fn find(db: Db<'_>, file: SourceFile, name: &str, public_only: bool) -> Option<Self> {
        let names = queries::scope_declarations(db, file);
        let positions = names.named(name);
        let first = positions.clone().find(|&position| names.ordered(position).public || !public_only)?;
        Some(Self { positions: first..positions.end, names, public_only })
    }

    pub(super) fn entries(&self) -> impl Iterator<Item = &NameEntry> {
        let public_only = self.public_only;
        self.positions
            .clone()
            .map(|position| self.names.ordered(position))
            .filter(move |entry| entry.public || !public_only)
    }

    /// The first declaration in source order, which a type, a value or a scope name means.
    pub(super) fn first(&self) -> Declaration {
        self.names.ordered(self.positions.start).declaration
    }

    fn kind(&self) -> DeclarationKind {
        self.names.ordered(self.positions.start).kind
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
                let mut error =
                    Diagnostic::error(Code::NameUnknown, format!("`{name}` is not `pub` in `{scope}`, R-022"))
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

/// `name_find` before an alias it finds is followed.
fn name_declared(db: Db<'_>, scope: Scope, name: &str) -> Found {
    if let Some(constants) = scope.constants_find(db, name) {
        return Found::Declarations(constants);
    }
    let file = scope.file;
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

/// Refuses a file that declares two functions of one name, parameters and result, R-186.
pub(crate) fn overloads_unique_check(db: Db<'_>, file: SourceFile) {
    let names = queries::scope_declarations(db, file);
    let mut position = 0;
    while position < names.order.len() {
        let name = declaration_name(db, names.ordered(position).declaration);
        let run = names.named(name);
        position = run.end;
        // An operator's or a member's declaration has no name of the scope's.
        if run.len() < 2 || matches!(name, "" | "_") {
            continue;
        }
        let mut overloads: Vec<(Vec<Type>, Type)> = Vec::new();
        for entry in run.map(|position| names.ordered(position)) {
            if entry.kind != DeclarationKind::Function {
                continue;
            }
            let signature = queries::declaration_signature(db, entry.declaration);
            let Some(function) = signature.function().filter(|_| signature.diagnostics.is_empty()) else { continue };
            let overload = (function.parameters.clone(), function.result);
            // A type of a file that did not parse is in error without a word here, R-380, and equals no other.
            let is_error = overload.1.is_error() || overload.0.contains(&Type::ERROR);
            if !is_error && overloads.contains(&overload) {
                harness::not_supported("P2");
            }
            overloads.push(overload);
        }
    }
}

/// A name of an imported scope: a file's public declarations or a directory's scopes; nothing to say when the import
/// names no scope of the program.
fn member_declared(db: Db<'_>, target: Option<ScopeTarget>, name: &str) -> Found {
    match target {
        None => Found::Nothing { silent: true },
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
    match &found {
        Found::Declarations(named) if named.kind() == DeclarationKind::Alias => {
            queries::alias_target(db, named.first())
        }
        _ => found,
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
            found = match (found.scope(db), &found) {
                (Some(target), _) => member_declared(db, target, name),
                (None, Found::Declarations(named)) if named.kind() == DeclarationKind::Type => {
                    type_member(db, file, named.first(), name)
                }
                _ => break,
            };
            steps.push(found.declaration());
            found = alias_follow(db, found);
        }
        Self { steps, found }
    }
}

/// A member of a declared type, `const Counter.doubled := ...`, R-210, which stands in the type's own scope; seen from
/// another file when it is `pub`, R-022.
fn type_member(db: Db<'_>, file: SourceFile, owner: Declaration, name: &str) -> Found {
    let member = format!("{}.{name}", declaration_name(db, owner));
    let scope = Scope::of(db, owner);
    let find = |public_only| match scope.block {
        Some(_) => scope.constants_find(db, &member),
        None => Named::find(db, scope.file, &member, public_only),
    };
    match (find(scope.file != file), find(false)) {
        (Some(named), _) => Found::Declarations(named),
        (None, Some(private)) => Found::Private(private.first()),
        (None, None) => Found::Nothing { silent: file_broken(db, scope.file) },
    }
}

/// The names of a path from a scope, its first found as `name_find` finds one.
pub(super) fn path_walk(db: Db<'_>, scope: Scope, names: &[&str]) -> Walk {
    let first = names.first().map_or(Found::Nothing { silent: true }, |name| name_declared(db, scope, name));
    Walk::over(db, scope.file, first, names.iter().copied().skip(1), true)
}

/// The path an alias states, `NameEntry::target`, from its scope: after an import's quoted path, the names in it.
pub(super) fn target_walk(db: Db<'_>, scope: Scope, target: &str) -> Walk {
    if !target.starts_with('"') {
        return path_walk(db, scope, &target.split('.').collect::<Vec<&str>>());
    }
    let (path, names) = target[1..].rsplit_once('"').unwrap_or_default();
    let import = scopes::import_scope(db, path).map_or(Found::Nothing { silent: true }, Found::Scope);
    Walk::over(db, scope.file, import, names.split('.').skip(1), false)
}

/// `alias_target`'s body.
pub(crate) fn alias_target_build(db: Db<'_>, alias: Declaration) -> Found {
    let names = declaration_table(db, alias);
    let Some(entry) = names.entry(declaration_name(db, alias), alias) else {
        return Found::Nothing { silent: true };
    };
    match target_walk(db, Scope::of(db, alias), names.text_of(entry.target)) {
        // A path that stops early or finds nothing is the alias's own error, once, R-380.
        Walk { steps, found }
            if steps.len() == target_names(names.text_of(entry.target))
                && !matches!(found, Found::Nothing { .. } | Found::Private(_)) =>
        {
            found
        }
        _ => Found::Nothing { silent: true },
    }
}

/// How many names an alias's path has, an import's not among them.
pub(super) fn target_names(target: &str) -> usize {
    match target.rsplit_once('"') {
        Some((_, names)) => names.split('.').skip(1).count(),
        None => target.split('.').count(),
    }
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
                Diagnostic::error(Code::NameTaken, format!("`{name}` shadows a local, R-210"))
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
    /// one block, one shadowing an outer `let mut`, one shadowing a constant.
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
                return Some((format!("`{text}` is bound twice in one block, R-210"), bound.span));
            }
            let mutable = self.body.locals[bound.local as usize].mutable;
            mutable.then(|| (format!("`{text}` shadows an outer `let mut`, R-210"), bound.span))
        });
        if let Some((message, first)) = refused {
            let error = Diagnostic::error(Code::NameTaken, message)
                .with_primary(span, "bound again here")
                .with_secondary(first, "first bound here");
            self.body.diagnostics.push(error);
        } else if let Some(error) = scopes::shadow_error(self.db, self.scope, text, span) {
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
                    let message = format!("`let mut {text}` starts from an untyped value and states no type, R-210");
                    let error = Diagnostic::error(Code::TypeUnstated, message)
                        .with_primary(self.view.token_span(name), "of which type?")
                        .with_help(format!("state it, `let mut {text}: s32 = ...`"));
                    self.body.diagnostics.push(error);
                }
                self.expression_check(value, declared)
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
