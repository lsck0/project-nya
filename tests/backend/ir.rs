//! `crates/backend/src/ir.rs`: the builder, the verifier's rules, the hash that reads no id value and the dump.

mod opcode;

use backend::ir::opcode::Opcode;
use backend::ir::{Class, Constant, FunctionBuilder, Layout, Module, SymbolKind, Symbols, Type, Value, module_verify};

use fuzz::generate_ir::{hello_module, string_constant, string_layout};

fn one_function(symbols: Symbols, function: backend::ir::IrFunction) -> Module {
    Module { name: "unit".to_owned(), symbols, functions: vec![function], entry: None }
}

/// A function `unit.f` built by `body`, which returns what the function returns.
fn function_module(
    parameters: &[Type],
    result: Type,
    body: impl FnOnce(&mut FunctionBuilder, &mut Symbols) -> Option<Value>,
) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.f");
    let mut builder = FunctionBuilder::new(symbol, parameters, result);
    let returned = body(&mut builder, &mut symbols);
    builder.return_value(returned);
    one_function(symbols, builder.finish())
}

fn rule_broken(module: &Module) -> String {
    module_verify(module).expect_err("the verifier rejects the module").rule
}

#[test]
fn hello_verifies() {
    assert_eq!(module_verify(&hello_module()), Ok(()));
}

#[test]
fn verifier_rejects_a_field_past_its_layout() {
    let module = function_module(&[], Type::VOID, |builder, symbols| {
        let text = symbols.add(SymbolKind::Text, b"x");
        let layout = string_layout(builder);
        let literal = string_constant(builder, layout, text, 1);
        builder.field(layout, literal, 2);
        None
    });
    assert!(rule_broken(&module).contains("field's index"));
}

#[test]
fn verifier_rejects_a_constant_of_the_wrong_size() {
    let module = function_module(&[], Type::VOID, |builder, _| {
        builder.constant(Type::class(Class::U32), &[1, 2], &[]);
        None
    });
    assert!(rule_broken(&module).contains("exactly its type's bytes"));
}

#[test]
fn verifier_rejects_a_relocation_naming_a_nya_function() {
    let module = function_module(&[], Type::VOID, |builder, symbols| {
        let other = symbols.add(SymbolKind::Function, b"unit.other");
        builder.address(other);
        None
    });
    assert!(rule_broken(&module).contains("string literal or a C function"));
}

#[test]
fn verifier_rejects_mixed_operand_classes() {
    let module = function_module(&[Type::class(Class::U32), Type::class(Class::U64)], Type::VOID, |builder, _| {
        let (left, right) = (builder.parameter(0), builder.parameter(1));
        builder.binary(Opcode::AddWrap, Type::class(Class::U32), left, right);
        None
    });
    assert!(rule_broken(&module).contains("both operands"));
}

#[test]
fn verifier_rejects_a_b1_parameter_and_an_aggregate_result_returned_empty() {
    let module = function_module(&[Type::class(Class::B1)], Type::VOID, |_, _| None);
    assert!(rule_broken(&module).contains("parameter"));
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.f");
    let mut builder = FunctionBuilder::new(symbol, &[], Type::layout(0));
    string_layout(&mut builder);
    builder.return_value(None);
    assert!(rule_broken(&one_function(symbols, builder.finish())).contains("the function's result type"));
}

#[test]
fn verifier_accepts_an_aggregate_result_returned_by_its_layout() {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.f");
    let mut builder = FunctionBuilder::new(symbol, &[Type::layout(0)], Type::layout(0));
    string_layout(&mut builder);
    let text = builder.parameter(0);
    builder.return_value(Some(text));
    assert_eq!(module_verify(&one_function(symbols, builder.finish())), Ok(()));
}

#[test]
fn verifier_rejects_a_call_unlike_its_definition() {
    let mut module = hello_module();
    let main = &mut module.functions[0];
    let call = main.instructions.iter().position(|instruction| instruction.opcode == Opcode::Call).expect("a call");
    main.instructions[call].type_word = Type::class(Class::U32);
    assert!(rule_broken(&module).contains("callee's definition"));
}

/// Hello with its `main` rebuilt by `argument`, which makes the one value `main` passes to `io.print_line`.
fn hello_passing(argument: impl FnOnce(&mut FunctionBuilder) -> Value) -> Module {
    let mut module = hello_module();
    let main = module.functions[0].symbol;
    let print_line = module.functions[1].symbol;
    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let value = argument(&mut builder);
    builder.call(print_line, Type::VOID, &[value]);
    builder.return_value(None);
    module.functions[0] = builder.finish();
    module
}

#[test]
fn verifier_rejects_a_ptr_where_the_definition_takes_an_aggregate() {
    let module = hello_passing(|builder| builder.constant(Type::class(Class::Pointer), &[0; 8], &[]));
    assert!(rule_broken(&module).contains("an aggregate by layout"));
}

