//! Lowering, COMPILER_SPEC, nya IR: a checked body to one `IrFunction`, written against the opcode table of
//! `ir/opcode.rs` and the checker's `FunctionInput` alone. Week 4 lowers what week 4 checks: integer and string
//! constants, field reads, calls of nya and C functions, the scalar intrinsics as their rows, and `return`. An
//! aggregate travels as the address of its bytes, a result too, which codegen copies into the caller's slot.

use std::collections::BTreeMap;

use frontend::check::{Expression, FunctionInput, Shape, Statement};
use frontend::lang::{Operation, Scalar};
use harness::log::Level;

use crate::ir::opcode::Opcode;
use crate::ir::{Class, FunctionBuilder, IrFunction, Module, SymbolIndex, SymbolKind, Symbols, Type, Value};

/// The machine class of a scalar.
pub fn class_of(scalar: Scalar) -> Class {
    match scalar {
        Scalar::B8 => Class::B8,
        Scalar::U8 => Class::U8,
        Scalar::U16 => Class::U16,
        Scalar::U32 => Class::U32,
        Scalar::U64 => Class::U64,
        Scalar::U128 => Class::U128,
        Scalar::S8 => Class::S8,
        Scalar::S16 => Class::S16,
        Scalar::S32 => Class::S32,
        Scalar::S64 => Class::S64,
        Scalar::S128 => Class::S128,
    }
}

/// The row an intrinsic's operation names, R-247: the row of its name in the opcode table, which a unit test holds.
pub const fn opcode_of(operation: Operation) -> Opcode {
    match operation {
        Operation::Add => Opcode::Add,
        Operation::Sub => Opcode::Sub,
        Operation::Mul => Opcode::Mul,
        Operation::Div => Opcode::Div,
        Operation::Rem => Opcode::Rem,
        Operation::And => Opcode::And,
        Operation::Or => Opcode::Or,
        Operation::Xor => Opcode::Xor,
        Operation::CompareEq => Opcode::CompareEq,
        Operation::CompareNe => Opcode::CompareNe,
        Operation::CompareLt => Opcode::CompareLt,
        Operation::CompareLe => Opcode::CompareLe,
        Operation::CompareGt => Opcode::CompareGt,
        Operation::CompareGe => Opcode::CompareGe,
        Operation::Convert => Opcode::Convert,
    }
}

/// A module's symbols, each kind and bytes added once.
#[derive(Default)]
pub struct SymbolTable {
    pub symbols: Symbols,
    known: BTreeMap<(u8, Vec<u8>), SymbolIndex>,
}

impl SymbolTable {
    pub fn add(&mut self, kind: SymbolKind, bytes: &[u8]) -> SymbolIndex {
        let key = (kind as u8, bytes.to_vec());
        if let Some(&index) = self.known.get(&key) {
            return index;
        }
        let index = self.symbols.add(kind, bytes);
        self.known.insert(key, index);
        index
    }
}

/// One module of `name` from its functions' inputs, in their order; `entry` the index of the root file's `main`.
pub fn module_lower(name: &str, inputs: &[FunctionInput], entry: Option<u32>) -> Module {
    let _span = harness::probe!("lower.module", inputs.len() as u64);
    let mut table = SymbolTable::default();
    let functions: Vec<IrFunction> = inputs.iter().map(|input| function_lower(input, &mut table)).collect();
    Module { name: name.to_owned(), symbols: table.symbols, functions, entry }
}

/// The IR hash of the function, which `function_code` answers, R-017.
pub fn function_hash(input: &FunctionInput) -> u128 {
    let mut table = SymbolTable::default();
    let function = function_lower(input, &mut table);
    function.hash(&table.symbols).0
}

/// Lowers one checked function, its symbols added to `table`.
pub fn function_lower(input: &FunctionInput, table: &mut SymbolTable) -> IrFunction {
    let _span = harness::probe!("lower");
    let symbol = table.add(SymbolKind::Function, input.symbol.as_bytes());
    let mut lowerer = Lowerer { input, table, builder: None, values: vec![None; input.body.expressions.len()] };
    let parameters: Vec<Type> = input.parameters.iter().map(|&parameter| ir_type(parameter)).collect();
    let mut builder = FunctionBuilder::new(symbol, &parameters, ir_type(input.result));
    for layout in &input.structs {
        let fields: Vec<(u64, Type)> =
            input.struct_fields(layout).iter().map(|&(offset, field)| (offset, ir_type(field))).collect();
        builder.layout_add(layout.size, layout.align, &fields);
    }
    lowerer.builder = Some(builder);
    let mut locals: Vec<Option<Value>> = vec![None; input.body.locals.len()];
    for (index, local) in locals.iter_mut().enumerate().take(input.parameters.len()) {
        *local = Some(lowerer.builder().parameter(index as u32));
    }
    let mut returned = false;
    for statement in &input.body.statements {
        match *statement {
            Statement::Let { local, value } => {
                let value = lowerer.expression(value, &locals);
                locals[local as usize] = Some(value);
            }
            Statement::Expression(expression) => {
                lowerer.expression(expression, &locals);
            }
            Statement::Return(value) => {
                let value = value.map(|value| lowerer.expression(value, &locals));
                lowerer.builder().return_value(value);
                returned = true;
                break;
            }
        }
    }
    if !returned {
        lowerer.builder().return_value(None);
    }
    let instructions = input.body.expressions.len() as u64;
    harness::log!(Level::Debug, "lower.function", text = &input.symbol);
    harness::counter!("lower.expressions", instructions);
    match lowerer.builder.take() {
        Some(builder) => builder.finish(),
        None => panic!("the lowering's builder is made before its body"),
    }
}

