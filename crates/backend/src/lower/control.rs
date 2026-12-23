//! Blocks and statements. The item "control flow" of P1a is this file's: `switch`, `loop`, and blocks that a `break`
//! leaves or whose value is used. A value joins the paths to it as a block argument when it is a scalar; an aggregate
//! is copied into one slot on each path and loaded where they join, since no aggregate crosses an edge.

use frontend::check::{Shape, Statement};

use super::Lowerer;
use crate::ir::Value;

impl Lowerer<'_, '_> {
    /// The function's own block, the body's last, which returns nothing where control reaches its end.
    pub(super) fn body(&mut self) {
        let root = self.input.body.blocks.len().checked_sub(1);
        if let Some(root) = root {
            self.statements(root as u32);
        }
        if !self.builder.is_terminated() {
            self.builder.return_value(None);
        }
    }

    /// A block's statements in order; those after one that ended the path never run and are not lowered.
    fn statements(&mut self, block: u32) {
        let input = self.input;
        let [start, end] = input.body.blocks[block as usize].statements;
        for statement in &input.body.statements[start as usize..end as usize] {
            if self.builder.is_terminated() {
                return;
            }
            self.statement(*statement);
        }
    }

    fn statement(&mut self, statement: Statement) {
        match statement {
            Statement::Let { local, value } => {
                if let Some(value) = self.expression(value) {
                    self.local_define(local, value);
                }
            }
            Statement::Expression(expression) => {
                self.expression(expression);
            }
            Statement::Assign { place, value } => self.assign(place, value),
            Statement::Return(None) => {
                self.builder.return_value(None);
            }
            Statement::Return(Some(value)) => {
                if let Some(value) = self.expression(value) {
                    self.builder.return_value((value != Value::NONE).then_some(value));
                }
            }
            Statement::Break { .. } | Statement::Continue { .. } => harness::not_supported("P1a"),
        }
    }

    /// A block used as an expression: its statements where it stands, then its value.
    pub(super) fn block_value(&mut self, _shape: Shape, block: u32, target: Option<u32>) -> Option<Value> {
        if target.is_some() || self.input.body.blocks[block as usize].value.is_some() {
            harness::not_supported("P1a");
        }
        self.statements(block);
        Some(Value::NONE)
    }

    /// A `switch` over its scrutinee's arms.
    pub(super) fn switch(&mut self, _shape: Shape, _scrutinee: u32, _arms: [u32; 2]) -> Option<Value> {
        harness::not_supported("P1a")
    }

    /// A `loop`, whose `limit iterations` traps at the copy's byte `site`, R-067.
    pub(super) fn repeat(&mut self, _block: u32, _target: u32, _site: u32) -> Option<Value> {
        harness::not_supported("P1a")
    }
}