#[test]
fn verifier_rejects_an_aggregate_of_another_layout_for_a_string_parameter() {
    let module = hello_passing(|builder| {
        let tuple = builder.layout_add(2, 1, &[(0, Type::class(Class::U8)), (1, Type::class(Class::B1))]);
        let one = builder.integer(Class::U8, 1);
        builder.binary(Opcode::AddOverflow, tuple, one, one)
    });
    assert!(rule_broken(&module).contains("an aggregate by layout"));
}

#[test]
fn verifier_accepts_an_equal_layout_at_another_index() {
    let module = hello_passing(|builder| {
        builder.layout_add(2, 1, &[(0, Type::class(Class::U8)), (1, Type::class(Class::B1))]);
        let layout = string_layout(builder);
        let hello_text = backend::ir::SymbolIndex(3);
        string_constant(builder, layout, hello_text, 12)
    });
    assert_eq!(module_verify(&module), Ok(()));
}

#[test]
fn verifier_rejects_symbols_llvm_keeps_for_intrinsics() {
    let nya = function_module(&[], Type::VOID, |builder, symbols| {
        let callee = symbols.add(SymbolKind::Function, b"llvm.trap");
        builder.call(callee, Type::VOID, &[]);
        None
    });
    assert!(rule_broken(&nya).contains("`llvm.`"));
    let c = function_module(&[], Type::VOID, |builder, symbols| {
        let intrinsic = symbols.add(SymbolKind::CFunction, b"llvm.uadd.with.overflow.i8");
        let address = builder.address(intrinsic);
        builder.call_c(address, Type::VOID, &[]);
        None
    });
    assert!(rule_broken(&c).contains("`llvm.`"));
}

#[test]
fn verifier_rejects_two_signatures_for_one_undefined_callee() {
    let module = function_module(&[Type::class(Class::U8)], Type::VOID, |builder, symbols| {
        let callee = symbols.add(SymbolKind::Function, b"other.g");
        let argument = builder.parameter(0);
        builder.call(callee, Type::VOID, &[argument]);
        builder.call(callee, Type::VOID, &[]);
        None
    });
    assert!(rule_broken(&module).contains("one signature"));
}

#[test]
fn verifier_rejects_an_entry_with_parameters_and_a_nya_main() {
    let mut module = function_module(&[Type::class(Class::U8)], Type::VOID, |_, _| None);
    module.entry = Some(0);
    assert!(rule_broken(&module).contains("entry"));
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"main");
    let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
    builder.return_value(None);
    let mut module = one_function(symbols, builder.finish());
    module.entry = Some(0);
    assert!(rule_broken(&module).contains("`main`"));
}

#[test]
fn verifier_rejects_a_module_name_no_object_file_takes() {
    let mut module = hello_module();
    module.name = "../escape".to_owned();
    assert!(rule_broken(&module).contains("module name"));
}

#[test]
fn verifier_rejects_text_that_is_not_utf8() {
    let mut module = hello_module();
    module.symbols.add(SymbolKind::Text, &[0xff, 0xfe]);
    assert!(rule_broken(&module).contains("UTF-8"));
}

#[test]
fn verifier_rejects_a_narrowing_convert_wrap_that_widens() {
    let module = function_module(&[Type::class(Class::U8)], Type::VOID, |builder, _| {
        let value = builder.parameter(0);
        builder.unary(Opcode::ConvertWrap, Type::class(Class::U32), value);
        None
    });
    assert!(rule_broken(&module).contains("narrower"));
}

#[test]
fn verifier_rejects_ordered_compare_of_pointers() {
    let module = function_module(&[Type::class(Class::Pointer)], Type::VOID, |builder, _| {
        let pointer = builder.parameter(0);
        builder.compare(Opcode::CompareLt, pointer, pointer);
        None
    });
    assert!(rule_broken(&module).contains("ordered compare"));
}

#[test]
fn hash_is_equal_for_equal_ir_and_differs_for_a_changed_constant() {
    let (first, second) = (hello_module(), hello_module());
    let hash = |module: &Module, index: usize| module.functions[index].hash(&module.symbols);
    assert_eq!(hash(&first, 0), hash(&second, 0));
    assert_eq!(hash(&first, 1), hash(&second, 1));
    assert_ne!(hash(&first, 0), hash(&first, 1));
    let mut changed = hello_module();
    let text_symbol = changed.symbols.add(SymbolKind::Text, b"hello, there");
    let main = &mut changed.functions[0];
    let record = main.instructions[0].operands[0] as usize;
    let relocation_symbol = record + 2 + 4 + 1;
    main.extra[relocation_symbol] = text_symbol.0;
    assert_eq!(module_verify(&changed), Ok(()));
    assert_ne!(hash(&changed, 0), hash(&first, 0));
}

