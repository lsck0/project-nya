//! Blocks and the statements that leave them, R-050, R-060, R-061, R-284: `loop`, `break`, `continue`, labels and blocks
//! used as values. The item "control flow" of P1a is this file's and `patterns.rs`'s, which holds `switch`.

use super::calls::Receiver;
use super::open_values::{BranchFound, JoinedValues, OpenBranches};
use super::uses::row_count;
use super::{
    Block, BodyChecker, CheckedBody, DeferWhen, Expression, Failure, Guard, Place, Statement, Target, Type, View,
    prelude_broken,
};
use crate::database::{self as queries, DeclarationSyntax};
use crate::diagnostic::{Applicability, Code, Diagnostic, FileId, Span};
use crate::expand::{LeavingBehind, LeavingBlock};
use crate::lang::Scalar;
use crate::syntax::{NodeIndex, NodeKind, TokenKind};

/// What a place takes of a block, a `switch` or a `loop` that stands in it. As the value of a `Branch` around it, its
/// type may be said by the other values of that one.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Wanted {
    /// Nothing: it is a statement, and a value it ends in is dropped.
    Nothing,
    /// Its value, of a type when the place has one, R-061.
    Value(Option<Type>),
    Branch,
}

impl Wanted {
    /// The type that it says for a value.
    fn told(self) -> Option<Type> {
        if let Self::Value(expected) = self { expected } else { None }
    }

    /// Whether it takes a value and says no type for it.
    fn is_untold(self) -> bool {
        self != Self::Nothing && self.told().is_none()
    }
}

/// Where the paths out of a block, a `switch` or a `loop` meet: whether any does, and without a type of the place, the
/// one the first value gave and where, which every other value has too, since nothing but R-031's operands joins. A value
/// that sees no more names than the `name_count` in scope where the join opened is the same past its block. `found_number`
/// is the `RangeVariables::event_number` of `found`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Join {
    wanted: Wanted,
    found: Option<BranchFound>,
    found_number: u32,
    reached: bool,
    /// Whether a block that reaches it ends in an expression a diagnostic reported, which may be the one that never
    /// returns or gives the value, so its end is not judged, R-380.
    reported: bool,
    /// Whether a path to it ended at a call a diagnostic refused, which only may have been one of `noreturn`: when no
    /// path reaches the join, it has the error's type, R-380.
    refused: bool,
    pub(super) name_count: u32,
}

/// A loop or labelled block around the statement being checked, which a `break` in it leaves.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct OpenTarget {
    node: NodeIndex,
    /// Its index in `CheckedBody::targets`.
    target: u32,
    /// Its join's index in `BodyChecker::joins`.
    join: usize,
}

/// The names of the blocks around one being checked, for `scope_close`.
pub(super) struct OpenScope {
    names: usize,
    outer: usize,
}

/// Where the last statement of the function in `copy` stands as the user wrote it: in core forms a template may have
/// written its ends or moved an operand to them.
fn last_statement_written(copy: &DeclarationSyntax) -> Span {
    let view = View::new(copy);
    let literal = view.declaration().and_then(|node| view.slot(node, 2));
    let block = literal.and_then(|literal| view.slot(literal, 5));
    let last = block.and_then(|block| view.tree.child_last(block));
    view.span(last.expect("the copy's function ends in a value, so it has a last statement"))
}