/// A shape's IR type: its class, or its struct's layout by its index in the input, which is its layout's index in the
/// function.
fn ir_type(shape: Shape) -> Type {
    match shape {
        Shape::Void => Type::VOID,
        Shape::Scalar(scalar) => Type::class(class_of(scalar)),
        Shape::Pointer => Type::class(Class::Pointer),
        Shape::Struct(index) => Type::layout(index),
    }
}

struct Lowerer<'input, 'table> {
    input: &'input FunctionInput,
    table: &'table mut SymbolTable,
    builder: Option<FunctionBuilder>,
    /// Each expression's value once lowered, so a value read twice is computed once.
    values: Vec<Option<Value>>,
}

impl Lowerer<'_, '_> {
    fn builder(&mut self) -> &mut FunctionBuilder {
        match self.builder.as_mut() {
            Some(builder) => builder,
            None => panic!("the lowering's builder is made before its body"),
        }
    }

    fn expression(&mut self, expression: u32, locals: &[Option<Value>]) -> Value {
        if let Some(value) = self.values[expression as usize] {
            return value;
        }
        let body = &self.input.body;
        let shape = self.input.shapes[expression as usize];
        let value = match body.expressions[expression as usize] {
            Expression::Error => panic!("an expression the checker refused reached the lowering"),
            Expression::Integer(index) => {
                let Some(class) = ir_type(shape).as_class() else {
                    panic!("an integer literal's type is no scalar class")
                };
                let bits = body.integers[index as usize];
                self.builder().integer(class, bits)
            }
            Expression::Text { start, end } => self.text(shape, start, end),
            Expression::Local(local) => match locals.get(local as usize).copied().flatten() {
                Some(value) => value,
                None => panic!("a local is read before its `let`"),
            },
            Expression::Field { object, index } => {
                let place = self.expression(object, locals);
                let object_type = ir_type(self.input.shapes[object as usize]);
                let field_place = self.builder().field(object_type, place, index);
                let field_type = ir_type(shape);
                if field_type.as_layout().is_some() {
                    field_place
                } else {
                    self.builder().load(field_type, field_place)
                }
            }
            Expression::Call { callee, arguments } => {
                let values: Vec<Value> = body
                    .list(arguments)
                    .to_vec()
                    .into_iter()
                    .map(|argument| self.expression(argument, locals))
                    .collect();
                let callee = self.input.callees[callee as usize];
                let result = ir_type(callee.result);
                let callee_symbol = self.input.callee_symbol(&callee).as_bytes();
                if callee.c {
                    let symbol = self.table.add(SymbolKind::CFunction, callee_symbol);
                    let address = self.builder().address(symbol);
                    self.builder().call_c(address, result, &values)
                } else {
                    let symbol = self.table.add(SymbolKind::Function, callee_symbol);
                    self.builder().call(symbol, result, &values)
                }
            }
            Expression::Intrinsic { intrinsic, arguments } => {
                let values: Vec<Value> = body
                    .list(arguments)
                    .to_vec()
                    .into_iter()
                    .map(|argument| self.expression(argument, locals))
                    .collect();
                let opcode = opcode_of(intrinsic.operation);
                match (intrinsic.operation, values.as_slice()) {
                    (Operation::Convert, [operand]) => {
                        self.builder().unary(Opcode::Convert, Type::class(class_of(intrinsic.target)), *operand)
                    }
                    (operation, [left, right]) if operation.is_compare() => {
                        let truth = self.builder().compare(opcode, *left, *right);
                        self.builder().unary(Opcode::Convert, Type::class(Class::B8), truth)
                    }
                    (_, [left, right]) => {
                        self.builder().binary(opcode, Type::class(class_of(intrinsic.operand)), *left, *right)
                    }
                    _ => panic!("the intrinsic `{}` has the wrong operand count", intrinsic.operation.name()),
                }
            }
        };
        self.values[expression as usize] = Some(value);
        value
    }

    /// A string literal: its bytes' address as `*u8`, or its `String` as a constant whose start field is a
    /// relocation to the bytes and whose count field holds their length, R-106.
    fn text(&mut self, shape: Shape, start: u32, end: u32) -> Value {
        let bytes = self.input.body.text[start as usize..end as usize].to_vec();
        let symbol = self.table.add(SymbolKind::Text, &bytes);
        let Shape::Struct(index) = shape else { return self.builder().address(symbol) };
        let layout = self.input.structs[index as usize];
        let mut constant = vec![0u8; layout.size as usize];
        let (start_offset, count_offset) = match self.input.struct_fields(&layout) {
            [(start, _), (count, _)] => (*start as u32, *count as usize),
            _ => panic!("a string literal's type is no `String` of two fields"),
        };
        constant[count_offset..count_offset + 8].copy_from_slice(&(bytes.len() as u64).to_le_bytes());
        self.builder().constant(Type::layout(index), &constant, &[(start_offset, symbol)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_has_its_row() {
        for &operation in Operation::ALL {
            assert_eq!(opcode_of(operation).row().name, operation.name());
        }
    }

    #[test]
    fn symbols_are_added_once() {
        let mut table = SymbolTable::default();
        let first = table.add(SymbolKind::Text, b"hello");
        assert_eq!(table.add(SymbolKind::Text, b"hello"), first);
        assert_ne!(table.add(SymbolKind::Function, b"hello"), first);
    }

    #[test]
    fn classes_follow_the_scalars() {
        for &scalar in Scalar::ALL {
            assert_eq!(class_of(scalar).bits(), scalar.bits(), "{scalar}");
            assert_eq!(class_of(scalar).is_signed(), scalar.is_signed(), "{scalar}");
        }
    }
}
