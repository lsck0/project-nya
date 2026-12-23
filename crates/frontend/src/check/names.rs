//! Names, R-258, and what they give: the lookup in a file, the prelude and the scalars, a local's scope, a
//! declaration used as a value, and `let`. The item "constants, scopes and names" of P1a is this file's.

use std::ops::Range;
use std::sync::Arc;

use super::{BodyChecker, Db, Expression, Local, Place, SignatureKind, Statement, Type, file_broken, prelude};
use crate::database::{
    self as queries, BLOCK_NONE, Declaration, DeclarationKind, DeclarationTable, NameEntry, SourceFile, declaration_name, };
use crate::diagnostic::{Code, FileId, Span};
use crate::lang::Scalar;
use crate::syntax::{NodeIndex, NodeKind};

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
pub(super) struct Named {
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
}

/// What a name finds.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(super) enum Found {
    Declarations(Named),
    Scalar(Scalar),
    /// Nothing; `silent` when a file that did not read or parse could have declared it.
    Nothing {
        silent: bool,
    },
}

/// A name in a scope, R-258: the constants of the blocks around it, innermost first, the file's own declarations, then
/// the prelude's public ones, then the scalars.
pub(super) fn name_find(db: Db<'_>, scope: Scope, name: &str) -> Found {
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

/// Refuses a file whose scope declares a name twice, R-210, until the error naming both declarations lands, but for
/// `const _` and a function's overloads, which differ in their parameters or their result, R-186.
pub(crate) fn names_unique_check(db: Db<'_>, file: SourceFile) {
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
                harness::not_supported("P1a");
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

/// A public name of an imported file, `None` when the import names no file of the program.
pub(super) fn member_find(db: Db<'_>, target: Option<SourceFile>, name: &str) -> Found {
    let Some(target) = target else { return Found::Nothing { silent: true } };
    match Named::find(db, target, name, true) {
        Some(public) => Found::Declarations(public),
        None => Found::Nothing { silent: file_broken(db, target) },
    }
}

impl<'checker> BodyChecker<'checker> {
    /// Enters a block's scope, its constants visible from its first statement on, since order says nothing, R-198;
    /// returns the scope around it.
    pub(super) fn scope_enter(&mut self, block: NodeIndex) -> Scope {
        let around = self.scope;
        if let Some((declaration, summary)) = &self.constants
            && let Some(index) = summary.blocks.iter().position(|declaring| declaring.node == block)
        {
            self.scope.block = Some((*declaration, index as u32));
            // A constant shadowing a local of the body is R-210's error.
            let names = &summary.names;
            let shadows =
                names.entries.iter().zip(&summary.entry_blocks).any(|(entry, &holder)| {
                    holder == index as u32 && self.local_find(names.text_of(entry.name)).is_some()
                });
            if shadows {
                harness::not_supported("P1a");
            }
        }
        around
    }

    /// Binds `text` to a local in the block being checked, a parameter's in the function's own. What R-210 refuses is an
    /// error naming both bindings: a name bound twice in one block, one shadowing an outer `let mut`, one shadowing a
    /// constant.
    pub(super) fn name_bind(&mut self, text: &'checker str, local: u32) {
        let bound = self.names.iter().rposition(|(bound, _)| *bound == text);
        let refused = bound.is_some_and(|position| {
            position >= self.block_names || self.body.locals[self.names[position].1 as usize].mutable
        });
        if refused
            || self.scope.constants_find(self.db, text).is_some()
            || Named::find(self.db, self.scope.file, text, false).is_some()
        {
            harness::not_supported("P1a");
        }
        self.names.push((text, local));
    }

    /// `let name := value`, `let mut` when it may be written, R-047.
    pub(super) fn let_check(&mut self, statement: NodeIndex) -> Statement {
        for slot in [3, 4] {
            if self.view.slot(statement, slot).is_some() {
                harness::not_supported("P1a");
            }
        }
        let Some(name) = self.view.slot(statement, 0).filter(|&name| self.view.kind(name) == NodeKind::Identifier)
        else {
            harness::not_supported("P6")
        };
        let text = self.view.token_text(name);
        let mutable = self.view.follows_mut(name);
        let Some(value) = self.view.slot(statement, 2) else { harness::not_supported("P1a") };
        let declared = self.view.slot(statement, 1).map(|node| self.type_read(node));
        // The error of a `let mut` whose untyped value would make it an `s32` by default, R-210.
        if mutable && declared.is_none() && self.is_untyped(value) {
            harness::not_supported("P1a");
        }
        let checked = self.expression_check(value, declared);
        let local_type = declared.unwrap_or(self.type_of(checked));
        self.body.locals.push(Local { local_type, mutable, addressed: false });
        let local = (self.body.locals.len() - 1) as u32;
        self.name_bind(text, local);
        Statement::Let { local, value: checked }
    }

    pub(super) fn local_find(&self, name: &str) -> Option<u32> {
        self.names.iter().rev().find(|(local_name, _)| *local_name == name).map(|(_, local)| *local)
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
            SignatureKind::Float { .. } => harness::not_supported("P1a"),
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

    /// The file an object names when it is an import; `None` when it is a value.
    pub(super) fn scope_of(&self, object: NodeIndex) -> Option<Option<SourceFile>> {
        if self.view.kind(object) != NodeKind::Identifier {
            return None;
        }
        let name = self.view.token_text(object);
        if self.local_find(name).is_some() {
            return None;
        }
        let Found::Declarations(named) = name_find(self.db, self.scope, name) else { return None };
        match queries::declaration_signature(self.db, named.first()).kind {
            SignatureKind::Import(target) => Some(target),
            _ => None,
        }
    }

    /// The name after a member's `.`, which R-143 points at, and its span.
    pub(super) fn member_name(&self, node: NodeIndex) -> (&'checker str, Span) {
        let last = self.view.tree.last_token(node);
        let range = self.view.tree.tokens.range(last);
        let text = std::str::from_utf8(self.view.tree.tokens.text(last, self.view.source)).unwrap_or_default();
        (text, Span::new(FileId(0), range.start, range.end))
    }
}
