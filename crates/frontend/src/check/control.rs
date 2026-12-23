//! Blocks and the statements that leave them, R-050, R-060, R-061, R-284: `loop`, `break`, `continue`, labels and blocks
//! used as values. The item "control flow" of P1a is this file's and `patterns.rs`'s, which holds `switch`.

use super::{Block, BodyChecker, Expression, Statement, Target, Type};
use crate::diagnostic::{Code, Diagnostic, Span};
use crate::lang::Scalar;
use crate::syntax::{NodeIndex, NodeKind, TokenKind};

/// What a place takes of a block, a `switch` or a `loop` that stands in it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Wanted {
    /// Nothing: it is a statement, and a value it ends in is dropped.
    Nothing,
    /// Its value, of a type when the place has one, R-061.
    Value(Option<Type>),
}

/// Where the paths out of a block, a `switch` or a `loop` meet: whether any does, and without a type of the place, the
/// one the first value gave and where, which every other value has too, since nothing but R-031's operands joins.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Join {
    wanted: Wanted,
    found: Option<(Type, Span)>,
    reached: bool,
    /// Whether a block that reaches it ends in an expression a diagnostic reported, which may be the one that never
    /// returns or gives the value, so its end is not judged, R-380.
    reported: bool,
}

/// A loop or labelled block around the statement being checked, which a `break` in it leaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct OpenTarget<'checker> {
    /// Its index in `CheckedBody::targets`.
    target: u32,
    label: Option<&'checker str>,
    is_loop: bool,
    /// Its join's index in `BodyChecker::joins`.
    join: usize,
}

/// The names of the blocks around one being checked, for `scope_close`.
pub(super) struct OpenScope {
    names: usize,
    outer: usize,
}

impl<'checker> BodyChecker<'checker> {
    /// The function's block, the last of the body's, which ends in `return` or an expression of `noreturn` unless the
    /// function returns `void`, and never in a value, R-050.
    pub(super) fn function_block_check(&mut self, block: NodeIndex) {
        let join = self.join_open(Wanted::Nothing);
        // The parameters are names of the function's own block, R-210.
        self.block_statements(block, join);
        let reaches_end = self.joins.pop().is_some_and(|join| join.reached && !join.reported);
        if let Some(value) = self.block_value(block).filter(|&value| !self.view.tree.ends_in_block(value)) {
            let message = "a function's body returns only through `return`, so it ends in no value, R-050".to_owned();
            self.error(Code::BlockValueInvalid, message, self.view.span(value), "a value");
        } else if reaches_end && Some(self.result) != self.void() && !self.result.is_error() {
            let message =
                format!("this function returns `{}` and its body ends without `return`", self.name(self.result));
            let span = self.view.last_token_span(block);
            self.error(Code::ReturnInvalid, message, span, "ends without returning");
        }
    }

    /// A block, labelled block, `loop` or `switch`, by what its place takes of it.
    pub(super) fn control_check(&mut self, node: NodeIndex, wanted: Wanted) -> u32 {
        match self.view.kind(node) {
            NodeKind::Block => {
                let join = self.join_open(wanted);
                let block = self.block_check(node, join);
                self.join_close(Expression::Block { block, target: None }, node)
            }
            NodeKind::LabeledBlock => self.labeled_block_check(node, wanted),
            NodeKind::Loop => self.loop_check(node),
            _ => self.switch_check(node, wanted),
        }
    }

    pub(super) fn is_control(&self, node: NodeIndex) -> bool {
        matches!(self.view.kind(node), NodeKind::Block | NodeKind::LabeledBlock | NodeKind::Loop | NodeKind::Switch)
    }

    // Joins.

    pub(super) fn join_open(&mut self, wanted: Wanted) -> usize {
        self.joins.push(Join { wanted, found: None, reached: false, reported: false });
        self.joins.len() - 1
    }

    /// Closes the join opened last and gives the expression whose paths met there its type: `noreturn` when none did.
    pub(super) fn join_close(&mut self, row: Expression, node: NodeIndex) -> u32 {
        let join = self.joins.pop();
        let joined = match join {
            Some(Join { reached: true, wanted, found, reported }) => match wanted {
                Wanted::Nothing => self.void().filter(|_| !reported),
                Wanted::Value(expected) => expected.or(found.map(|(found, _)| found)),
            },
            _ => {
                self.path_ended = true;
                self.noreturn()
            }
        };
        self.push_at(row, joined.unwrap_or(Type::ERROR), self.view.start(node))
    }

