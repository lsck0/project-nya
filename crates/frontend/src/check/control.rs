//! Blocks and the statements that leave them, R-050, R-060, R-061, R-284: `loop`, `break`, `continue`, labels and blocks
//! used as values. The item "control flow" of P1a is this file's and `patterns.rs`'s, which holds `switch`.

use super::{Block, BodyChecker, CheckedBody, Expression, Guard, Place, Statement, Target, Type, View, prelude_broken};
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
            let message = "a function's body returns only through `return`, so it ends in no value".to_owned();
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

    /// The node inside any parentheses around it.
    pub(super) fn unwrapped(&self, mut node: NodeIndex) -> NodeIndex {
        while self.view.kind(node) == NodeKind::Paren
            && let Some(inner) = self.view.slot(node, 0)
        {
            node = inner;
        }
        node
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
                Wanted::Nothing if reported => None,
                Wanted::Nothing => self.void().or_else(|| self.item_missing(node, "void")),
                Wanted::Value(expected) => expected.or(found.map(|(found, _)| found)),
            },
            _ => {
                self.path_ended = true;
                self.noreturn().or_else(|| self.item_missing(node, "noreturn"))
            }
        };
        self.push_at(row, joined.unwrap_or(Type::ERROR), self.view.start(node))
    }

    /// The error of a block, a `loop` or a `switch` whose type the prelude does not mark, which gives it none. A result
    /// that is an error was reported at the signature, for a missing `void` too.
    fn item_missing(&mut self, node: NodeIndex, item: &str) -> Option<Type> {
        if !prelude_broken(self.db) && !self.result.is_error() {
            let message = format!("a block is a `{item}`, and `std/core.nl` marks no `@lang(.{item})`");
            self.error(Code::LanguageItemInvalid, message, self.view.token_span(node), "a block");
        }
        None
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
                let message = format!("expected `{found}`, found `{given}`: each branch gives one type");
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
        let mut statements: Vec<Statement> = Vec::with_capacity(nodes.len());
        let mut last = None;
        for node in nodes {
            if let Some(statement) = self.statement_check(node) {
                statements.push(statement);
                last = Some((node, statement));
            }
        }
        // A call says itself whether it may have been of a function that never returns, by `path_ended`.
        let reported = matches!(last, Some((node, Statement::Expression(expression)))
            if value_node.is_none() && self.type_of(expression).is_error() && !self.is_call_statement(node));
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

    /// Whether a statement is a call alone, in parentheses or not.
    fn is_call_statement(&self, statement: NodeIndex) -> bool {
        let mut expression = self.view.slot(statement, 0);
        while let Some(paren) = expression.filter(|&node| self.view.kind(node) == NodeKind::Paren) {
            expression = self.view.slot(paren, 0);
        }
        expression.is_some_and(|node| self.view.kind(node) == NodeKind::Call)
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
                // A block or `switch` gives the place's type to each value in it, R-061.
                if self.is_literal(bound) || self.is_control(self.unwrapped(bound)) {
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
                let message = "a `loop` takes `limit iterations N` or `limit none`".to_owned();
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
            NodeKind::Defer => harness::not_supported("P3"),
            _ if self.view.is_constant(statement) => {
                self.constant_locals_check(statement);
                None
            }
            NodeKind::Declaration => Some(self.let_check(statement)),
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
                let message = "`continue` repeats a loop, and this label is a block's".to_owned();
                let span = self.view.token_span(self.view.slot(statement, 0).unwrap_or(statement));
                self.error(Code::JumpInvalid, message, span, "a block");
                return None;
            }
            return Some(Statement::Continue { target: target.target });
        }
        if let Some(value) = value {
            if target.is_loop {
                let message = "a `break` hands a value only to a labelled block, `block:name { ... }`".to_owned();
                self.error(Code::JumpInvalid, message, self.view.token_span(value), "a loop has no value");
                self.expression_check(value, None);
                // The value the loop lacks is this error, so the loop's place does not miss it too, R-380.
                self.joins[target.join].reached = true;
                self.joins[target.join].reported = true;
                return None;
            }
            // The value may end the path below its top, `break a id(exit(1))`, and then nothing arrives.
            self.path_ended = false;
            let checked = self.join_value(target.join, value);
            self.joins[target.join].reached |= !self.path_ended;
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

// The checker's own check.

/// How many rows a clean body has of what each node of its syntax gives one of.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
struct RowCount {
    blocks: usize,
    /// The statements that run, a block's value among them.
    statements: usize,
    arms: usize,
    patterns: usize,
    guards: usize,
    targets: usize,
}

impl BodyChecker<'_> {
    /// Panics when a body without a diagnostic lacks a row: a row, an arm or an expression is dropped only for a
    /// diagnostic, so what the syntax holds and what the rows hold agree, and each expression is the operand of one row.
    pub(super) fn rows_complete_assert(&self, block: NodeIndex) {
        let body = &self.body;
        let held = RowCount {
            blocks: body.blocks.len(),
            statements: body.statements.len() + body.blocks.iter().filter(|block| block.value.is_some()).count(),
            arms: body.arms.len(),
            patterns: body.patterns.len(),
            guards: body.guards.len(),
            targets: body.targets.len(),
        };
        assert_eq!(held, self.view.rows_written(block), "the rows of `{}`", self.view.text(block));
        let mut uses = body.expression_uses();
        for &expression in &self.unreached {
            uses[expression as usize] += 1;
        }
        for (index, (&uses, expression)) in uses.iter().zip(&body.expressions).enumerate() {
            assert_eq!(uses, 1, "the uses of expression {index}, {expression:?}, of `{}`", self.view.text(block));
        }
    }
}

impl CheckedBody {
    /// How many rows each expression is the operand of. One read as a place, `x` in `x = 1` or `&x`, is used by the
    /// place's other rows and counts as used once.
    fn expression_uses(&self) -> Vec<u32> {
        let mut uses = vec![0u32; self.expressions.len()];
        let mut place_uses = vec![0u32; self.places.len()];
        let mut used = |expression: u32| uses[expression as usize] += 1;
        for &expression in &self.expressions {
            match expression {
                Expression::Error
                | Expression::Integer(_)
                | Expression::Float(_)
                | Expression::Boolean(_)
                | Expression::Text { .. }
                | Expression::Function(_)
                | Expression::Loop { .. }
                | Expression::Block { .. } => {}
                Expression::Read(place) | Expression::Address(place) => place_uses[place as usize] += 1,
                Expression::Struct { fields } => {
                    self.list(fields).iter().skip(1).step_by(2).for_each(|&value| used(value))
                }
                Expression::Variant { payload, .. } => payload.into_iter().for_each(&mut used),
                Expression::Call { arguments, .. } | Expression::Intrinsic { arguments, .. } => {
                    self.list(arguments).iter().for_each(|&argument| used(argument));
                }
                Expression::CallValue { callee, arguments } => {
                    used(callee);
                    self.list(arguments).iter().for_each(|&argument| used(argument));
                }
                Expression::Element { place, index } => {
                    place_uses[place as usize] += 1;
                    used(index);
                }
                Expression::Switch { scrutinee, .. } => used(scrutinee),
            }
        }
        for &place in &self.places {
            match place {
                Place::Pointee(expression) | Place::Value(expression) => used(expression),
                Place::Field { place, .. } => place_uses[place as usize] += 1,
                Place::Local(_) | Place::Constant(_) => {}
            }
        }
        for &statement in &self.statements {
            match statement {
                Statement::Let { value, .. } | Statement::Expression(value) => used(value),
                Statement::Assign { place, value } => {
                    place_uses[place as usize] += 1;
                    used(value);
                }
                Statement::Return(value) | Statement::Break { value, .. } => value.into_iter().for_each(&mut used),
                Statement::Continue { .. } => {}
            }
        }
        self.blocks.iter().filter_map(|block| block.value).for_each(&mut used);
        for &guard in &self.guards {
            match guard {
                Guard::Condition(value) | Guard::Let { value, .. } => used(value),
            }
        }
        for &target in &self.targets {
            if let Target::Loop { limit: Some(limit) } = target {
                used(limit);
            }
        }
        for (uses, &expression) in uses.iter_mut().zip(&self.expressions) {
            if let Expression::Read(place) = expression
                && place_uses[place as usize] > 1
            {
                *uses = (*uses).max(1);
            }
        }
        uses
    }
}

impl View<'_> {
    /// The rows a block's syntax asks for: a constant in it is a declaration of its own.
    fn rows_written(&self, block: NodeIndex) -> RowCount {
        let mut count = RowCount::default();
        let mut stack = vec![block];
        while let Some(node) = stack.pop() {
            let mut children = self.children(node);
            match self.kind(node) {
                NodeKind::Block => {
                    children.retain(|&statement| !self.is_constant(statement));
                    count.blocks += 1;
                    count.statements += children.len();
                }
                NodeKind::Loop | NodeKind::LabeledBlock => count.targets += 1,
                NodeKind::Case => {
                    count.arms += 1;
                    count.patterns += children.len() - 1;
                }
                NodeKind::Guard => {
                    count.patterns -= 1;
                    count.guards += children.len();
                }
                _ => {}
            }
            stack.extend(children);
        }
        count
    }

    /// Whether a statement declares a constant, which its own queries check and nothing runs where it stands.
    fn is_constant(&self, statement: NodeIndex) -> bool {
        let item = match self.kind(statement) {
            NodeKind::Annotated => self.slot(statement, 1),
            _ => Some(statement),
        };
        item.is_some_and(|item| self.kind(item) == NodeKind::Declaration && self.token_text(item) != "let")
    }
}
