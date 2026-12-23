//! Calls. The item "functions and calls" of P1a is this file's; functions as values and calls through them are P3's,
//! R-263.

use frontend::check::Shape;

use super::{Lowerer, ir_type};
use crate::ir::{SymbolKind, Value};

impl Lowerer<'_, '_> {
    /// A call of a nya or C function by its symbol, its arguments evaluated in written order, R-326, each scalar and
    /// pointer passed as itself and each aggregate as a value of its layout; one without bytes is evaluated and passes
    /// nothing.
    pub(super) fn call(&mut self, callee: u32, arguments: [u32; 2]) -> Option<Value> {
        let mut values = self.list(arguments)?;
        values.retain(|&value| value != Value::NONE);
        let input = self.input;
        let callee = input.callees[callee as usize];
        let result = ir_type(callee.result);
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

    /// A call through a function value, `call_value`'s row.
    pub(super) fn call_value(&mut self, _result: Shape, _callee: u32, _arguments: [u32; 2]) -> Option<Value> {
        harness::not_supported("P3")
    }

    /// A function's address as its value.
    pub(super) fn function_value(&mut self, _callee: u32) -> Option<Value> {
        harness::not_supported("P3")
    }
}