    /// Checks a value handed to a join, which its type then agrees with the join's others.
    fn join_value(&mut self, join: usize, node: NodeIndex) -> u32 {
        let expected = match self.joins[join].wanted {
            Wanted::Nothing => None,
            Wanted::Value(expected) => expected,
        };
        let value = self.expression_check(node, expected);
        let given = self.type_of(value);
        if self.joins[join].wanted == Wanted::Value(None) && !given.is_never(self.db) {
            self.join_type(join, given, self.view.span(node));
        }
        value
    }

    /// A value of type `given`, at `span`, reaches a join whose place states no type.
    fn join_type(&mut self, join: usize, given: Type, span: Span) {
        if given.is_error() {
            return;
        }
        match self.joins[join].found {
            None => self.joins[join].found = Some((given, span)),
            Some((found, _)) if found == given => {}
            Some((found, first)) => {
                let (found, given) = (self.name(found), self.name(given));
                let message = format!("expected `{found}`, found `{given}`: each branch gives one type, R-061");
                let error = Diagnostic::error(Code::TypeMismatch, message)
                    .with_primary(span, "of another type")
                    .with_secondary(first, format!("the first branch gives `{found}`"));
                self.body.diagnostics.push(error);
            }
        }
    }

    // Blocks.

    /// Opens a block's names, R-210.
    pub(super) fn scope_open(&mut self) -> OpenScope {
        let names = self.names.len();
        OpenScope { names, outer: std::mem::replace(&mut self.block_names, names) }
    }

    pub(super) fn scope_close(&mut self, scope: OpenScope) {
        self.names.truncate(scope.names);
        self.block_names = scope.outer;
    }

    /// Checks a block in a scope of its own, its end a path into `join`, and gives its index.
    fn block_check(&mut self, block: NodeIndex, join: usize) -> u32 {
        let scope = self.scope_open();
        let checked = self.block_statements(block, join);
        self.scope_close(scope);
        checked
    }

    /// The expression a block ends in without a `;`, its value when it is used as one, R-061: any but an assignment.
    fn block_value(&self, block: NodeIndex) -> Option<NodeIndex> {
        let tree = self.view.tree;
        let last = tree.child_last(block).filter(|&last| self.view.kind(last) == NodeKind::ExpressionStatement)?;
        let ended = tree.tokens.kind(tree.last_token(last)) == TokenKind::Semicolon;
        self.view.slot(last, 0).filter(|&value| !ended && !tree.children(value).any(|child| self.assigns(child)))
    }

    /// `block_check` in the scope that is open. The statements are gathered apart, so those of a block inside them lie
    /// before them and each block's are one range. Control reaches the block's end, and `join` from it, unless a
    /// statement leaves the block or an expression of `noreturn` ends the path, R-060.
    pub(super) fn block_statements(&mut self, block: NodeIndex, join: usize) -> u32 {
        let around = self.scope_enter(block);
        let ended_before = std::mem::replace(&mut self.path_ended, false);
        let mut nodes = self.view.children(block);
        let wanted = self.joins[join].wanted;
        let value_node = self.block_value(block).filter(|_| wanted != Wanted::Nothing);
        if value_node.is_some() {
            nodes.pop();
        }
        let statements: Vec<Statement> =
            nodes.into_iter().filter_map(|statement| self.statement_check(statement)).collect();
        let reported = matches!(statements.last(),
            Some(&Statement::Expression(last)) if value_node.is_none() && self.type_of(last).is_error());
        let value = value_node.map(|value| self.join_value(join, value));
        if let Wanted::Value(expected) = wanted
            && value.is_none()
            && !self.path_ended
            && !reported
            && (expected.is_none() || expected != self.void() && expected != Some(Type::ERROR))
        {
            let message = match expected {
                Some(expected) => format!("this block is used as a `{}` and ends without a value", self.name(expected)),
                None => "this block is used as a value and ends without one".to_owned(),
            };
            let span = self.view.last_token_span(block);
            self.error(Code::BlockValueInvalid, message, span, "an expression without `;` goes before this");
        }
        let ended = std::mem::replace(&mut self.path_ended, ended_before);
        self.joins[join].reached |= !ended;
        self.joins[join].reported |= reported && !ended;
        self.scope = around;
        let start = self.body.statements.len() as u32;
        self.body.statements.extend(statements);
        self.body.blocks.push(Block { statements: [start, self.body.statements.len() as u32], value });
        (self.body.blocks.len() - 1) as u32
    }

