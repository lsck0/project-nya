//! `crates/backend/src/ir.rs`: the builder, the verifier's rules, the hash that reads no id value and the dump.

pub(crate) mod frame;
mod opcode;
pub(crate) mod rows;
mod stream;

use backend::ir::opcode::{AtomicOperation, MemoryOrdering, Opcode, TrapKind};
use backend::ir::{
    Class, Constant, ConstantDefinition, DataRelocation, Field, FunctionBuilder, Layout, Module, SymbolIndex,
    SymbolKind, Symbols, Type, Value, module_verify,
};

use frontend::layout::FRAME_BYTES_MAX;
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
fn verifier_takes_a_function_value_and_rejects_a_relocation_to_no_symbol() {
    let module = |other: u32| {
        function_module(&[], Type::VOID, |builder, symbols| {
            symbols.add(SymbolKind::Function, b"unit.other");
            let value = builder.address(SymbolIndex(other));
            builder.call_value(value, value, Type::VOID, &[]);
            None
        })
    };
    assert_eq!(module_verify(&module(1)), Ok(()));
    assert!(rule_broken(&module(2)).contains("a nya function"));
}

/// `unit.f(u8) -> u8` of one diamond: the entry branches to `then` and `otherwise`, both jump to the join, which
/// returns what `body` picks from the parameter and the value `then` made.
fn diamond(
    passed: impl FnOnce(&mut FunctionBuilder, Value, Value, u32),
    returned: impl Fn(Value, Value) -> Value,
) -> Module {
    let u8_type = Type::class(Class::U8);
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.f");
    let mut builder = FunctionBuilder::new(symbol, &[u8_type], u8_type);
    let parameter = builder.parameter(0);
    let (then, otherwise, join) = (builder.label(), builder.label(), builder.label());
    let equal = builder.compare(Opcode::Equal, parameter, parameter);
    builder.branch(equal, (then.block(), &[]), (otherwise.block(), &[]));
    builder.label_begin(then, &[]);
    let made = builder.binary(Opcode::AddWrap, u8_type, parameter, parameter);
    passed(&mut builder, parameter, made, join.block());
    builder.label_begin(otherwise, &[]);
    builder.jump(join.block(), &[parameter]);
    builder.label_begin(join, &[u8_type]);
    builder.return_value(Some(returned(builder.argument(0), made)));
    one_function(symbols, builder.finish())
}

#[test]
fn verifier_takes_a_join_and_rejects_a_value_that_does_not_dominate_it() {
    let joined = diamond(|builder, _, made, join| builder.jump(join, &[made]), |argument, _| argument);
    assert_eq!(module_verify(&joined), Ok(()));
    let undominated = diamond(|builder, _, made, join| builder.jump(join, &[made]), |_, made| made);
    assert!(rule_broken(&undominated).contains("no value defined before it"));
}

#[test]
fn verifier_holds_each_edge_to_its_blocks_arguments() {
    let short = diamond(|builder, _, _, join| builder.jump(join, &[]), |argument, _| argument);
    assert!(rule_broken(&short).contains("one value for each argument"));
    let mistyped = diamond(
        |builder, _, _, join| {
            let wide = builder.integer(Class::U16, 1);
            builder.jump(join, &[wide]);
        },
        |argument, _| argument,
    );
    assert!(rule_broken(&mistyped).contains("block's argument types"));
    let entered = diamond(|builder, parameter, _, _| builder.jump(0, &[parameter]), |argument, _| argument);
    assert!(rule_broken(&entered).contains("other than the entry"));
    let missing = diamond(|builder, _, _, _| builder.jump(9, &[]), |argument, _| argument);
    assert!(rule_broken(&missing).contains("other than the entry"));
}

#[test]
fn verifier_rejects_a_terminator_inside_a_block_and_a_trap_without_a_kind() {
    let ended = diamond(
        |builder, _, made, join| {
            builder.jump(join, &[made]);
            builder.jump(join, &[made]);
        },
        |argument, _| argument,
    );
    assert!(rule_broken(&ended).contains("one terminator"));
    let mut trapping = diamond(|builder, _, _, _| builder.trap(TrapKind::Limit, None), |argument, _| argument);
    assert_eq!(module_verify(&trapping), Ok(()));
    let function = &mut trapping.functions[0];
    let trap = function.instructions.iter().find(|item| item.opcode == Opcode::Trap).expect("the trap is written");
    let record = trap.operands[1] as usize;
    function.extra[record] = 99;
    assert!(rule_broken(&trapping).contains("names a trap kind"));
}

#[test]
fn verifier_rejects_two_cases_of_one_value_and_a_case_past_the_class() {
    let switching = |first: u128, second: u128| {
        diamond(
            |builder, parameter, made, join| {
                let cases = [(first, join, &[made][..]), (second, join, &[parameter][..])];
                builder.switch(parameter, (join, &[made]), &cases);
            },
            |argument, _| argument,
        )
    };
    assert_eq!(module_verify(&switching(1, 255)), Ok(()));
    assert!(rule_broken(&switching(4, 4)).contains("another value"));
    assert!(rule_broken(&switching(4, 256)).contains("another value"));
}

#[test]
fn verifier_holds_places_and_their_types() {
    let wrong_store = function_module(&[Type::class(Class::U8)], Type::VOID, |builder, _| {
        let value = builder.parameter(0);
        let slot = builder.local(Type::class(Class::U16));
        builder.store(Type::class(Class::U16), slot, value);
        None
    });
    assert!(rule_broken(&wrong_store).contains("stored value"));
    let scalar_copy = function_module(&[], Type::VOID, |builder, _| {
        let slot = builder.local(Type::class(Class::U16));
        builder.copy(Type::class(Class::U16), slot, slot);
        None
    });
    assert!(rule_broken(&scalar_copy).contains("a scalar is a store"));
    let narrow_index = function_module(&[Type::class(Class::U8)], Type::VOID, |builder, _| {
        let index = builder.parameter(0);
        let slot = builder.local(Type::class(Class::U16));
        builder.element(Type::class(Class::U16), slot, index);
        None
    });
    assert!(rule_broken(&narrow_index).contains("index is a u64"));
}

