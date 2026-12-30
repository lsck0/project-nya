//! Tuples, R-213: a product without names, read `.0` and `.1` as a struct's fields are.
//!
//! - `tuple_check` checks the literal `(a, b)` into the row of a struct.
//! - `let_pattern_check` checks `let (a, b) := value;`, whose pattern `let_pattern` finds. It keeps the value in a
//!   local of its own, reads the pattern with `pattern_read` of `patterns.rs`, and `pattern_names_let` gives each name
//!   a `let` of its part.
//! - `tuple_conversion_phase` says which later phase a refused conversion between two tuples waits for, R-279.

use super::generics::{Members, members_of};
use super::names::Binding;
use super::patterns::Names;
use super::{BodyChecker, Expression, Pattern, Place, Statement, Type};
use crate::diagnostic::{Code, Diagnostic};
use crate::lang::Scalar;
use crate::syntax::{NodeIndex, NodeKind};

impl BodyChecker<'_> {
    /// `(a, b)`, each part of the type its place wants there, or without one of its own, R-061.
    pub(super) fn tuple_check(&mut self, node: NodeIndex, expected: Option<Type>) -> u32 {
        let nodes = self.view.children(node);
        let named = nodes.iter().copied().find(|&part| self.view.kind(part) == NodeKind::Named);
        if nodes.len() < 2 || named.is_some() {
            return self.tuple_error(node, &nodes, named);
        }
        let wanted =
            expected.and_then(|expected| expected.as_tuple(self.db)).filter(|parts| parts.len() == nodes.len());
        let mut pairs = Vec::with_capacity(2 * nodes.len());
        let mut parts = Vec::with_capacity(nodes.len());
        for (index, &part) in nodes.iter().enumerate() {
            let wanted = wanted.as_ref().map(|wanted| wanted[index]);
            let checked = self.expression_check(part, wanted);
            pairs.extend([index as u32, checked]);
            parts.push(wanted.unwrap_or(self.type_of(checked)));
        }
        if parts.contains(&Type::ERROR) {
            return self.error_expression();
        }
        let written = Type::tuple(self.db, &parts);
        self.struct_push(pairs, written)
    }

    fn tuple_error(&mut self, node: NodeIndex, parts: &[NodeIndex], named: Option<NodeIndex>) -> u32 {
        let error = if let Some(named) = named {
            let message = "a tuple's parts have no names; a value with names is a `.{ ... }`";
            Diagnostic::error(Code::UnexpectedToken, message).with_primary(self.view.span(named), "a named part")
        } else if parts.is_empty() {
            Diagnostic::error(Code::KindWrong, "`()` is no value")
                .with_primary(self.view.span(node), "no value")
                .with_help("the value of `void` is `.{}`")
        } else {
            Diagnostic::error(Code::KindWrong, "a tuple has two parts or more")
                .with_primary(self.view.span(node), "of one part")
        };
        self.body.diagnostics.push(error);
        for &part in parts {
            if self.view.kind(part) != NodeKind::Named {
                self.expression_check(part, Some(Type::ERROR));
            }
        }
        self.error_expression()
    }

    /// Whether a value is a tuple with a part that is untyped or such a tuple itself, which would give a `let mut` a
    /// type no one wrote, R-210.
    pub(super) fn is_tuple_with_untyped_part(&self, node: NodeIndex) -> bool {
        let tuple = self.unwrapped(node);
        self.view.kind(tuple) == NodeKind::Tuple
            && self
                .view
                .children(tuple)
                .into_iter()
                .any(|part| self.is_untyped(part) || self.is_tuple_with_untyped_part(part))
    }

    /// The error of a `let mut` from such a tuple that states no type; `target` is its name or its pattern.
    pub(super) fn untyped_tuple_error(&mut self, target: NodeIndex) {
        let text = self.view.text(target);
        let message = format!("`let mut {text}` starts from an untyped value and states no type");
        let error = Diagnostic::error(Code::TypeUnstated, message)
            .with_primary(self.view.span(target), "of which type?")
            .with_help(format!("state it, `let mut {text}: (A, B) = ...`"));
        self.body.diagnostics.push(error);
    }

    /// The phase that brings the conversions of parts, R-279, where a tuple would convert to `to` but for them.
    pub(super) fn tuple_conversion_phase(&self, from: Type, to: Type) -> Option<&'static str> {
        let (from, to) = (from.as_tuple(self.db)?, to.as_tuple(self.db)?);
        if from.len() != to.len() {
            return None;
        }
        let mut first_phase = None;
        for (from, to) in from.into_iter().zip(to) {
            if !from.converts_to(self.db, to) {
                let phase = self.part_conversion_phase(from, to)?;
                first_phase = first_phase.or(Some(phase));
            }
        }
        first_phase
    }

    fn part_conversion_phase(&self, from: Type, to: Type) -> Option<&'static str> {
        if let Members::Variants(variants) = members_of(self.db, to)
            && variants.iter().any(|variant| variant.implicit && variant.payload == Some(from))
        {
            return Some("P6");
        }
        let is_boolean = |written: Type| written.as_scalar().is_some_and(Scalar::is_boolean);
        if is_boolean(from) && is_boolean(to) {
            return Some("P2");
        }
        self.tuple_conversion_phase(from, to)
    }

    /// The pattern a statement binds, where it is a `let` over one alone; `let_check` has every other `let`.
    pub(super) fn let_pattern(&self, statement: NodeIndex) -> Option<NodeIndex> {
        if self.view.kind(statement) != NodeKind::Declaration || self.view.is_constant(statement) {
            return None;
        }
        let has_more = [3, 4].into_iter().any(|slot| self.view.slot(statement, slot).is_some());
        self.view.slot(statement, 0).filter(|&name| !has_more && self.view.kind(name) != NodeKind::Identifier)
    }

    /// `let (a, b) := value;`, R-212: the value held once in a local of its own and each name a local with its part;
    /// `let mut` makes every name mutable. The pattern takes every value, since nothing stands for one it refuses.
    pub(super) fn let_pattern_check(&mut self, statement: NodeIndex, pattern: NodeIndex) -> Vec<Statement> {
        let declared = self.view.slot(statement, 1).map(|node| self.type_read(node));
        let checked = self.let_value_check(statement, pattern, declared);
        let held = declared.unwrap_or(self.type_of(checked));
        let mutable = self.view.follows_mut(pattern);
        let whole = self.local_push(held, false);
        let place = self.place_push(Place::Local(whole), held);
        let mut statements = vec![Statement::Let { local: whole, value: checked }];
        let start = self.body.patterns.len();
        let extra = self.rows_extra;
        let mut names = Names::default();
        if let Some(row) = self.pattern_read(pattern, held, None, &mut names) {
            let index = self.pattern_push(row, held);
            if self.pattern_takes_all(index, held) {
                self.pattern_names_let(row, place, &mut statements);
            } else {
                let help = "a `let` that may fail takes an `else` which leaves the block, \
                            `let ... := value else { return; };`";
                let error = Diagnostic::error(Code::PatternInvalid, "this pattern does not match every value")
                    .with_primary(self.view.span(pattern), "may not match")
                    .with_help(help);
                self.body.diagnostics.push(error);
            }
        }
        // The rows were read for their names alone.
        self.body.patterns.truncate(start);
        self.body.pattern_types.truncate(start);
        self.rows_extra = extra;
        self.rows_extra.statements += statements.len() as isize - 1;
        for (name, local) in names.bound() {
            self.body.locals[local as usize].mutable = mutable;
            self.name_bind(name, Binding::Local(local));
        }
        statements
    }

    /// The `let` of each name a pattern that takes every value binds, from the place it matches.
    fn pattern_names_let(&mut self, pattern: Pattern, place: u32, statements: &mut Vec<Statement>) {
        match pattern {
            Pattern::Bind(local) => {
                let value = self.push(Expression::Read(place), self.body.place_types[place as usize]);
                statements.push(Statement::Let { local, value });
            }
            Pattern::Point(local) => {
                let value = self.push(Expression::Address(place), self.body.locals[local as usize].local_type);
                statements.push(Statement::Let { local, value });
            }
            Pattern::Parts(parts) => {
                for (index, row) in self.body.list(parts).to_vec().into_iter().enumerate() {
                    let written = self.body.pattern_types[row as usize];
                    let part = self.place_push(Place::Field { place, index: index as u32 }, written);
                    self.pattern_names_let(self.body.patterns[row as usize], part, statements);
                }
            }
            Pattern::Pointee(row) => {
                let pointee = self.place_through(place);
                self.pattern_names_let(self.body.patterns[row as usize], pointee, statements);
            }
            Pattern::Whole { name, pattern } => {
                self.pattern_names_let(self.body.patterns[name as usize], place, statements);
                self.pattern_names_let(self.body.patterns[pattern as usize], place, statements);
            }
            // The one variant of its union.
            Pattern::Variant { payload: Some(_), .. } => harness::not_supported("P6"),
            Pattern::Any | Pattern::Variant { payload: None, .. } => {}
            Pattern::Integer(_) | Pattern::Boolean(_) => panic!("a constant takes one value alone"),
        }
    }
}