    /// `block_statements` of a block no path enters, whose end is then none into `join`.
    pub(super) fn block_apart(&mut self, block: NodeIndex, join: usize) -> u32 {
        let before = self.joins[join];
        let checked = self.block_statements(block, join);
        self.joins[join].reached = before.reached;
        self.joins[join].reported = before.reported;
        checked
    }

    fn labeled_block_check(&mut self, node: NodeIndex, wanted: Wanted) -> u32 {
        let (label, Some(block)) = (self.view.slot(node, 0), self.view.slot(node, 1)) else {
            return self.error_expression();
        };
        let join = self.join_open(wanted);
        let target = self.target_open(Target::Block, label, join);
        let block = self.block_check(block, join);
        self.open_targets.pop();
        self.join_close(Expression::Block { block, target: Some(target) }, node)
    }

    /// A `loop`, `void` when a `break` leaves it and `noreturn` when none does, R-284: only a `break` reaches its join.
    fn loop_check(&mut self, node: NodeIndex) -> u32 {
        let (label, Some(block)) = (self.view.slot(node, 0), self.view.slot(node, 2)) else {
            return self.error_expression();
        };
        let limit = self.view.slot(node, 1).and_then(|limit| self.loop_limit_check(limit));
        let join = self.join_open(Wanted::Nothing);
        let target = self.target_open(Target::Loop { limit }, label, join);
        let repeated = self.join_open(Wanted::Nothing);
        let block = self.block_check(block, repeated);
        self.joins.pop();
        self.open_targets.pop();
        self.join_close(Expression::Loop { block, target }, node)
    }

    /// The bound of a loop's `limit iterations N`, `None` for `limit none`, R-067. Its place is a `u64`, as an index's
    /// is, so a narrower unsigned count widens into it, R-031.
    fn loop_limit_check(&mut self, limit: NodeIndex) -> Option<u32> {
        let entries = self.view.children(limit);
        let word = entries.first().map_or("", |&entry| self.view.token_text(entry));
        match (word, entries.as_slice()) {
            ("none", [_]) => None,
            ("iterations", &[_, bound]) => {
                let count = Type::scalar(Scalar::U64);
                if self.is_literal(bound) {
                    return Some(self.expression_check(bound, Some(count)));
                }
                let checked = self.expression_check(bound, None);
                if self.type_of(checked).widens_to(count) {
                    self.body.converted[checked as usize] = count;
                } else {
                    self.coerce(checked, bound, count);
                }
                Some(checked)
            }
            _ => {
                let message = "a `loop` takes `limit iterations N` or `limit none`, R-067".to_owned();
                let at = entries.first().copied().unwrap_or(limit);
                self.error(Code::LimitInvalid, message, self.view.token_span(at), "no limit of a loop");
                None
            }
        }
    }

    fn target_open(&mut self, target: Target, label: Option<NodeIndex>, join: usize) -> u32 {
        self.body.targets.push(target);
        let index = (self.body.targets.len() - 1) as u32;
        let label = label.map(|label| self.view.token_text(label));
        let is_loop = matches!(target, Target::Loop { .. });
        self.open_targets.push(OpenTarget { target: index, label, is_loop, join });
        index
    }

    // Statements.

