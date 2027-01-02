//! Calls: of a function by its symbol, and through a function's value, R-263.

use std::collections::BTreeMap;

use frontend::check::{Convention, Conversion, Expression, FunctionInput, Shape, Statement};
use frontend::lang::Scalar;

use super::{InlinedCall, Lowerer, Storage, TWO_WORDS_BYTES_MAX, layouts_find};
use crate::ir::{Class, SymbolKind, Type, Value};

/// The two words of a function value.
#[derive(Clone, Copy)]
struct FunctionWords {
    code: Value,
    environment: Value,
}

/// The parts of a function value's layout, its code's address and its environment's.
const FUNCTION_CODE_PART: u32 = 0;
const FUNCTION_ENVIRONMENT_PART: u32 = 1;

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
        Some(match callee.convention {
            Convention::Nya => {
                let symbol = self.table.add(SymbolKind::Function, callee_symbol);
                self.builder.call(symbol, result, &values)
            }
            Convention::C => {
                let address = self.c_function_address(callee_symbol);
                self.builder.call_c(address, result, &values)
            }
            Convention::CVariadic { parameters } => {
                let address = self.c_function_address(callee_symbol);
                self.builder.call_c_variadic(address, result, parameters, &values)
            }
        })
    }

    /// Lowers a `return`'s operand that calls the function itself as a call in this frame's place, R-390, where the input
    /// says that it may be one and no deferred block waits; `false` when it is lowered as any other value.
    pub(super) fn self_tail_call(&mut self, value: u32) -> bool {
        let input = self.input;
        // The `return` of a body that stands in the place of its call ends no function.
        if self.inlined.is_some() || !self.cleanups.is_empty() {
            return false;
        }
        let Some(arguments) = input.self_tail_call_arguments(value) else { return false };
        // An argument that never returns ended the path.
        let Some(mut values) = self.list(arguments) else { return true };
        values.retain(|&value| value != Value::NONE);
        let symbol = self.table.add(SymbolKind::Function, input.symbol.as_bytes());
        self.builder.tail_call(symbol, &values);
        true
    }

    fn c_function_address(&mut self, name: &[u8]) -> Value {
        let symbol = self.table.add(SymbolKind::CFunction, name);
        self.builder.address(symbol)
    }

    /// Lowers the callee's body here, its parameters the call's arguments and its sites the call's, R-121.
    fn call_inlined(&mut self, callee: &'input FunctionInput, arguments: &[Value], site: u32) -> Option<Value> {
        let builder = &mut *self.builder;
        let layouts = layouts_find(callee, self.layouts_known, |layout| layout.add_to(builder));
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
            outer_expressions: Vec::new(),
            first_operand: None,
            deferred: self.deferred,
        };
        for (local, &argument) in arguments.iter().enumerate() {
            lowerer.local_define(local as u32, argument);
        }
        lowerer.context_define();
        let value = lowerer.body_inlined(call);
        self.deferred = lowerer.deferred;
        value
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

    /// A call through a function value, whose code and environment are read before the arguments are evaluated, R-326,
    /// or through a `c_fn`, the address of a C function, R-201.
    pub(super) fn call_value(&mut self, result: Shape, callee: u32, arguments: [u32; 2]) -> Option<Value> {
        if self.wanted_shape(callee) == Shape::Pointer {
            let address = self.expression(callee)?;
            let values = self.list(arguments)?;
            return Some(self.builder.call_c(address, self.ir_type(result), &values));
        }
        let FunctionWords { code, environment } = self.function_words(callee)?;
        let mut values = self.list(arguments)?;
        values.retain(|&value| value != Value::NONE);
        Some(self.builder.call_value(code, environment, self.ir_type(result), &values))
    }

    /// A value C wrote, with a trap `tag` where a `b8` in it is neither 0 nor 1, R-329.
    pub(super) fn value_from_c(&mut self, shape: Shape, value: u32, site: u32) -> Option<Value> {
        let value = self.expression(value)?;
        let outer = self.builder.site_set(site);
        let place = match shape {
            Shape::Aggregate(_) => value,
            Shape::Void | Shape::Never | Shape::Scalar(_) | Shape::Vector(_) | Shape::Pointer => {
                let value_type = self.ir_type(shape);
                let slot = self.builder.local(value_type);
                self.builder.store(value_type, slot, value);
                slot
            }
        };
        self.booleans_check(shape, place);
        self.builder.site_set(outer);
        Some(value)
    }

    /// Reads each `b8` at `place` as a value from outside. The members of a C union are read when one is taken out, since
    /// nothing here says which one C wrote.
    fn booleans_check(&mut self, shape: Shape, place: Value) {
        let input = self.input;
        match shape {
            Shape::Scalar(Scalar::B8) => {
                self.builder.load_validated(Type::class(Class::B8), place, &[(0, 1)]);
            }
            Shape::Aggregate(index) if !input.aggregates[index as usize].is_c_union() => {
                let parts = input.aggregate_parts(&input.aggregates[index as usize]);
                for (part, &(_, held)) in (0..).zip(parts) {
                    if matches!(held, Shape::Scalar(Scalar::B8) | Shape::Aggregate(_)) {
                        let held_place = self.builder.field(self.layouts[index as usize], place, part);
                        self.booleans_check(held, held_place);
                    }
                }
            }
            Shape::Void | Shape::Never | Shape::Scalar(_) | Shape::Vector(_) | Shape::Pointer | Shape::Aggregate(_) => {
            }
        }
    }

    /// The words of a function value: those of a closure written here as they are, so its call is a direct one, and
    /// any other's from memory.
    fn function_words(&mut self, callee: u32) -> Option<FunctionWords> {
        if let Expression::Closure { callee, environment } = self.input.body.expressions[callee as usize] {
            return self.closure_words(callee, environment);
        }
        let function_layout = self.ir_type(self.wanted_shape(callee));
        let function_place = self.function_place(callee)?;
        let [code, environment] = [FUNCTION_CODE_PART, FUNCTION_ENVIRONMENT_PART].map(|part| {
            let address = self.builder.field(function_layout, function_place, part);
            self.builder.load(Type::class(Class::Pointer), address)
        });
        Some(FunctionWords { code, environment })
    }

    fn closure_words(&mut self, callee: u32, environment: u32) -> Option<FunctionWords> {
        let input = self.input;
        let symbol = input.callee_symbol(&input.callees[callee as usize]).as_bytes();
        let symbol = self.table.add(SymbolKind::Function, symbol);
        let code = self.builder.address(symbol);
        let environment = self.expression(environment)?;
        Some(FunctionWords { code, environment })
    }

    /// The value of a literal with captures: its code's address and its environment's, R-053.
    pub(super) fn closure_value(&mut self, shape: Shape, callee: u32, environment: u32) -> Option<Value> {
        let words = self.closure_words(callee, environment)?;
        let function_layout = self.ir_type(shape);
        let slot = self.builder.local(function_layout);
        for (part, word) in [(FUNCTION_CODE_PART, words.code), (FUNCTION_ENVIRONMENT_PART, words.environment)] {
            let address = self.builder.field(function_layout, slot, part);
            self.builder.store(Type::class(Class::Pointer), address, word);
        }
        Some(self.builder.load(function_layout, slot))
    }

    /// Where the two words of a function value lie, which are read in place and not copied first.
    fn function_place(&mut self, callee: u32) -> Option<Value> {
        let input = self.input;
        match (input.body.expressions[callee as usize], input.conversions[callee as usize]) {
            (Expression::Read(place), Conversion::Same) => self.place_address(place),
            _ => self.expression(callee),
        }
    }

    /// The value of a named function or of a literal without captures, a constant: its code's address and no
    /// environment, R-053. A C function's code is that of the nya function that calls it.
    pub(super) fn function_value(&mut self, shape: Shape, callee: u32) -> Option<Value> {
        let input = self.input;
        let symbol = input.callee_symbol(&input.callees[callee as usize]).as_bytes();
        let symbol = self.table.add(SymbolKind::Function, symbol);
        let Shape::Aggregate(index) = shape else { panic!("a function value is an aggregate, not {shape:?}") };
        let layout = input.aggregates[index as usize];
        let (code_offset, _) = input.aggregate_parts(&layout)[FUNCTION_CODE_PART as usize];
        let zeros = [0; TWO_WORDS_BYTES_MAX];
        let words = &zeros[..layout.size as usize];
        Some(self.builder.constant(self.layouts[index as usize], words, &[(code_offset as u32, symbol)]))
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
