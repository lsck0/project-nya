//! Blocks and the statements that leave them, R-050, R-060, R-061, R-284. The item "control flow" of P1a is this
//! file's: `switch`, `loop`, `break`, `continue`, labels and blocks used as values.

use super::{Block, BodyChecker, Expression, Statement, Type, type_name};
use crate::diagnostic::Code;
use crate::syntax::{NodeIndex, NodeKind};

impl BodyChecker<'_> {
    /// The function's block, the last of the body's, which ends in `return` or an expression of `noreturn` unless the
    /// function returns `void`, R-050.
    pub(super) fn function_block_check(&mut self, block: NodeIndex) {
        // The parameters are names of the function's own block, R-210.
        let (_, ends) = self.block_statements(block, 0);
        if !ends && Some(self.result) != self.void() && !self.result.is_error() {
            let span = self.view.last_token_span(block);
            let message = format!(
                "this function returns `{}` and its body ends without `return`",
                type_name(self.db, self.result)
            );
            self.error(Code::ReturnInvalid, message, span, "ends without returning");
        }
    }

    /// Checks a block's statements in a scope of their own, and says whether control never reaches the block's end: a
    /// statement leaves it, or an expression of `noreturn` ends the path, R-060. The statements are gathered apart, so
    /// those of a block inside them lie before them and each block's are one range.
    pub(super) fn block_check(&mut self, block: NodeIndex) -> (u32, bool) {
        let outer = std::mem::replace(&mut self.block_names, self.names.len());
        self.block_statements(block, outer)
    }

    /// `block_check` once `block_names` says where the block's names start, `outer` where the enclosing block's do.
    fn block_statements(&mut self, block: NodeIndex, outer: usize) -> (u32, bool) {
        let depth = self.names.len();
        let scope_around = self.scope_enter(block);
        let ended_before = std::mem::replace(&mut self.path_ended, false);
        let statements: Vec<Statement> =
            self.view.children(block).into_iter().filter_map(|statement| self.statement_check(statement)).collect();
        let ends = std::mem::replace(&mut self.path_ended, ended_before);
        self.scope = scope_around;
        self.names.truncate(depth);
        self.block_names = outer;
        let start = self.body.statements.len() as u32;
        self.body.statements.extend(statements);
        self.body.blocks.push(Block { statements: [start, self.body.statements.len() as u32], value: None });
        ((self.body.blocks.len() - 1) as u32, ends)
    }

    fn statement_check(&mut self, statement: NodeIndex) -> Option<Statement> {
        match self.view.kind(statement) {
            NodeKind::ExpressionStatement => {
                let expression = self.view.slot(statement, 0)?;
                if self.view.tree.is_assignment(expression, self.view.source) {
                    harness::not_supported("P1a");
                }
                if self.view.kind(expression) == NodeKind::Block {
                    let (block, ends) = self.block_check(expression);
                    self.path_ended |= ends;
                    let written = if ends { self.noreturn() } else { self.void() };
                    let row = Expression::Block { block, target: None };
                    return Some(Statement::Expression(self.push(row, written.unwrap_or(Type::ERROR))));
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
            NodeKind::Declaration if self.view.token_text(statement) == "let" => Some(self.let_check(statement)),
            NodeKind::Break => self.break_check(statement),
            NodeKind::Continue => self.continue_check(statement),
            NodeKind::Defer => harness::not_supported("P3"),
            // A constant is a declaration of its own, which its queries check, and runs nothing where it stands.
            NodeKind::Declaration => None,
            NodeKind::Annotated
                if self.view.slot(statement, 1).is_some_and(|item| {
                    self.view.kind(item) == NodeKind::Declaration && self.view.token_text(item) != "let"
                }) =>
            {
                None
            }
            _ => harness::not_supported("P1a"),
        }
    }

    /// `break`, `break label` or `break label value`, R-061, R-284.
    fn break_check(&mut self, _statement: NodeIndex) -> Option<Statement> {
        harness::not_supported("P1a")
    }

    /// `continue` or `continue label`, R-061.
    fn continue_check(&mut self, _statement: NodeIndex) -> Option<Statement> {
        harness::not_supported("P1a")
    }

    /// `switch scrutinee { case ... }`, a value or a statement.
    pub(super) fn switch_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
    }

    /// `loop { ... }`, its label and its `limit iterations`, R-067.
    pub(super) fn loop_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
    }

    /// A block used as a value, or one with a label, whose `break label value` gives its value, R-284.
    pub(super) fn block_value_check(&mut self, _node: NodeIndex) -> u32 {
        harness::not_supported("P1a")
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
