//! Calls. The item "functions and calls" of P1a is this file's; functions as values and calls through them are P3's,
//! R-263.

use std::collections::BTreeMap;

use frontend::check::{FunctionInput, Shape, Statement};

use super::{InlinedCall, Lowerer, Storage, layouts_find};
use crate::ir::{SymbolKind, Value};

impl<'input> Lowerer<'input, '_> {
    /// A call of a nya or C function by its symbol, its arguments evaluated in written order, R-326, each scalar and
    /// pointer passed as itself and each aggregate as a value of its layout; one of `void` is evaluated and passes
    /// nothing. The callee's body stands in the place of the call where the input holds it.
    pub(super) fn call(&mut self, callee: u32, arguments: [u32; 2], site: u32) -> Option<Value> {
        let mut values = self.list(arguments)?;
        let input = self.input;
        if let Some(inlined) = input.inlined_callee(callee) {
            return self.call_inlined(inlined, &values, site);
        }
        values.retain(|&value| value != Value::NONE);
        let callee = input.callees[callee as usize];
        let result = self.ir_type(callee.result);
        let callee_symbol = input.callee_symbol(&callee).as_bytes();
        Some(if callee.c {
            let symbol = self.table.add(SymbolKind::CFunction, callee_symbol);
            let address = self.builder.address(symbol);
            self.builder.call_c(address, result, &values)
        } else {
            let symbol = self.table.add(SymbolKind::Function, callee_symbol);
            self.builder.call(symbol, result, &values)
        })
    }

    /// Lowers the callee's body here, its parameters the call's arguments and its sites the call's, R-121.
    fn call_inlined(&mut self, callee: &'input FunctionInput, arguments: &[Value], site: u32) -> Option<Value> {
        let builder = &mut *self.builder;
        let layouts =
            layouts_find(callee, self.layouts_known, |(size, align, parts)| builder.layout_add(*size, *align, parts));
        let call = InlinedCall { site, returned: None, join: None, cleanup_scope: self.cleanup_innermost() };
        let mut lowerer = Lowerer {
            input: callee,
            table: self.table,
            builder: self.builder,
            layouts,
            layouts_known: self.layouts_known,
            inlined: Some(call),
            locals: vec![Storage::Undefined; callee.body.locals.len()],
            places: vec![None; callee.body.places.len()],
            constant_symbols: BTreeMap::new(),
            places_computed: Vec::new(),
            cleanups: Vec::new(),
            exits: vec![None; callee.body.targets.len()],
            // A shader puts no body in the place of its call, so there is no region to note.
            arithmetic: self.arithmetic,
            regions: Vec::new(),
        };
        for (local, &argument) in arguments.iter().enumerate() {
            lowerer.local_define(local as u32, argument);
        }
        lowerer.body_inlined(call)
    }

    /// The body's value, `None` when no path returns: the one its last statement returns, or, where a `return` stands
    /// elsewhere or runs a `defer`, what the `return`s hand to the place where they meet.
    fn body_inlined(&mut self, call: InlinedCall) -> Option<Value> {
        if !returns_last(self.input) {
            let join = self.join_open(self.input.result);
            self.inlined = Some(InlinedCall { join: Some(join), ..call });
        }
        let ended = self.root_run();
        let call = self.inlined.expect("the body is a call's");
        let Some(mut join) = call.join else { return ended.map(|_| call.returned.unwrap_or(Value::NONE)) };
        if ended.is_some() {
            self.join_enter(&mut join, Value::NONE);
        }
        self.join_close(join)
    }

    /// A call through a function value, `call_value`'s row.
    pub(super) fn call_value(&mut self, _result: Shape, _callee: u32, _arguments: [u32; 2]) -> Option<Value> {
        harness::not_supported("P3")
    }

    /// A function's address as its value.
    pub(super) fn function_value(&mut self, _callee: u32) -> Option<Value> {
        harness::not_supported("P3")
    }
}

/// Whether nothing but the last statement of a function's block returns, with no `defer` to run before it does.
fn returns_last(input: &FunctionInput) -> bool {
    let body = &input.body;
    let leaves = |statement: &&Statement| matches!(statement, Statement::Return(_) | Statement::Defer { .. });
    let leaving = body.statements.iter().filter(leaves).count();
    let Some(root) = body.blocks.last() else { return true };
    let last = body.statements[root.statements[0] as usize..root.statements[1] as usize].last();
    leaving == 0 || (leaving == 1 && matches!(last, Some(Statement::Return(_))))
}