#[test]
fn verifier_holds_the_stack_slots_to_the_largest_frame() {
    let slots = |sizes: &[u64]| {
        function_module(&[], Type::VOID, |builder, _| {
            let mut locals = Vec::new();
            for &size in sizes {
                let held = builder.layout_add(size, 8, &[]);
                locals.push((held, builder.local(held)));
            }
            builder.local(Type::class(Class::U8));
            // Each is written and needed until the last, so none shares a slot.
            for _ in 0..2 {
                locals.iter().for_each(|&(held, local)| builder.copy(held, local, local));
            }
            None
        })
    };
    let whole = FRAME_BYTES_MAX - 7;
    assert_eq!(slots(&[whole - 8, 0]).functions[0].frame_bytes(), whole - 7);
    assert_eq!(module_verify(&slots(&[whole - 8])), Ok(()));
    for sizes in [&[whole + 8][..], &[whole - 8, 16], &[1 << 60; 20]] {
        assert!(rule_broken(&slots(sizes)).contains("stack slots"), "{sizes:?}");
    }
    assert_eq!(slots(&[1 << 60; 20]).functions[0].frame_bytes(), u64::MAX, "the sum never wraps");
}

/// The hash reads a site's offset in its declaration, never its line, and the verifier holds a site to an
/// instruction that checks.
#[test]
fn sites_are_hashed_by_offset_alone_and_placed_in_their_file() {
    let build = |offset: u32| {
        function_module(&[Type::class(Class::U8)], Type::VOID, |builder, _| {
            let value = builder.parameter(0);
            builder.site_set(offset);
            builder.compare(Opcode::Equal, value, value);
            builder.binary(Opcode::Add, Type::class(Class::U8), value, value);
            builder.site_set(backend::ir::SITE_NONE);
            builder.binary(Opcode::Add, Type::class(Class::U8), value, value);
            None
        })
    };
    let (first, mut placed) = (build(7), build(7));
    let path = placed.symbols.add(SymbolKind::Text, b"main.nl");
    placed.functions[0].sites_place(path, |offset| (offset + 1, 2));
    assert_eq!(module_verify(&placed), Ok(()));
    let site = placed.functions[0].site(1).expect("the checked add has a site");
    assert_eq!((site.offset, site.line, site.column), (7, 8, 2));
    assert_eq!((first.functions[0].sites.len(), first.functions[0].site(2)), (1, None));
    let hash = |module: &Module| module.functions[0].hash(&module.symbols);
    assert_eq!(hash(&first), hash(&placed));
    assert_ne!(hash(&first), hash(&build(8)));
    placed.functions[0].sites[0].instruction = 0;
    assert!(rule_broken(&placed).contains("each site"));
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
fn verifier_accepts_an_aggregate_loaded_from_a_place_and_rejects_the_place_itself() {
    for loaded in [true, false] {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let mut builder = FunctionBuilder::new(symbol, &[Type::layout(0)], Type::layout(0));
        let layout = string_layout(&mut builder);
        let slot = builder.local(layout);
        let text = builder.parameter(0);
        builder.copy(layout, slot, text);
        let returned = if loaded { builder.load(layout, slot) } else { slot };
        builder.return_value(Some(returned));
        let module = one_function(symbols, builder.finish());
        match loaded {
            true => assert_eq!(module_verify(&module), Ok(())),
            false => assert!(rule_broken(&module).contains("the function's result type")),
        }
    }
}

#[test]
fn verifier_rejects_an_aggregate_argument_of_a_block_past_the_entry() {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.f");
    let mut builder = FunctionBuilder::new(symbol, &[Type::layout(0)], Type::VOID);
    let layout = string_layout(&mut builder);
    let next = builder.label();
    let text = builder.parameter(0);
    builder.jump(next.block(), &[text]);
    builder.label_begin(next, &[layout]);
    builder.return_value(None);
    assert!(rule_broken(&one_function(symbols, builder.finish())).contains("block 1's argument is a scalar"));
}

#[test]
fn verifier_rejects_a_call_unlike_its_definition() {
    let mut module = hello_module();
    let main = &mut module.functions[0];
    let call = main.instructions.iter().position(|instruction| instruction.opcode == Opcode::Call).expect("a call");
    main.instructions[call].type_word = Type::class(Class::U32);
    assert!(rule_broken(&module).contains("callee's definition"));
}

/// Hello with its `main` rebuilt by `argument`, which makes the one value `main` passes to `io.println`.
fn hello_passing(argument: impl FnOnce(&mut FunctionBuilder) -> Value) -> Module {
    let mut module = hello_module();
    let main = module.functions[0].symbol;
    let println = module.functions[1].symbol;
    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let value = argument(&mut builder);
    builder.call(println, Type::VOID, &[value]);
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
fn verifier_rejects_two_signatures_for_one_undefined_name_at_two_symbol_indices() {
    let module = function_module(&[], Type::VOID, |builder, symbols| {
        let (first, second) =
            (symbols.add(SymbolKind::Function, b"other.g"), symbols.add(SymbolKind::Function, b"other.g"));
        let argument = builder.integer(Class::U64, 1);
        builder.call(first, Type::VOID, &[argument]);
        builder.call(second, Type::VOID, &[]);
        None
    });
    assert!(rule_broken(&module).contains("one signature"));
}

/// A store or a copy at an aggregate's value stays within the layout, on either side of a copy.
#[test]
fn verifier_rejects_a_store_or_a_copy_past_the_aggregate_it_touches() {
    let copy = |to: usize, from: usize| {
        function_module(&[], Type::VOID, |builder, _| {
            let aggregates = [1, 2].map(|count: u64| {
                let fields: Vec<(u64, Type)> = (0..count).map(|index| (index * 8, Type::class(Class::U64))).collect();
                let layout = builder.layout_add(count * 8, 8, &fields);
                (layout, builder.constant(layout, &vec![0; count as usize * 8], &[]))
            });
            builder.copy(aggregates[1].0, aggregates[to].1, aggregates[from].1);
            None
        })
    };
    assert!(rule_broken(&copy(1, 0)).contains("size and alignment"), "a copy past its source");
    assert!(rule_broken(&copy(0, 1)).contains("size and alignment"), "a copy past its destination");
    assert_eq!(module_verify(&copy(1, 1)), Ok(()));
    let store = |held: Class| {
        function_module(&[], Type::VOID, |builder, _| {
            let layout = builder.layout_add(u64::from(held.bytes()), held.bytes(), &[(0, Type::class(held))]);
            let aggregate = builder.constant(layout, &vec![0; held.bytes() as usize], &[]);
            let value = builder.integer(Class::U64, 1);
            builder.store(Type::class(Class::U64), aggregate, value);
            None
        })
    };
    assert!(rule_broken(&store(Class::U8)).contains("size and alignment"));
    assert_eq!(module_verify(&store(Class::U64)), Ok(()));
}

/// Writes one atomic over a place and a value of a class.
type AtomicRow = fn(&mut FunctionBuilder, Value, Value, Class, MemoryOrdering);

/// An atomic at an aggregate's value stays within the layout, R-333, as a load and a store do.
#[test]
fn verifier_rejects_an_atomic_wider_than_the_aggregate_it_touches() {
    let wide = Class::U64;
    let ordering = MemoryOrdering::Sequential;
    let rows: [AtomicRow; 4] = [
        |builder, place, _, wide, ordering| {
            builder.atomic_load(wide, place, ordering);
        },
        |builder, place, value, wide, ordering| builder.atomic_store(wide, place, value, ordering),
        |builder, place, value, wide, ordering| {
            builder.atomic_rmw(AtomicOperation::Add, wide, place, value, ordering);
        },
        |builder, place, value, wide, ordering| {
            let pair = builder.layout_add(16, 8, &[(0, Type::class(wide)), (8, Type::class(Class::B1))]);
            builder.compare_exchange(Opcode::CompareExchange, pair, place, [value, value], [ordering, ordering]);
        },
    ];
    for (index, row) in rows.into_iter().enumerate() {
        let module = |held: Class| {
            function_module(&[], Type::VOID, |builder, _| {
                let layout = builder.layout_add(u64::from(held.bytes()), held.bytes(), &[(0, Type::class(held))]);
                let aggregate = builder.constant(layout, &vec![0; held.bytes() as usize], &[]);
                let value = builder.integer(Class::U64, 1);
                row(builder, aggregate, value, wide, ordering);
                None
            })
        };
        assert!(rule_broken(&module(Class::U32)).contains("size and alignment"), "row {index}");
        assert_eq!(module_verify(&module(Class::U64)), Ok(()), "row {index}");
    }
}

/// A module that loads `class` straight from a constant of a layout holding one `held`.
fn aggregate_load(held: Class, class: Class) -> Module {
    function_module(&[], Type::VOID, |builder, _| {
        let layout = builder.layout_add(u64::from(held.bytes()), held.bytes(), &[(0, Type::class(held))]);
        let aggregate = builder.constant(layout, &vec![0; held.bytes() as usize], &[]);
        builder.load(Type::class(class), aggregate);
        None
    })
}

#[test]
fn verifier_rejects_a_load_wider_than_the_aggregate_it_reads() {
    assert!(rule_broken(&aggregate_load(Class::U8, Class::U64)).contains("size and alignment"));
    assert_eq!(module_verify(&aggregate_load(Class::U64, Class::U64)), Ok(()));
    let packed = function_module(&[], Type::VOID, |builder, _| {
        let fields: Vec<(u64, Type)> = (0..8).map(|offset| (offset, Type::class(Class::U8))).collect();
        let layout = builder.layout_add(8, 1, &fields);
        let aggregate = builder.constant(layout, &[0; 8], &[]);
        builder.load(Type::class(Class::U64), aggregate);
        None
    });
    assert!(rule_broken(&packed).contains("size and alignment"), "eight bytes aligned to one hold no aligned u64");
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
    assert!(rule_broken(&module).contains("no wider"));
}

#[test]
fn verifier_rejects_ordered_compare_of_pointers() {
    let module = function_module(&[Type::class(Class::Pointer)], Type::VOID, |builder, _| {
        let pointer = builder.parameter(0);
        builder.compare(Opcode::CompareLess, pointer, pointer);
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

/// Two functions of equal instruction counts whose words after the first call are the same when read as a list and as
/// instructions: one passes three arguments and calls `write` with one, the other none and `write` with four.
#[test]
fn hash_tells_a_calls_arguments_from_the_instruction_after_it() {
    let build = |arguments_in_the_first_call: bool| {
        function_module(&[], Type::VOID, |builder, symbols| {
            let write = symbols.add(SymbolKind::CFunction, b"write");
            let callee = symbols.add(SymbolKind::Function, b"other.g");
            let address = builder.address(write);
            let constants: Vec<Value> = std::iter::once(address)
                .chain((1..Opcode::ALL.len() as u128).map(|value| builder.integer(Class::U8, value)))
                .collect();
            let shared = [constants[Opcode::CallC as usize], constants[Class::S64 as usize], address];
            let (nya, c) = if arguments_in_the_first_call {
                (shared.to_vec(), vec![constants[1]])
            } else {
                (Vec::new(), [&shared[..], &[constants[1]]].concat())
            };
            builder.call(callee, Type::VOID, &nya);
            builder.call_c(address, Type::class(Class::S64), &c);
            None
        })
    };
    let (first, second) = (build(true), build(false));
    assert_eq!((module_verify(&first), module_verify(&second)), (Ok(()), Ok(())));
    assert_ne!(first.functions[0].hash(&first.symbols), second.functions[0].hash(&second.symbols));
}

/// Two functions that write the same words but for a count: a constant with two relocations, whose offsets and symbols
/// the other's words give as two more instructions. The verifier rejects both, since those operands name no value and
/// the first's block counts the second's instructions, but only the relocation count tells them apart.
#[test]
fn hash_tells_a_constants_relocations_from_the_instructions_after_it() {
    let build = |relocated: bool| {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let empty = symbols.add(SymbolKind::Text, b"");
        let named = symbols.add(SymbolKind::Text, &[0, 0, Class::U8 as u8, 0, 0, 0]);
        let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
        let pointer = Type::class(Class::Pointer);
        let layout = builder.layout_add(24, 8, &[(0, Type::class(Class::U64)), (8, pointer), (16, pointer)]);
        if relocated {
            builder.constant(layout, &[0; 24], &[(Opcode::SubtractOverflow as u32, empty), (16, named)]);
        } else {
            builder.constant(layout, &[0; 24], &[]);
            // The kind and the length of the empty text, one byte into the words, shift those of the pair after it.
            let text = SymbolKind::Text as u32;
            builder.instruction_push(Opcode::SubtractOverflow, Type(text), [16 << 8, text << 8 | 6 << 16]);
            builder.instruction_push(Opcode::Const, Type::class(Class::U8), [Value::NONE.0; 2]);
        }
        let mut function = builder.finish();
        function.blocks[0].instruction_count = 3;
        function.hash(&symbols)
    };
    assert_eq!(Opcode::SubtractOverflow as u32, 8, "the first relocated slot's offset reads as this opcode");
    assert_ne!(build(true), build(false));
}

/// Two functions that write the same words but for the count of their blocks: an instruction of the one is the header
/// of the other's second block. The verifier rejects both, a function being one block until P1a.
#[test]
fn hash_tells_a_block_from_the_instructions_after_it() {
    let build = |second_block: bool| {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.f");
        let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
        if second_block {
            builder.block_begin(&[]);
        } else {
            builder.instruction_push(Opcode::Const, Type::class(Class::U8), [Value::NONE.0; 2]);
        }
        let mut function = builder.finish();
        function.blocks[0].instruction_count = 0;
        if let Some(block) = function.blocks.get_mut(1) {
            block.instruction_count = Class::U8 as u32;
        }
        function.hash(&symbols)
    };
    assert_ne!(build(true), build(false));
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
    assert!(items.iter().any(|item| item.line() == "hello.main call void io.println(%0)"), "{items:?}");
    let fields = items[0].fields();
    assert_eq!(fields["function"], "hello.main");
    assert_eq!(fields["opcode"], "const");
}

#[test]
fn verifier_rejects_a_c_function_sharing_a_nya_symbol_or_the_c_main() {
    let mut module = hello_module();
    module.symbols.add(SymbolKind::CFunction, b"io.println");
    assert!(rule_broken(&module).contains("share the symbol `io.println`"));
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
    for opcode in [Opcode::BitAnd, Opcode::BitNot] {
        let module = function_module(&[Type::class(Class::B8)], Type::VOID, |builder, _| {
            let value = builder.parameter(0);
            if opcode == Opcode::BitNot {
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
        let bit = builder.compare(Opcode::Equal, value, value);
        let inverted = builder.unary(Opcode::BitNot, Type::class(Class::B1), bit);
        builder.binary(Opcode::BitXor, Type::class(Class::B1), bit, inverted);
        None
    });
    assert_eq!(module_verify(&module), Ok(()));
}

#[test]
fn field_past_the_index_space_is_none() {
    let module = function_module(&[], Type::VOID, |_, _| None);
    let layout = Layout { size: 16, align: 8, fields_start: u32::MAX - 1, field_count: 4, is_union: false };
    assert_eq!(module.functions[0].field(&layout, 3), None);
    let mut function = module.functions[0].clone();
    function.layouts.push(layout);
    let module = one_function(module.symbols, function);
    assert!(rule_broken(&module).contains("outside extra"));
}

/// The verifier hashes every layout before it checks one, so a corrupt count of fields ends at the first field `extra`
/// does not hold: walking all of them took over a minute.
#[test]
fn a_layouts_missing_fields_are_read_once() {
    let module = function_module(&[], Type::VOID, |_, _| None);
    let mut function = module.functions[0].clone();
    let layout = Layout { size: 16, align: 8, fields_start: u32::MAX - 1, field_count: u32::MAX, is_union: false };
    function.layouts.extend([layout; 256]);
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
    function.extra.extend([0, 0, Type::layout(0).0, 0]);
    function.layouts.push(Layout { size: 8, align: 8, fields_start, field_count: 1, is_union: false });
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

// ------------------------------------------------------------------- vectors, floats, atomics and cleanup

#[test]
fn verifier_rejects_a_vector_r045_does_not_have() {
    for vector in [Type::vector(Class::U8, 5), Type::vector(Class::U64, 16), Type::vector(Class::Pointer, 2)] {
        assert_eq!(vector.as_vector(), None);
        let module = function_module(&[], Type::VOID, |builder, _| {
            builder.local(vector);
            None
        });
        assert!(module_verify(&module).is_err(), "{vector:?}");
    }
    assert_eq!(Type::vector(Class::U8, 64).as_vector(), Some((Class::U8, 64)));
}

#[test]
fn verifier_keeps_arithmetic_and_compares_from_f16() {
    let half = Type::class(Class::F16);
    let sum = function_module(&[half], half, |builder, _| {
        let value = builder.parameter(0);
        Some(builder.binary(Opcode::FloatAdd, half, value, value))
    });
    assert!(rule_broken(&sum).contains("R-199"));
    let compared = function_module(&[half], Type::VOID, |builder, _| {
        let value = builder.parameter(0);
        builder.compare(Opcode::CompareLess, value, value);
        None
    });
    assert!(rule_broken(&compared).contains("f32 and f64"));
}

#[test]
fn verifier_rejects_a_bitcast_of_another_size_and_of_a_ptr_to_a_float() {
    for (source, target) in [(Class::U32, Class::F64), (Class::Pointer, Class::F64), (Class::B1, Class::B8)] {
        let module = function_module(&[], Type::VOID, |builder, _| {
            let value = builder.integer(source, 0);
            builder.unary(Opcode::Bitcast, Type::class(target), value);
            None
        });
        assert!(module_verify(&module).is_err(), "{} to {}", source.name(), target.name());
    }
}

#[test]
fn verifier_rejects_an_ordering_an_access_cannot_take() {
    let pointer = Type::class(Class::Pointer);
    let load = function_module(&[pointer], Type::VOID, |builder, _| {
        builder.atomic_load(Class::U32, builder.parameter(0), MemoryOrdering::Release);
        None
    });
    assert!(rule_broken(&load).contains("R-333"));
    let store = function_module(&[pointer], Type::VOID, |builder, _| {
        let value = builder.integer(Class::U32, 1);
        builder.atomic_store(Class::U32, builder.parameter(0), value, MemoryOrdering::Acquire);
        None
    });
    assert!(rule_broken(&store).contains("R-333"));
    let exchange = function_module(&[pointer], Type::VOID, |builder, _| {
        let tuple = builder.layout_add(8, 4, &[(0, Type::class(Class::U32)), (4, Type::class(Class::B1))]);
        let value = builder.integer(Class::U32, 1);
        let orderings = [MemoryOrdering::Sequential, MemoryOrdering::AcquireRelease];
        let place = builder.parameter(0);
        builder.compare_exchange(Opcode::CompareExchange, tuple, place, [value, value], orderings);
        None
    });
    assert!(rule_broken(&exchange).contains("R-333"));
}

#[test]
fn verifier_rejects_ranges_out_of_order_or_past_the_class() {
    for ranges in [vec![(5, 9), (0, 1)], vec![(3, 2)], vec![(0, 256)], vec![]] {
        let module = function_module(&[Type::class(Class::Pointer)], Type::VOID, |builder, _| {
            builder.load_validated(Type::class(Class::U8), builder.parameter(0), &ranges);
            None
        });
        assert!(rule_broken(&module).contains("in order"), "{ranges:?}");
    }
}

#[test]
fn verifier_rejects_a_tail_call_unlike_its_caller() {
    let word = Type::class(Class::U64);
    let unlike = function_module(&[word], Type::VOID, |builder, symbols| {
        let callee = symbols.add(SymbolKind::Function, b"unit.other");
        builder.tail_call(callee, &[]);
        builder.block_begin(&[]);
        None
    });
    assert!(rule_broken(&unlike).contains("R-390"));
    // A larger aggregate has no room in the parameter's bytes, which the call writes over.
    let larger = function_module(&[Type::layout(0)], Type::VOID, |builder, symbols| {
        builder.layout_add(16, 8, &[(0, word), (8, word)]);
        let layout = builder.layout_add(24, 8, &[(0, word), (8, word), (16, word)]);
        let made = builder.constant(layout, &[0; 24], &[]);
        let other = symbols.add(SymbolKind::Function, b"unit.other");
        builder.tail_call(other, &[made]);
        builder.block_begin(&[]);
        None
    });
    assert!(rule_broken(&larger).contains("R-390"));
}

/// A `defer` around one block; `leave` ends that block, which lies in the scope, and gets the label of the scope's
/// deferred code and of the block after it.
fn deferred_module(leave: impl Fn(&mut FunctionBuilder, u32, u32)) -> Module {
    function_module(&[], Type::VOID, |builder, _| {
        let (body, cleanup, after) = (builder.label(), builder.label(), builder.label());
        let scope = builder.cleanup_scope_begin();
        builder.jump(body.block(), &[]);
        builder.label_begin(body, &[]);
        leave(builder, cleanup.block(), after.block());
        builder.cleanup_begin(scope, cleanup, &[]);
        builder.jump(after.block(), &[]);
        builder.label_begin(after, &[]);
        None
    })
}

#[test]
fn verifier_catches_a_dropped_cleanup_edge() {
    let kept = deferred_module(|builder, cleanup, _| builder.jump(cleanup, &[]));
    assert_eq!(module_verify(&kept), Ok(()));
    let traps = deferred_module(|builder, _, _| builder.trap(TrapKind::Assert, None));
    assert_eq!(module_verify(&traps), Ok(()), "a trap runs no `defer`");
    let jumps_past = deferred_module(|builder, _, after| builder.jump(after, &[]));
    assert!(rule_broken(&jumps_past).contains("cleanup edge"));
    let returns = deferred_module(|builder, _, _| builder.return_value(None));
    assert!(rule_broken(&returns).contains("cleanup edge"));
}

#[test]
fn verifier_rejects_deferred_code_entered_from_outside_its_scope() {
    let mut module = deferred_module(|builder, cleanup, _| builder.jump(cleanup, &[]));
    // The entry, outside the scope, jumps to the expansion itself, block 2.
    module.functions[0].instructions[0].operands[0] = 2;
    assert!(rule_broken(&module).contains("whose deferred code"));
}

/// A lifetime is that of a stack slot and ends after the instruction that gives it, one for each, in order, R-327.
#[test]
fn verifier_holds_the_lifetimes_of_slots() {
    let with = |lifetimes: &[(u32, u32)]| {
        let mut module = function_module(&[], Type::VOID, |builder, _| {
            let held = builder.layout_add(8, 8, &[]);
            builder.local(held);
            builder.local(held);
            builder.integer(Class::U8, 1);
            None
        });
        let lifetimes = lifetimes.iter().map(|&(instruction, end)| backend::ir::Lifetime { instruction, end });
        module.functions[0].lifetimes_set(&lifetimes.collect::<Vec<_>>());
        module
    };
    assert_eq!(module_verify(&with(&[(0, 2), (1, 3)])), Ok(()));
    for broken in [&[(2, 3)][..], &[(0, 0)], &[(0, 99)], &[(1, 3), (0, 2)], &[(0, 2), (0, 3)]] {
        assert!(rule_broken(&with(broken)).contains("lifetime"), "{broken:?}");
    }
    let hash = |module: &Module| module.functions[0].hash(&module.symbols);
    assert_ne!(hash(&with(&[(0, 2)])), hash(&with(&[(0, 3)])), "a lifetime changes the slots, so the hash reads it");
}

#[test]
fn the_hash_reads_lanes_orderings_and_cleanup_scopes() {
    let hash = |module: &Module| module.functions[0].hash(&module.symbols);
    let fence = |ordering| {
        function_module(&[], Type::VOID, |builder, _| {
            builder.fence(ordering);
            None
        })
    };
    assert_ne!(hash(&fence(MemoryOrdering::Acquire)), hash(&fence(MemoryOrdering::Release)));
    let local = |lanes| {
        function_module(&[], Type::VOID, |builder, _| {
            builder.local(Type::vector(Class::U32, lanes));
            None
        })
    };
    assert_ne!(hash(&local(3)), hash(&local(4)));
    let kept = deferred_module(|builder, cleanup, _| builder.jump(cleanup, &[]));
    let mut unscoped = deferred_module(|builder, cleanup, _| builder.jump(cleanup, &[]));
    unscoped.functions[0].blocks[1].cleanup_scope = backend::ir::CLEANUP_NONE;
    assert_ne!(hash(&kept), hash(&unscoped));
}

#[test]
fn the_dump_names_lanes_operations_and_orderings() {
    let module = function_module(&[Type::class(Class::Pointer)], Type::VOID, |builder, _| {
        let place = builder.parameter(0);
        let one = builder.integer(Class::U32, 1);
        builder.atomic_rmw(AtomicOperation::Add, Class::U32, place, one, MemoryOrdering::Sequential);
        let lanes = builder.vector(Class::F32, &[0; 4]);
        builder.unary(Opcode::FloatNegate, Type::vector(Class::F32, 4), lanes);
        None
    });
    let function = &module.functions[0];
    let text: Vec<String> = (0..5).map(|index| function.instruction_text(index, &module.symbols)).collect();
    assert!(text[1].contains(" add, ") && text[1].contains("sequential"), "{text:?}");
    assert!(text[3].contains("f32x4"), "{text:?}");
}

#[test]
fn verifier_keeps_the_symbols_of_codegen() {
    for (kind, name) in [(SymbolKind::CFunction, "__nya_yield"), (SymbolKind::Function, "__nya_other")] {
        let module = function_module(&[], Type::VOID, |builder, symbols| {
            let symbol = symbols.add(kind, name.as_bytes());
            builder.address(symbol);
            None
        });
        assert!(rule_broken(&module).contains("codegen keeps"), "{name}");
    }
    let called = function_module(&[], Type::VOID, |builder, symbols| {
        let symbol = symbols.add(SymbolKind::Function, b"__nya_yield");
        builder.call(symbol, Type::VOID, &[]);
        None
    });
    assert!(rule_broken(&called).contains("R-350"));
}

/// Two bodies whose operand words are equal end to end and whose calls divide them otherwise.
#[test]
fn the_hash_reads_where_each_argument_list_ends() {
    let pointer = Type::class(Class::Pointer);
    let hash = |split: bool| {
        let module = function_module(&[pointer; 3], Type::VOID, |builder, _| {
            let [first, second, third] = [0, 1, 2].map(|index| builder.parameter(index));
            // The opcode and type words of the second call, as operands of the first or second.
            let words = [Value(Opcode::CallValue as u32), Value(Type::VOID.0)];
            if split {
                builder.call_value(first, first, Type::VOID, &[]);
                builder.call_value(second, second, Type::VOID, &[words[0], words[1], third]);
            } else {
                builder.call_value(first, first, Type::VOID, &[words[0], words[1], second]);
                builder.call_value(third, third, Type::VOID, &[]);
            }
            None
        });
        module.functions[0].hash(&module.symbols)
    };
    assert_ne!(hash(true), hash(false));
}

#[test]
fn verifier_refuses_an_aggregate_as_a_block_argument() {
    let module = function_module(&[], Type::VOID, |builder, _| {
        let layout = builder.layout_add(8, 8, &[(0, Type::class(Class::U64))]);
        let slot = builder.constant(layout, &[0; 8], &[]);
        builder.jump(1, &[slot]);
        builder.block_begin(&[layout]);
        None
    });
    assert!(rule_broken(&module).contains("block 1's argument"));
}

#[test]
fn verifier_refuses_a_flag_that_lies_over_its_value() {
    let word = Type::class(Class::U32);
    for (offset, holds) in [(0, false), (3, false), (4, true)] {
        let module = function_module(&[word, word], Type::VOID, |builder, _| {
            let tuple = builder.layout_add(8, 4, &[(0, word), (offset, Type::class(Class::B1))]);
            builder.binary(Opcode::AddOverflow, tuple, builder.parameter(0), builder.parameter(1));
            let place = builder.local(word);
            let values = [builder.parameter(0), builder.parameter(1)];
            let orderings = [MemoryOrdering::Sequential; 2];
            builder.compare_exchange(Opcode::CompareExchange, tuple, place, values, orderings);
            None
        });
        assert_eq!(module_verify(&module).is_ok(), holds, "a flag at {offset}");
    }
}

#[test]
fn verifier_compares_undefined_callees_by_name() {
    let module = function_module(&[Type::class(Class::U32)], Type::VOID, |builder, symbols| {
        let callees = [(); 2].map(|()| symbols.add(SymbolKind::Function, b"unit.other"));
        builder.call(callees[0], Type::VOID, &[builder.parameter(0)]);
        builder.call(callees[1], Type::class(Class::U64), &[builder.parameter(0); 2]);
        None
    });
    assert!(rule_broken(&module).contains("one signature"));
}

#[test]
fn verifier_refuses_a_terminator_that_gives_a_value() {
    let edges: [fn(&mut FunctionBuilder); 4] = [
        |builder| builder.jump(1, &[]),
        |builder| {
            let zero = builder.integer(Class::U32, 0);
            let holds = builder.compare(Opcode::Equal, zero, zero);
            builder.branch(holds, (1, &[]), (1, &[]));
        },
        |builder| {
            let zero = builder.integer(Class::U32, 0);
            builder.switch(zero, (1, &[]), &[(3, 1, &[])]);
        },
        |builder| builder.return_value(None),
    ];
    for leave in edges {
        let mut module = function_module(&[], Type::VOID, |builder, _| {
            leave(builder);
            builder.block_begin(&[]);
            None
        });
        assert_eq!(module_verify(&module), Ok(()));
        let function = &mut module.functions[0];
        let last = function.blocks[0].instruction_count as usize - 1;
        function.instructions[last].type_word = Type::class(Class::F64);
        assert!(rule_broken(&module).contains("gives no value"), "{:?}", function_opcode(&module, last));
    }
}

fn function_opcode(module: &Module, index: usize) -> Opcode {
    module.functions[0].instructions[index].opcode
}

#[test]
fn a_frame_counts_the_copy_of_each_aggregate_passed_and_a_vector_result() {
    let word = Type::class(Class::U64);
    let vector = Type::vector(Class::F32, 4);
    let module = function_module(&[Type::layout(0)], Type::VOID, |builder, symbols| {
        builder.layout_add(24, 8, &[(0, word), (8, word), (16, word)]);
        let callee = symbols.add(SymbolKind::Function, b"unit.other");
        builder.call(callee, vector, &[builder.parameter(0); 2]);
        None
    });
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module.functions[0].frame_bytes(), 16 + 24 + 24);
}

#[test]
fn a_frame_counts_no_copy_of_an_aggregate_only_the_call_reads() {
    let word = Type::class(Class::U64);
    let frame_of = |passed_twice: bool| {
        let module = function_module(&[Type::class(Class::Pointer)], Type::VOID, |builder, symbols| {
            let layout = builder.layout_add(24, 8, &[(0, word), (8, word), (16, word)]);
            let callee = symbols.add(SymbolKind::Function, b"unit.other");
            let loaded = builder.load(layout, builder.parameter(0));
            let arguments = [loaded; 2];
            builder.call(callee, Type::VOID, &arguments[..if passed_twice { 2 } else { 1 }]);
            None
        });
        assert_eq!(module_verify(&module), Ok(()));
        module.functions[0].frame_bytes()
    };
    assert_eq!(frame_of(false), 24, "the slot of the load alone");
    assert_eq!(frame_of(true), 24 * 3, "a copy for each argument beside it");
}

/// The slots of a C call are the most any target takes: each aggregate and vector, given or returned, whole registers.
#[test]
fn a_frame_counts_a_slot_for_each_value_a_c_call_may_pass_in_memory() {
    let word = Type::class(Class::U32);
    let module = function_module(&[Type::layout(0), word], Type::layout(0), |builder, symbols| {
        let layout = builder.layout_add(12, 4, &[(0, word), (4, word), (8, word)]);
        let callee = symbols.add(SymbolKind::CFunction, b"c_function");
        let address = builder.address(callee);
        Some(builder.call_c(address, layout, &[builder.parameter(0), builder.parameter(1)]))
    });
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module.functions[0].frame_bytes(), 16 + 16);
}

#[test]
fn a_c_calls_slot_past_a_u64_counts_as_the_most() {
    let module = function_module(&[Type::layout(0)], Type::VOID, |builder, symbols| {
        builder.layout_add(u64::MAX - 7, 8, &[]);
        let address = builder.address(symbols.add(SymbolKind::CFunction, b"c_function"));
        builder.call_c(address, Type::VOID, &[builder.parameter(0)]);
        None
    });
    assert_eq!(module.functions[0].frame_bytes(), u64::MAX);
    assert!(module_verify(&module).is_err(), "no frame holds it");
}

/// A function over a layout of one field, marked as a C union or not and its field aligned by itself or not, alone or
/// as the field of another layout.
fn marked_module(is_union: bool, align: u32, is_nested: bool) -> Module {
    function_module(&[Type::class(Class::Pointer)], Type::VOID, |builder, _| {
        let field = |field_type| Field { offset: 0, field_type, align };
        let mut layout = builder.layout_add_c(16, 16, is_union, &[field(Type::class(Class::F64))]);
        if is_nested {
            layout = builder.layout_add(16, 16, &[(0, layout)]);
        }
        builder.load(layout, builder.parameter(0));
        None
    })
}

/// What only C's classification reads beside a layout's bytes, R-303, changes the function, R-017, and shows.
#[test]
fn a_layouts_c_marks_are_part_of_the_hash_and_the_dump() {
    let text = |module: &Module| module.items().iter().map(|item| item.line() + "\n").collect::<String>();
    for is_nested in [false, true] {
        let marked = [(false, 0), (true, 0), (false, 16), (true, 16)]
            .map(|(is_union, align)| marked_module(is_union, align, is_nested));
        for (index, module) in marked.iter().enumerate() {
            assert_eq!(module_verify(module), Ok(()));
            for other in &marked[..index] {
                let hash = |module: &Module| module.functions[0].hash(&module.symbols);
                assert_ne!(hash(module), hash(other), "nested: {is_nested}");
                assert_ne!(text(module), text(other), "nested: {is_nested}");
            }
        }
        assert!(text(&marked[3]).contains("union (f64 at 0 align 16)"), "{}", text(&marked[3]));
    }
}

#[test]
fn verifier_rejects_a_union_of_fields_apart_and_a_field_off_its_own_alignment() {
    let word = Type::class(Class::U32);
    let layout_of = |is_union: bool, fields: [(u64, u32); 2]| {
        function_module(&[], Type::VOID, |builder, _| {
            let fields = fields.map(|(offset, align)| Field { offset, field_type: word, align });
            builder.layout_add_c(16, 8, is_union, &fields);
            None
        })
    };
    assert_eq!(module_verify(&layout_of(true, [(0, 0), (0, 8)])), Ok(()));
    assert_eq!(module_verify(&layout_of(false, [(0, 0), (8, 8)])), Ok(()));
    assert!(rule_broken(&layout_of(true, [(0, 0), (4, 0)])).contains("a union, its fields at 0"));
    for align in [3, 8, 16] {
        let broken = rule_broken(&layout_of(false, [(0, 0), (4, align)]));
        assert!(broken.contains("own alignment"), "{align}: {broken}");
    }
}

/// A call of C with `argument` as the first argument after the `fixed` ones, each a pointer.
fn c_call_module(argument: Type, fixed: Option<u32>) -> Module {
    let pointer = Type::class(Class::Pointer);
    function_module(&[pointer, pointer], Type::VOID, |builder, symbols| {
        let address = builder.address(symbols.add(SymbolKind::CFunction, b"c_function"));
        let argument = if argument == Type::class(Class::B1) {
            builder.compare(Opcode::Equal, builder.parameter(0), builder.parameter(1))
        } else {
            builder.load(argument, builder.parameter(0))
        };
        match fixed {
            Some(fixed) => builder.call_c_variadic(address, Type::VOID, fixed, &[builder.parameter(1), argument]),
            None => builder.call_c(address, Type::VOID, &[builder.parameter(1), argument]),
        };
        None
    })
}

#[test]
fn verifier_holds_a_c_call_to_what_c_takes_and_promotes() {
    let scalar = Type::class;
    for taken in [scalar(Class::F16), scalar(Class::U8), scalar(Class::U128), Type::vector(Class::F32, 4)] {
        assert_eq!(module_verify(&c_call_module(taken, None)), Ok(()));
        assert_eq!(module_verify(&c_call_module(taken, Some(2))), Ok(()), "a parameter of its own");
    }
    for refused in [scalar(Class::B1), Type::vector(Class::B8, 4)] {
        assert!(rule_broken(&c_call_module(refused, None)).contains("a C argument is"));
    }
    for promoted in [Class::B8, Class::U8, Class::S16, Class::F32] {
        assert!(rule_broken(&c_call_module(scalar(promoted), Some(1))).contains("promoted"), "{promoted:?}");
    }
    for taken in [Class::S32, Class::F64, Class::F16, Class::Pointer] {
        assert_eq!(module_verify(&c_call_module(scalar(taken), Some(1))), Ok(()), "{taken:?}");
    }
    assert!(rule_broken(&c_call_module(scalar(Class::S32), Some(3))).contains("each fixed parameter"));
}

#[test]
fn verifier_holds_a_function_c_calls_to_a_c_symbol_of_its_own() {
    let module = |kinds: [SymbolKind; 2], names: [&str; 2], parameter: Type| {
        let mut symbols = Symbols::default();
        let functions = [0, 1]
            .map(|index| {
                let symbol = symbols.add(SymbolKind::Function, format!("unit.f{index}").as_bytes());
                let mut builder = FunctionBuilder::new(symbol, &[parameter], Type::VOID);
                builder.c_symbol_set(symbols.add(kinds[index], names[index].as_bytes()));
                builder.return_value(None);
                builder.finish()
            })
            .to_vec();
        Module { name: "unit".to_owned(), symbols, functions, entry: None }
    };
    let (c, word) = (SymbolKind::CFunction, Type::class(Class::U32));
    assert_eq!(module_verify(&module([c; 2], ["first", "second"], word)), Ok(()));
    assert!(rule_broken(&module([c; 2], ["same", "same"], word)).contains("two functions by `same`"));
    let texts = module([c, SymbolKind::Text], ["first", "second"], word);
    assert!(rule_broken(&texts).contains("a C function's symbol"));
    let flags = module([c; 2], ["first", "second"], Type::vector(Class::B8, 4));
    assert!(rule_broken(&flags).contains("a function C calls"));
}

// ---------------------------------------------------------------------------------------------- the size of a pointer

/// `function_module` of a function that returns nothing, for a target whose pointers take `pointer_bytes`.
fn pointer_module<Body>(pointer_bytes: u32, body: Body) -> Module
where
    Body: FnOnce(&mut FunctionBuilder, &mut Symbols),
{
    function_module(&[], Type::VOID, |builder, symbols| {
        builder.pointer_bytes_set(pointer_bytes);
        body(builder, symbols);
        None
    })
}

#[test]
fn verifier_holds_a_relocation_to_the_modules_pointer_size() {
    // Two words of 4 bytes, the second the address.
    let second_word = |pointer_bytes: u32| {
        pointer_module(pointer_bytes, |builder, symbols| {
            let text = symbols.add(SymbolKind::Text, b"x");
            let layout = builder.layout_add(8, 4, &[(0, Type::class(Class::U32)), (4, Type::class(Class::U32))]);
            builder.constant(layout, &[1, 0, 0, 0, 0, 0, 0, 0], &[(4, text)]);
        })
    };
    assert_eq!(module_verify(&second_word(4)), Ok(()));
    assert!(rule_broken(&second_word(8)).contains("zeroed pointer slot"));

    let address = |pointer_bytes: u32, byte_count: usize| {
        pointer_module(pointer_bytes, |builder, symbols| {
            let text = symbols.add(SymbolKind::Text, b"x");
            builder.constant(Type::class(Class::Pointer), &[0; 8][..byte_count], &[(0, text)]);
        })
    };
    for (pointer_bytes, other) in [(4, 8), (8, 4)] {
        assert_eq!(module_verify(&address(pointer_bytes, pointer_bytes as usize)), Ok(()));
        assert!(rule_broken(&address(pointer_bytes, other)).contains("exactly its type's bytes"));
    }
}

#[test]
fn verifier_holds_a_block_of_data_to_the_modules_pointer_size() {
    let adjacent = |pointer_bytes: u32| {
        pointer_module(pointer_bytes, |_, symbols| {
            let to_itself = |offset: u32| DataRelocation { offset, addend: 0, symbol: None };
            let record = symbols.data_record(4, &[0; 8], &[to_itself(0), to_itself(4)]);
            symbols.add(SymbolKind::Data, &record);
        })
    };
    assert_eq!(module_verify(&adjacent(4)), Ok(()));
    assert!(rule_broken(&adjacent(8)).contains("a block of data"));
}

#[test]
fn verifier_takes_each_constant_defined_once_by_a_block_of_data() {
    let mut module = pointer_module(8, |_, _| {});
    let other = module.symbols.add(SymbolKind::Constant, b"unit.other");
    let to_other = DataRelocation { offset: 0, addend: 0, symbol: Some(other) };
    let record = module.symbols.data_record(8, &[0; 8], &[to_other]);
    let data = module.symbols.add(SymbolKind::Data, &record);
    let name = module.symbols.add(SymbolKind::Constant, b"unit.constant");
    module.symbols.constants.push(ConstantDefinition { name, data });
    assert_eq!(module_verify(&module), Ok(()), "a constant that refers to one of another module");

    let mut without_data = module.clone();
    without_data.symbols.constants[0].data = name;
    assert!(rule_broken(&without_data).contains("a block of data"));
    module.symbols.constants.push(ConstantDefinition { name, data });
    assert!(rule_broken(&module).contains("`unit.constant` is defined twice"));
}

#[test]
fn verifier_takes_a_ptrs_bits_as_an_integer_of_the_modules_pointer_size() {
    let cast = |pointer_bytes: u32, source: Class, target: Class| {
        pointer_module(pointer_bytes, |builder, _| {
            let value = builder.integer(source, 0);
            builder.unary(Opcode::Bitcast, Type::class(target), value);
        })
    };
    let narrow = [Class::U32, Class::S32];
    let wide = [Class::U64, Class::S64];
    for (pointer_bytes, fitting, others) in [(4, narrow, wide), (8, wide, narrow)] {
        for (source, target) in fitting.into_iter().flat_map(|bits| [(bits, Class::Pointer), (Class::Pointer, bits)]) {
            assert_eq!(module_verify(&cast(pointer_bytes, source, target)), Ok(()), "{source:?} to {target:?}");
        }
        for (source, target) in others.into_iter().flat_map(|bits| [(bits, Class::Pointer), (Class::Pointer, bits)]) {
            assert!(rule_broken(&cast(pointer_bytes, source, target)).contains("as many bits"));
        }
    }
    assert!(rule_broken(&cast(4, Class::Pointer, Class::F32)).contains("an integer of its size"));
}

#[test]
fn verifier_rejects_a_module_of_two_pointer_sizes() {
    let mut module = pointer_module(4, |_, _| {});
    let other = module.symbols.add(SymbolKind::Function, b"unit.other");
    let mut builder = FunctionBuilder::new(other, &[], Type::VOID);
    builder.return_value(None);
    module.functions.push(builder.finish());
    assert!(rule_broken(&module).contains("pointers of one size"));
    module.functions[1].pointer_bytes = 4;
    assert_eq!(module_verify(&module), Ok(()));
    module.functions.iter_mut().for_each(|function| function.pointer_bytes = 3);
    assert!(rule_broken(&module).contains("no target has"));
}