impl BodyChecker<'_> {
    /// The function's block, the last of the body's, which ends in `return` or an expression of `noreturn` unless the
    /// function returns `void`, and never in a value, R-050. `copy` is what the core forms were made of.
    pub(super) fn function_block_check(&mut self, block: NodeIndex, copy: &DeclarationSyntax) {
        self.function_block = Some(block);
        let join = self.join_open(Wanted::Nothing);
        // The parameters are names of the function's own block, R-210.
        let own = self.block_statements(block, join);
        let end = self.joins.pop().filter(|join| join.reached);
        let reaches_end = end.is_some_and(|join| !join.reported);
        if self.block_value(block).is_some_and(|value| !self.view.tree.ends_in_block(value)) {
            self.last_value_report(own, last_statement_written(copy));
        } else if end.is_some() && self.success_return_at_end(own, self.view.last_token_span(block)) {
            // The end of a `Result(void, E)` function is its success.
        } else if reaches_end && Some(self.result) != self.void() && !self.result.is_error() {
            let message =
                format!("this function returns `{}` and its body ends without `return`", self.name(self.result));
            let span = self.view.last_token_span(block);
            self.error(Code::ReturnInvalid, message, span, "ends without returning");
        }
    }

    /// Reports the expression without `;` that a function's body ends in, R-050: it misses the `;`, R-141, or the
    /// function its `return`. `span` is where the expression stands as written.
    fn last_value_report(&mut self, function_block: u32, span: Span) {
        let after = Span::new(span.file, span.end, span.end);
        let error = if self.last_value_misses_semicolon(function_block) {
            Diagnostic::error(Code::UnexpectedToken, "expected `;`, found `}`")
                .with_primary(after, "expected `;`")
                .with_help("insert the missing `;`")
                .with_edit(self.last_semicolon_applicability(), after, ";")
        } else {
            let before = Span::new(span.file, span.start, span.start);
            Diagnostic::error(Code::BlockValueInvalid, "a function gives its value only through `return`")
                .with_primary(span, "a value without `return`")
                .with_help("write `return` before it and `;` after it")
                .with_edit(Applicability::Suggested, before, "return ")
                .with_edit(Applicability::Suggested, after, ";")
        };
        self.body.diagnostics.push(error);
    }

    /// Whether the last expression of a function's body needs no more than its `;`: the function returns nothing, or
    /// the expression never returns, or it gives nothing where the end of the body is the function's success, R-035.
    /// Any other value of a `Result(void, E)` function may be the failure that a `;` would drop, R-064.
    fn last_value_misses_semicolon(&self, function_block: u32) -> bool {
        let statements = self.body.blocks[function_block as usize].statements;
        let last = self.body.statements[statements[0] as usize..statements[1] as usize].last();
        let given = match last {
            Some(&Statement::Expression(expression)) => Some(self.type_of(expression)),
            _ => None,
        };
        let never_returns = given.is_some() && given == self.noreturn();
        let gives_nothing = given.is_some() && given == self.void();
        Some(self.result) == self.void() || never_returns || gives_nothing && self.success_is_void()
    }

    /// `Certain` unless the types that call for the `;` may be those of one instance alone, another of which misses
    /// `return`.
    fn last_semicolon_applicability(&self) -> Applicability {
        if self.arguments.is_empty() {
            return Applicability::Certain;
        }
        let declared = queries::declaration_signature(self.db, self.holder.declaration(self.db));
        let returns_nothing = declared.function().is_some_and(|function| Some(function.result) == self.void());
        if returns_nothing { Applicability::Certain } else { Applicability::Suggested }
    }

    /// A block, labelled block, capture block, `loop` or `switch`, by what its place takes of it.
    pub(super) fn control_check(&mut self, node: NodeIndex, wanted: Wanted) -> u32 {
        match self.view.kind(node) {
            NodeKind::Block => {
                let join = self.join_open(wanted);
                let block = self.block_check(node, join);
                self.join_close(Expression::Block { block, target: None }, node)
            }
            NodeKind::LabeledBlock => self.labeled_block_check(node, wanted),
            NodeKind::CaptureBlock => self.capture_block_check(node, wanted),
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
        matches!(
            self.view.kind(node),
            NodeKind::Block | NodeKind::LabeledBlock | NodeKind::CaptureBlock | NodeKind::Loop | NodeKind::Switch
        )
    }

    // ----------------------------------------------------------------------------------------------------------- joins

    pub(super) fn join_open(&mut self, wanted: Wanted) -> usize {
        let name_count = row_count(self.names.len());
        self.joins.push(Join {
            wanted,
            found: None,
            found_number: 0,
            reached: false,
            reported: false,
            refused: false,
            name_count,
        });
        self.joins.len() - 1
    }

    /// Whether an open join found its type after the event `number`.
    pub(super) fn is_join_found_since(&self, number: u32) -> bool {
        self.joins.iter().any(|join| join.found.is_some() && join.found_number > number)
    }

    /// Takes the types back that the open joins found after the event `number`.
    pub(super) fn joins_reopen(&mut self, number: u32) {
        for join in self.joins.iter_mut().filter(|join| join.found_number > number) {
            join.found = None;
        }
    }

    /// Closes the join opened last and gives the expression whose paths met there its type: `noreturn` when none did.
    pub(super) fn join_close(&mut self, row: Expression, node: NodeIndex) -> u32 {
        let join = self.join_pop();
        let mut open = None;
        let mut found = None;
        let mut typed = None;
        if let Some(Join { wanted, found: written, reached, .. }) = join.filter(|join| join.wanted.is_untold()) {
            typed = written;
            match self.join_values_close(typed, wanted == Wanted::Branch) {
                JoinedValues::Typed(written) => found = written,
                JoinedValues::Open(values) if reached => open = Some(values),
                JoinedValues::Open(values) => {
                    self.branches_fill(values, None, None);
                }
            }
        }
        let joined = match join {
            Some(Join { reached: true, wanted, reported, .. }) => match wanted {
                Wanted::Nothing if reported => None,
                Wanted::Nothing => self.void().or_else(|| self.item_missing(node, "void")),
                Wanted::Value(_) | Wanted::Branch => wanted.told().or(found),
            },
            Some(Join { refused: true, .. }) => {
                self.path_ended = true;
                None
            }
            _ => {
                self.path_ended = true;
                self.noreturn().or_else(|| self.item_missing(node, "noreturn"))
            }
        };
        let joined = self.push_at(row, joined.unwrap_or(Type::ERROR), self.view.start(node));
        if let Some(values) = open {
            let is_logic = self.view.expanded.is_some_and(|expanded| expanded.is_logic(node));
            self.branches_push(OpenBranches { joined, held: joined, values, found: typed, is_logic, variable: None });
        }
        joined
    }

    /// Takes the join opened last away. A refused path that ended before it ended before the join around it too, while
    /// another path may have reached both.
    fn join_pop(&mut self) -> Option<Join> {
        let join = self.joins.pop();
        if let Some(around) = self.joins.last_mut() {
            around.refused |= join.is_some_and(|join| join.refused);
        }
        join
    }

    /// Ends the path at a call a diagnostic refused, which may have been one of `noreturn`, R-380.
    pub(super) fn path_refused(&mut self) {
        self.path_ended = true;
        if let Some(join) = self.joins.last_mut() {
            join.refused = true;
        }
    }

    /// The error of a block, a `loop` or a `switch` whose type the prelude does not mark, which gives it none. A result
    /// that is an error was reported at the signature, for a missing `void` too.
    fn item_missing(&mut self, node: NodeIndex, item: &str) -> Option<Type> {
        if !prelude_broken(self.db) && !self.result.is_error() {
            let message = format!("a block is a `{item}`, and `language/core.nl` marks no `@lang(.{item})`");
            self.error(Code::LanguageItemInvalid, message, self.view.token_span(node), "a block");
        }
        None
    }

    /// Checks a value handed to a join, which its type then agrees with the join's others.
    fn join_value(&mut self, join: usize, node: NodeIndex) -> u32 {
        let wanted = self.joins[join].wanted;
        if !wanted.is_untold() {
            return self.expression_check(node, wanted.told());
        }
        let read = self.branch_value(join, node);
        if let Some(given) = read.written.filter(|given| !given.is_never(self.db)) {
            self.join_type(join, given, self.view.span(node));
        }
        read.row
    }

    /// A value of type `given`, at `span`, reaches a join whose place states no type.
    fn join_type(&mut self, join: usize, given: Type, span: Span) {
        if given.is_error() {
            return;
        }
        match self.joins[join].found {
            None => {
                self.joins[join].found = Some(BranchFound { written: given, span });
                self.joins[join].found_number = self.ranges.event_number();
            }
            Some(BranchFound { written, .. }) if written == given => {}
            Some(BranchFound { written: found, span: first }) => {
                let (found, given) = (self.name(found), self.name(given));
                let message = format!("expected `{found}`, found `{given}`: each branch gives one type");
                let error = Diagnostic::error(Code::TypeMismatch, message)
                    .with_primary(span, "of another type")
                    .with_secondary(first, format!("the first branch gives `{found}`"));
                self.body.diagnostics.push(error);
            }
        }
    }

    // ---------------------------------------------------------------------------------------------------------- blocks

    /// Opens a block's names, R-210.
    pub(super) fn scope_open(&mut self) -> OpenScope {
        let names = self.names.len();
        self.inner_blocks_open += 1;
        OpenScope { names, outer: std::mem::replace(&mut self.block_names, names) }
    }

    pub(super) fn scope_close(&mut self, scope: OpenScope) {
        self.inner_blocks_open -= 1;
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
    pub(super) fn block_value(&self, block: NodeIndex) -> Option<NodeIndex> {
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
        let left = self.view.expanded.and_then(|expanded| expanded.leaving_block(block));
        let value_node = self.block_value(block).filter(|_| wanted != Wanted::Nothing && left.is_none());
        if value_node.is_some() {
            nodes.pop();
        }
        let mut statements: Vec<Statement> = Vec::with_capacity(nodes.len());
        let mut last = None;
        for node in nodes {
            let checked_before = statements.len();
            let start = self.statement_start();
            loop {
                match self.let_pattern(node) {
                    Some(pattern) => statements.extend(self.let_pattern_check(node, pattern)),
                    None => statements.extend(self.statement_check(node)),
                }
                if !self.range_statement_repeat(start) {
                    break;
                }
                statements.truncate(checked_before);
            }
            if let Some(&statement) = statements[checked_before..].last() {
                last = Some((node, statement));
            }
        }
        // A call says itself whether it may have been of a function that never returns, by `path_ended`.
        let reported = matches!(last, Some((node, Statement::Expression(expression)))
            if value_node.is_none() && self.type_of(expression).is_error() && !self.is_call_statement(node));
        let value = value_node.map(|value| self.join_value(join, value));
        if let Some(left) = left {
            // It gives no value, whatever it ends in, and no path passes its end, R-212, R-270.
            if !self.path_ended && !reported {
                self.reached_end_refuse(left);
            }
            self.path_ended = true;
        }
        let expected = wanted.told();
        if wanted != Wanted::Nothing
            && value.is_none()
            && !self.path_ended
            && !reported
            && (expected.is_none() || expected != self.void() && expected != Some(Type::ERROR))
        {
            let message = match expected {
                Some(expected) => format!("this block is used as a `{}` and ends without a value", self.name(expected)),
                None => "this block is used as a value and ends without one".to_owned(),
            };
            // An arm a template wrote empty is the use's own fault, an `if` without its `else`.
            let used = self.view.expanded.and_then(|expanded| expanded.use_around(block));
            let (span, label) = match used {
                Some(used) => (used, "gives no value on every path"),
                None => (self.view.last_token_span(block), "an expression without `;` goes before this"),
            };
            self.error(Code::BlockValueInvalid, message, span, label);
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

    /// Reports a path to the end of a block that has none, behind the `else` of a `let` or the `:` of a form.
    fn reached_end_refuse(&mut self, block: LeavingBlock) {
        let [start, end] = block.word;
        let word = Span::new(FileId(0), start, end);
        let leaves = "with a `return`, `break`, `continue` or a call that never returns";
        let behind = match block.behind {
            LeavingBehind::LetElse => "the `else` of a `let`",
            LeavingBehind::Colon => "the statement behind the `:` of a form",
        };
        let mut error = Diagnostic::error(Code::BlockValueInvalid, format!("{behind} ends its path, {leaves}"))
            .with_primary(word, "reaches the end of its block");
        let close = if block.is_in_arm { " };" } else { " }" };
        if let Some(end) = block.end.filter(|_| block.behind == LeavingBehind::Colon) {
            error = error
                .with_help("write the block in braces")
                .with_edit(Applicability::Certain, word, " {")
                .with_edit(Applicability::Certain, Span::new(FileId(0), end.get(), end.get()), close);
        }
        self.body.diagnostics.push(error);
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
        let Some(block) = self.view.slot(node, 1) else { return self.error_expression() };
        let join = self.join_open(wanted);
        let target = self.target_open(Target::Block, node, join);
        let block = self.block_check(block, join);
        self.open_targets.pop();
        self.join_close(Expression::Block { block, target: Some(target) }, node)
    }

    /// A `loop`, `void` when a `break` leaves it and `noreturn` when none does, R-284: only a `break` reaches its join.
    fn loop_check(&mut self, node: NodeIndex) -> u32 {
        let Some(block) = self.view.slot(node, 2) else { return self.error_expression() };
        let limit = self.view.slot(node, 1).and_then(|limit| self.loop_limit_check(limit));
        let join = self.join_open(Wanted::Nothing);
        let target = self.target_open(Target::Loop { limit }, node, join);
        let repeated = self.join_open(Wanted::Nothing);
        let block = self.block_check(block, repeated);
        self.join_pop();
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

    fn target_open(&mut self, target: Target, node: NodeIndex, join: usize) -> u32 {
        self.body.targets.push(target);
        let index = (self.body.targets.len() - 1) as u32;
        self.open_targets.push(OpenTarget { node, target: index, join });
        index
    }

    // ------------------------------------------------------------------------------------------------------ statements

    fn statement_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        let around = self.seen.form_begin(|| self.view.span(statement));
        let checked = self.statement_kind_check(statement);
        self.seen.form_end(around);
        checked
    }

    /// `statement_check` by what the statement is.
    fn statement_kind_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        match self.view.kind(statement) {
            NodeKind::ExpressionStatement => {
                let expression = self.view.slot(statement, 0)?;
                Some(self.effect_check(expression))
            }
            NodeKind::Defer => self.defer_check(statement),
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
            _ if self.view.is_constant(statement) => {
                self.constant_locals_check(statement);
                None
            }
            NodeKind::Declaration => self.let_check(statement),
            // `@trace("name") { ... }`, R-134.
            NodeKind::Annotated if self.view.tree.ends_in_block(statement) => harness::not_supported("P7"),
            _ => harness::not_supported("P1a"),
        }
    }

    /// An expression evaluated for what it does.
    fn effect_check(&mut self, expression: NodeIndex) -> Statement {
        if self.is_control(expression) {
            return Statement::Expression(self.control_check(expression, Wanted::Nothing));
        }
        match self.assignment_check(expression) {
            Some(assignment) => assignment,
            None => Statement::Expression(self.expression_check(expression, None)),
        }
    }

    /// `defer`, `defer(.error)` and `defer(.success)` over one statement, a block of its own, R-056. It runs at the
    /// enclosing block's exits, so one that never returns ends no path here.
    fn defer_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        let when = match self.view.slot(statement, 0) {
            Some(condition) => self.defer_condition(condition),
            None => DeferWhen::Always,
        };
        let deferred = self.view.slot(statement, 1)?;
        let ended = std::mem::replace(&mut self.path_ended, false);
        let around = self.deferred_from.replace(self.open_targets.len());
        let checked = self.effect_check(deferred);
        self.deferred_from = around;
        self.path_ended = ended;
        let start = self.body.statements.len() as u32;
        self.body.statements.push(checked);
        self.body.blocks.push(Block { statements: [start, start + 1], value: None });
        Some(Statement::Defer { block: self.body.blocks.len() as u32 - 1, when })
    }

    /// The exits a `defer`'s parentheses name, whose answer the function's return type gives, `Fallible`'s, R-056.
    fn defer_condition(&mut self, condition: NodeIndex) -> DeferWhen {
        let arguments = self.view.children(condition);
        let when = match arguments[..] {
            [argument] => match self.view.enum_name(argument) {
                Some("error") => Some(DeferWhen::Error),
                Some("success") => Some(DeferWhen::Success),
                _ => None,
            },
            _ => None,
        };
        let Some(when) = when else {
            let message = "`defer` takes `.error`, `.success` or no parentheses".to_owned();
            self.error(Code::ArgumentsInvalid, message, self.view.span(condition), "no exit of a block");
            return DeferWhen::Always;
        };
        if self.body.failure.is_none() && !self.result.is_error() {
            self.failure_check(condition);
        }
        when
    }

    /// Asks whether a value of the function's return type is a failure, through the function of the `fallible` item.
    fn failure_check(&mut self, condition: NodeIndex) {
        let span = self.view.span(condition);
        let Some(item) = queries::language_item(self.db, "fallible") else {
            if !prelude_broken(self.db) {
                let message = "`defer` asks a returned value whether it failed, and `language/core.nl` marks no \
                               `@lang(.fallible)`";
                self.error(Code::LanguageItemInvalid, message.to_owned(), span, "of a returned value");
            }
            return;
        };
        let declared = queries::declaration_name(self.db, item);
        let name = declared.rsplit_once('.').map_or(declared, |(_, name)| name);
        let local = self.local_push(self.result, false);
        let place = self.place_push(Place::Local(local), self.result);
        let start = self.body.expressions.len() as u32;
        let receiver = Receiver { place, node: condition, reached: [start, start], writing: false };
        if !self.receiver_has(receiver, name) {
            if self.attached_lost(self.receiver_type(receiver), name) {
                return;
            }
            let result = self.name(self.result);
            let message = format!(
                "this `defer` runs by whether the returned value is a failure, and `{result}` attaches no `{name}`"
            );
            self.error(Code::ReturnInvalid, message, span, "of no failing return");
            return;
        }
        let value = self.attached_call(name, receiver, &[], false, span, span.start);
        self.coerce_at(value, span, Type::scalar(Scalar::B8));
        self.body.failure = Some(Failure { local, value });
    }

    /// The error of a jump that would leave a deferred statement, whose exit is already being made, R-056.
    pub(super) fn deferred_leave_error(&mut self, jump: NodeIndex) {
        let word = self.view.token_text(jump).to_owned();
        let message = format!("a `{word}` never leaves a deferred statement, which runs while its block exits");
        self.error(Code::JumpInvalid, message, self.view.token_span(jump), "inside a `defer`");
    }

    /// `break`, `break name`, `break name value` and `continue`, R-284, each on the loop or labelled block the
    /// expansion found for it, which reports one that has none.
    fn jump_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        let left = self.view.expanded.and_then(|expanded| expanded.jump_target(statement));
        let position = self.open_targets.iter().rposition(|target| Some(target.node) == left);
        let leaves_deferred = position.zip(self.deferred_from).is_some_and(|(position, from)| position < from);
        if leaves_deferred {
            self.deferred_leave_error(statement);
        }
        let target = position.filter(|_| !leaves_deferred).map(|position| self.open_targets[position]);
        let value = self.view.slot(statement, 1);
        let Some(target) = target else {
            if let Some(value) = value {
                self.expression_check(value, None);
                // The value a loop lacks is the expansion's error, so the loop's place does not miss it too, R-380.
                for open in &self.open_targets {
                    if matches!(self.body.targets[open.target as usize], Target::Loop { .. }) {
                        self.joins[open.join].reached = true;
                        self.joins[open.join].reported = true;
                    }
                }
            }
            return None;
        };
        if self.view.kind(statement) == NodeKind::Continue {
            return Some(Statement::Continue { target: target.target });
        }
        if let Some(value) = value {
            // The value may end the path below its top, `break a id(exit(1))`, and then nothing arrives.
            self.path_ended = false;
            let checked = self.join_value(target.join, value);
            self.joins[target.join].reached |= !self.path_ended;
            return Some(Statement::Break { target: target.target, value: Some(checked) });
        }
        self.joins[target.join].reached = true;
        // A block a bare `break` leaves has the value `void`.
        let wanted = self.joins[target.join].wanted;
        if let Some(void) = self.void().filter(|_| wanted != Wanted::Nothing) {
            let span = self.view.token_span(statement);
            match wanted.told() {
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
        if self.deferred_from.is_some() {
            self.deferred_leave_error(statement);
            if let Some(value) = self.view.slot(statement, 0) {
                self.expression_check(value, Some(Type::ERROR));
            }
            return None;
        }
        if self.in_constant {
            let message = "a constant's value stands in no function that a `return` could leave".to_owned();
            self.error(Code::ReturnInvalid, message, self.view.token_span(statement), "nothing to return from");
            return None;
        }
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

// ------------------------------------------------------------------------------------------------- checker's own check

/// How many rows a clean body has of what each node of its syntax gives one of.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(super) struct RowCount {
    pub(super) blocks: isize,
    /// The statements that run, a block's value among them.
    pub(super) statements: isize,
    arms: isize,
    pub(super) patterns: isize,
    pub(super) guards: isize,
    targets: isize,
}

impl RowCount {
    /// `self` and `times` times `other`.
    pub(super) fn with(self, other: Self, times: isize) -> Self {
        Self {
            blocks: self.blocks + times * other.blocks,
            statements: self.statements + times * other.statements,
            arms: self.arms + times * other.arms,
            patterns: self.patterns + times * other.patterns,
            guards: self.guards + times * other.guards,
            targets: self.targets + times * other.targets,
        }
    }
}

impl BodyChecker<'_> {
    /// Runs `build`, whose rows no syntax writes: the `switch` of an early return, or of a union turned into another.
    pub(super) fn rows_unwritten<Built>(&mut self, build: impl FnOnce(&mut Self) -> Built) -> Built {
        let (extra, before) = (self.rows_extra, self.body.row_ends());
        let built = build(self);
        // What a build inside this one added is among this one's rows.
        self.rows_extra = extra.with(self.body.rows_held_from(before), 1);
        built
    }

    /// Panics when a body without a diagnostic lacks a row: a row, an arm or an expression is dropped only for a
    /// diagnostic, so what the syntax holds and what the rows hold agree, and each expression is evaluated once.
    pub(super) fn rows_complete_assert(&self, block: NodeIndex) {
        let body = &self.body;
        let held = body.rows_held();
        let written = self.view.rows_written(block).with(self.rows_extra, 1);
        assert_eq!(held, written, "the rows of `{}`", self.view.text(block));
        let uses = body.expression_uses(&self.unreached);
        for (index, (&uses, expression)) in uses.iter().zip(&body.expressions).enumerate() {
            assert_eq!(
                uses,
                1,
                "the evaluations of expression {index}, {expression:?}, of `{}`",
                self.view.text(block)
            );
        }
    }
}

/// What a row evaluates: an expression, a place or a block, by its index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Operand {
    Value(u32),
    Place(u32),
    Block(u32),
}

impl CheckedBody {
    pub(super) fn rows_held(&self) -> RowCount {
        self.rows_held_from(RowCount::default())
    }

    /// The rows behind those that `ends` counts, a block's value counted as a statement.
    fn rows_held_from(&self, ends: RowCount) -> RowCount {
        let blocks = &self.blocks[ends.blocks as usize..];
        let values = blocks.iter().filter(|block| block.value.is_some()).count();
        let mut held = self.row_ends().with(ends, -1);
        held.statements += values as isize;
        held
    }

    /// The length of each list of rows.
    fn row_ends(&self) -> RowCount {
        RowCount {
            blocks: self.blocks.len() as isize,
            statements: self.statements.len() as isize,
            arms: self.arms.len() as isize,
            patterns: self.patterns.len() as isize,
            guards: self.guards.len() as isize,
            targets: self.targets.len() as isize,
        }
    }

    /// How many times each expression is evaluated on one pass over the rows, those of `unreached` at least once. Rows
    /// sharing a place evaluate it once. A place read where it is then written or pointed to leaves its `Read` behind,
    /// which counts as evaluated when what the place stands on is.
    fn expression_uses(&self, unreached: &[u32]) -> Vec<u32> {
        let mut uses = vec![0u32; self.expressions.len()];
        let mut places_met = vec![false; self.places.len()];
        // The body's own block closes last. Walking from it leaves out the copy of a value that was checked again.
        let mut stack = vec![Operand::Block(self.blocks.len() as u32 - 1)];
        stack.extend(self.failure.map(|failure| Operand::Value(failure.value)));
        // What the rows evaluate comes first; an expression of `unreached` and what it holds then count where no row
        // evaluates them.
        let mut left = unreached.iter();
        let mut rows_met = false;
        loop {
            let Some(operand) = stack.pop() else {
                let Some(&expression) = left.next() else { break };
                rows_met = true;
                stack.push(Operand::Value(expression));
                continue;
            };
            let expression = match operand {
                Operand::Place(place) => {
                    if !std::mem::replace(&mut places_met[place as usize], true) {
                        match self.places[place as usize] {
                            Place::Pointee(value) | Place::Value(value) => stack.push(Operand::Value(value)),
                            Place::Field { place, .. } | Place::Swizzle { place, .. } => {
                                stack.push(Operand::Place(place));
                            }
                            Place::Lane { place, index } => {
                                stack.extend([Operand::Place(place), Operand::Value(index)]);
                            }
                            Place::Local(_) | Place::Constant(_) | Place::Named(_) => {}
                        }
                    }
                    continue;
                }
                Operand::Block(block) => {
                    let Block { statements: [start, end], value } = self.blocks[block as usize];
                    stack.extend(value.map(Operand::Value));
                    for &statement in &self.statements[start as usize..end as usize] {
                        match statement {
                            Statement::Let { value, .. } | Statement::Expression(value) => {
                                stack.push(Operand::Value(value));
                            }
                            Statement::Assign { place, value } => {
                                stack.extend([Operand::Place(place), Operand::Value(value)]);
                            }
                            Statement::Return(value) | Statement::Break { value, .. } => {
                                stack.extend(value.map(Operand::Value));
                            }
                            Statement::Defer { block, .. } => stack.push(Operand::Block(block)),
                            Statement::Continue { .. } => {}
                        }
                    }
                    continue;
                }
                Operand::Value(expression) => expression as usize,
            };
            if rows_met && uses[expression] > 0 {
                continue;
            }
            uses[expression] += 1;
            if uses[expression] == 1 {
                let values = |list: [u32; 2]| self.list(list).iter().map(|&value| Operand::Value(value));
                match self.expressions[expression] {
                    Expression::Error
                    | Expression::Integer(_)
                    | Expression::Float(_)
                    | Expression::Boolean(_)
                    | Expression::Text { .. }
                    | Expression::EnumValues { .. }
                    | Expression::Bytes { .. }
                    | Expression::Function(_)
                    | Expression::Dangling
                    | Expression::Zero
                    | Expression::Trap { .. } => {}
                    Expression::Closure { environment, .. } => stack.push(Operand::Value(environment)),
                    Expression::Block { block, .. } => stack.push(Operand::Block(block)),
                    Expression::Loop { block, target } => {
                        stack.push(Operand::Block(block));
                        if let Target::Loop { limit } = self.targets[target as usize] {
                            stack.extend(limit.map(Operand::Value));
                        }
                    }
                    Expression::Read(place) | Expression::Address(place) => stack.push(Operand::Place(place)),
                    Expression::Struct { fields } => stack.extend(values(fields).skip(1).step_by(2)),
                    Expression::Variant { payload, .. } => stack.extend(payload.map(Operand::Value)),
                    Expression::Call { arguments, .. }
                    | Expression::Intrinsic { arguments, .. }
                    | Expression::BitSet { arguments }
                    | Expression::Lanes { parts: arguments }
                    | Expression::Elements { elements: arguments } => stack.extend(values(arguments)),
                    Expression::CallValue { callee, arguments } => {
                        stack.push(Operand::Value(callee));
                        stack.extend(values(arguments));
                    }
                    Expression::Element { pointer, index } | Expression::Bit { storage: pointer, index } => {
                        stack.extend([Operand::Value(pointer), Operand::Value(index)]);
                    }
                    Expression::Fill { value, .. }
                    | Expression::LaneIndex { index: value, .. }
                    | Expression::Recast(value)
                    | Expression::FromC(value) => {
                        stack.push(Operand::Value(value));
                    }
                    Expression::Product { left, right } => {
                        stack.extend([Operand::Value(left), Operand::Value(right)]);
                    }
                    Expression::Switch { scrutinee, arms: [start, end] } => {
                        stack.push(Operand::Value(scrutinee));
                        for arm in &self.arms[start as usize..end as usize] {
                            stack.push(Operand::Block(arm.block));
                            for &guard in &self.guards[arm.guards[0] as usize..arm.guards[1] as usize] {
                                let (Guard::Condition(value) | Guard::Let { value, .. }) = guard;
                                stack.push(Operand::Value(value));
                            }
                        }
                    }
                }
            }
        }
        for (index, &expression) in self.expressions.iter().enumerate() {
            if let Expression::Read(read) = expression {
                let mut place = read;
                while let Place::Field { place: object, .. }
                | Place::Lane { place: object, .. }
                | Place::Swizzle { place: object, .. } = self.places[place as usize]
                {
                    place = object;
                }
                let stands = match self.places[place as usize] {
                    Place::Pointee(value) | Place::Value(value) => uses[value as usize] > 0,
                    _ => places_met[read as usize],
                };
                uses[index] = uses[index].max(u32::from(stands));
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
                // A literal is a function of its own, whose rows are its body's.
                NodeKind::Function => continue,
                NodeKind::Block => {
                    children.retain(|&statement| !self.is_constant(statement));
                    count.blocks += 1;
                    count.statements += children.len() as isize;
                }
                NodeKind::Loop | NodeKind::LabeledBlock => count.targets += 1,
                // The deferred statement stands in a block of its own.
                NodeKind::Defer => {
                    count.blocks += 1;
                    count.statements += 1;
                }
                NodeKind::Case => {
                    count.arms += 1;
                    count.patterns += children.len() as isize - 1;
                }
                NodeKind::Guard => {
                    count.patterns -= 1;
                    count.guards += children.len() as isize;
                }
                _ => {}
            }
            stack.extend(children);
        }
        count
    }

    /// Whether a statement declares a constant, which its own queries check and nothing runs where it stands.
    pub(super) fn is_constant(&self, statement: NodeIndex) -> bool {
        let item = match self.kind(statement) {
            NodeKind::Annotated => self.slot(statement, 1),
            _ => Some(statement),
        };
        item.is_some_and(|item| self.kind(item) == NodeKind::Declaration && self.token_text(item) != "let")
    }
}