    fn statement_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        match self.view.kind(statement) {
            NodeKind::ExpressionStatement => {
                let expression = self.view.slot(statement, 0)?;
                if self.is_control(expression) {
                    return Some(Statement::Expression(self.control_check(expression, Wanted::Nothing)));
                }
                if let Some(assignment) = self.assignment_check(expression) {
                    return Some(assignment);
                }
                Some(Statement::Expression(self.expression_check(expression, None)))
            }
            NodeKind::Return => {
                let value = self.return_check(statement);
                self.path_ended = true;
                Some(Statement::Return(value))
            }
            NodeKind::Break | NodeKind::Continue => {
                let jump = self.jump_check(statement);
                self.path_ended = true;
                jump
            }
            NodeKind::Declaration if self.view.token_text(statement) == "let" => Some(self.let_check(statement)),
            NodeKind::Defer => harness::not_supported("P3"),
            // A constant is a declaration of its own, which its queries check, and runs nothing where it stands.
            NodeKind::Declaration => {
                self.constant_locals_check(statement);
                None
            }
            NodeKind::Annotated
                if self.view.slot(statement, 1).is_some_and(|item| {
                    self.view.kind(item) == NodeKind::Declaration && self.view.token_text(item) != "let"
                }) =>
            {
                if let Some(item) = self.view.slot(statement, 1) {
                    self.constant_locals_check(item);
                }
                None
            }
            _ => harness::not_supported("P1a"),
        }
    }

    /// The loop or labelled block a `break` or `continue` acts on, R-284: the innermost loop, or the innermost target of
    /// its label.
    fn jump_target(&mut self, statement: NodeIndex) -> Option<OpenTarget<'checker>> {
        let word = self.view.token_text(statement);
        let Some(label) = self.view.slot(statement, 0) else {
            let innermost = self.open_targets.iter().rev().find(|target| target.is_loop).copied();
            if innermost.is_none() {
                let message = format!("a `{word}` without a label acts on a loop, and none is around it");
                self.error(Code::JumpInvalid, message, self.view.token_span(statement), "in no loop");
            }
            return innermost;
        };
        let name = self.view.token_text(label);
        let named = self.open_targets.iter().rev().find(|target| target.label == Some(name)).copied();
        if named.is_none() {
            let message = format!("no loop or block around this `{word}` has the label `{name}`");
            self.error(Code::JumpInvalid, message, self.view.token_span(label), "no such label");
        }
        named
    }

    /// `break`, `break name`, `break name value` and `continue`, R-284.
    fn jump_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        let target = self.jump_target(statement);
        let value = self.view.slot(statement, 1);
        let Some(target) = target else {
            value.map(|value| self.expression_check(value, None));
            return None;
        };
        if self.view.kind(statement) == NodeKind::Continue {
            if !target.is_loop {
                let message = "`continue` repeats a loop, and this label is a block's, R-284".to_owned();
                let span = self.view.token_span(self.view.slot(statement, 0).unwrap_or(statement));
                self.error(Code::JumpInvalid, message, span, "a block");
                return None;
            }
            return Some(Statement::Continue { target: target.target });
        }
        if let Some(value) = value {
            if target.is_loop {
                let message =
                    "a `break` hands a value only to a labelled block, `block:name { ... }`, R-284".to_owned();
                self.error(Code::JumpInvalid, message, self.view.token_span(value), "a loop has no value");
                self.expression_check(value, None);
                self.joins[target.join].reached = true;
                return None;
            }
            let checked = self.join_value(target.join, value);
            self.joins[target.join].reached |= !self.type_of(checked).is_never(self.db);
            return Some(Statement::Break { target: target.target, value: Some(checked) });
        }
        self.joins[target.join].reached = true;
        // A block a bare `break` leaves has the value `void`.
        if let (Wanted::Value(expected), Some(void)) = (self.joins[target.join].wanted, self.void()) {
            let span = self.view.token_span(statement);
            match expected {
                None => self.join_type(target.join, void, span),
                Some(expected) if expected == void || expected.is_error() => {}
                Some(expected) => {
                    let message = format!("expected `{}`, found `void`", self.name(expected));
                    self.error(Code::TypeMismatch, message, span, "leaves the block without a value");
                }
            }
        }
        Some(Statement::Break { target: target.target, value: None })
    }

    /// The value of a `return`, which one of a `void` function does not take.
    fn return_check(&mut self, statement: NodeIndex) -> Option<u32> {
        let void = self.void();
        match self.view.slot(statement, 0) {
            Some(value) if Some(self.result) == void => {
                let message = "this function returns `void`, so its `return` takes no value".to_owned();
                let span = self.view.token_span(value);
                self.error(Code::ReturnInvalid, message, span, "a value");
                None
            }
            Some(value) => Some(self.expression_check(value, Some(self.result))),
            None if Some(self.result) != void && !self.result.is_error() => {
                let message =
                    format!("this function returns `{}`, so its `return` takes a value", self.name(self.result));
                let span = self.view.token_span(statement);
                self.error(Code::ReturnInvalid, message, span, "no value");
                None
            }
            None => None,
        }
    }
}