#[test]
fn hash_reads_layout_contents_not_indices() {
    let build = |padding_layouts: u32| {
        function_module(&[], Type::VOID, |builder, symbols| {
            for _ in 0..padding_layouts {
                builder.layout_add(8, 8, &[(0, Type::class(Class::U64))]);
            }
            let text = symbols.add(SymbolKind::Text, b"x");
            let layout = string_layout(builder);
            string_constant(builder, layout, text, 1);
            None
        })
    };
    let (plain, padded) = (build(0), build(2));
    assert_eq!(plain.functions[0].hash(&plain.symbols), padded.functions[0].hash(&padded.symbols));
}

#[test]
fn dump_has_one_item_per_instruction() {
    let module = hello_module();
    let items = module.items();
    let count: usize = module.functions.iter().map(|function| function.instructions.len()).sum();
    assert_eq!(items.len(), count);
    assert!(items.iter().any(|item| item.line() == "hello.main call void io.print_line(%0)"), "{items:?}");
    let fields = items[0].fields();
    assert_eq!(fields["function"], "hello.main");
    assert_eq!(fields["opcode"], "const");
}

#[test]
fn verifier_rejects_a_c_function_sharing_a_nya_symbol_or_the_c_main() {
    let mut module = hello_module();
    module.symbols.add(SymbolKind::CFunction, b"io.print_line");
    assert!(rule_broken(&module).contains("share the symbol `io.print_line`"));
    let mut module = hello_module();
    module.symbols.add(SymbolKind::CFunction, b"main");
    assert!(rule_broken(&module).contains("`main`"));
    let mut module = hello_module();
    module.symbols.add(SymbolKind::Function, b"main");
    assert!(rule_broken(&module).contains("`main`"));
    let mut module = hello_module();
    module.entry = None;
    module.symbols.add(SymbolKind::CFunction, b"main");
    assert_eq!(module_verify(&module), Ok(()), "without an entry no C main is emitted");
}

#[test]
fn verifier_rejects_a_module_name_a_split_part_could_take() {
    let mut module = hello_module();
    module.name = "hello.0".to_owned();
    assert!(rule_broken(&module).contains("module name"));
}

#[test]
fn verifier_rejects_b8_in_a_bitwise_row() {
    for opcode in [Opcode::And, Opcode::Not] {
        let module = function_module(&[Type::class(Class::B8)], Type::VOID, |builder, _| {
            let value = builder.parameter(0);
            if opcode == Opcode::Not {
                builder.unary(opcode, Type::class(Class::B8), value);
            } else {
                builder.binary(opcode, Type::class(Class::B8), value, value);
            }
            None
        });
        assert!(rule_broken(&module).contains("b1"), "{opcode}");
    }
    let module = function_module(&[Type::class(Class::U8)], Type::VOID, |builder, _| {
        let value = builder.parameter(0);
        let bit = builder.compare(Opcode::CompareEq, value, value);
        let inverted = builder.unary(Opcode::Not, Type::class(Class::B1), bit);
        builder.binary(Opcode::Xor, Type::class(Class::B1), bit, inverted);
        None
    });
    assert_eq!(module_verify(&module), Ok(()));
}

#[test]
fn field_past_the_index_space_is_none() {
    let module = function_module(&[], Type::VOID, |_, _| None);
    let layout = Layout { size: 16, align: 8, fields_start: u32::MAX - 1, field_count: 4 };
    assert_eq!(module.functions[0].field(&layout, 3), None);
    let mut function = module.functions[0].clone();
    function.layouts.push(layout);
    let module = one_function(module.symbols, function);
    assert!(rule_broken(&module).contains("outside extra"));
}

#[test]
fn hash_is_total_over_ir_the_verifier_rejects() {
    let mut module = function_module(&[Type::class(Class::U8)], Type::VOID, |builder, _| {
        let place = builder.parameter(0);
        builder.field(Type::layout(0), place, 0);
        None
    });
    let function = &mut module.functions[0];
    let fields_start = function.extra.len() as u32;
    function.extra.extend([0, 0, Type::layout(0).0]);
    function.layouts.push(Layout { size: 8, align: 8, fields_start, field_count: 1 });
    function.blocks[0].arguments_start = u32::MAX;
    function.blocks[0].argument_count = 3;
    let hash = function.hash(&module.symbols);
    assert_eq!(hash, function.hash(&module.symbols));
    assert!(module_verify(&module).is_err());
}

#[test]
fn constant_with_more_words_than_its_count_reads_only_its_count() {
    let constant = Constant { byte_count: 2, words: &[0x0403_0201, 0x0807_0605], relocations: &[] };
    assert_eq!(constant.chunks().map(|(_, used)| used).collect::<Vec<_>>(), [2, 0]);
    assert_eq!(constant.bytes().collect::<Vec<_>>(), [1, 2]);
    assert_eq!(constant.byte(2), None);
}
