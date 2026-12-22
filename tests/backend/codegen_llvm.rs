//! `crates/backend/src/codegen_llvm.rs`: every opcode has codegen, the same IR gives byte-identical objects at 1, 2
//! and 8 threads, random valid IR of week 4's subset never panics codegen, and the emitted modules carry the context
//! pointer first and none of R-348's poison flags.

use std::sync::Arc;

use backend::codegen_llvm::{CodegenError, CodegenOptions, MODULE_FUNCTIONS_MAX, Object, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, FunctionBuilder, Module, SymbolIndex, SymbolKind, Symbols, Type, Value, module_verify};
use harness::jobs::{SimulatedExecutor, ThreadExecutor};
use harness::sim::{Random, Seed, SeededTest, seeded_run};

use fuzz::generate_ir::{hello_module, module_random, string_constant, string_layout};

const GENERATED_SEED: Seed = Seed(0x0063_6f64_6567_656e);
const FUNCTIONS_PER_MODULE_MAX: u64 = 6;
const THREAD_COUNTS: &[usize] = &[1, 2, 8];
/// What no emitted module may carry, R-348; `notail` is matched apart, since it contains no flag.
const POISON_FLAGS: &[&str] =
    &[" nsw", " nuw", " exact", " inbounds", "noundef", "noalias", "nocapture", "llvm.assume"];

fn options_with_text() -> CodegenOptions {
    CodegenOptions { verify: true, text: true, ..CodegenOptions::host() }
}

fn generate_one(module: Module) -> Result<Object, CodegenError> {
    let mut results = modules_generate(&ThreadExecutor::new(1), vec![Arc::new(module)], &options_with_text());
    results.remove(0)
}

// ---------------------------------------------------------------------------------------------- every opcode

/// A module using `opcode`, written as its row says; the match has no wildcard, so an opcode added to the table
/// without a case here fails to compile.
fn opcode_module(opcode: Opcode) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, format!("unit.{}", opcode.name()).as_bytes());
    let u32_type = Type::class(Class::U32);
    let b8_type = Type::class(Class::B8);
    let mut builder = FunctionBuilder::new(symbol, &[u32_type, u32_type], u32_type);
    let (left, right) = (builder.parameter(0), builder.parameter(1));
    let mut other_functions = Vec::new();
    let returned = match opcode {
        Opcode::Const => builder.integer(Class::U32, 7),
        Opcode::Add
        | Opcode::Sub
        | Opcode::Mul
        | Opcode::AddWrap
        | Opcode::SubWrap
        | Opcode::MulWrap
        | Opcode::Div
        | Opcode::Rem
        | Opcode::And
        | Opcode::Or
        | Opcode::Xor => builder.binary(opcode, u32_type, left, right),
        Opcode::Not => builder.unary(opcode, u32_type, left),
        Opcode::Shl | Opcode::Shr => {
            let count = builder.integer(Class::U8, 3);
            builder.binary(opcode, u32_type, left, count)
        }
        Opcode::AddOverflow | Opcode::SubOverflow | Opcode::MulOverflow => {
            let tuple = builder.layout_add(8, 4, &[(0, u32_type), (4, Type::class(Class::B1))]);
            let pair = builder.binary(opcode, tuple, left, right);
            let flag_place = builder.field(tuple, pair, 1);
            let flag = builder.load(Type::class(Class::B1), flag_place);
            let flag = builder.unary(Opcode::Convert, u32_type, flag);
            let value_place = builder.field(tuple, pair, 0);
            let value = builder.load(u32_type, value_place);
            builder.binary(Opcode::Xor, u32_type, value, flag)
        }
        Opcode::CompareEq
        | Opcode::CompareNe
        | Opcode::CompareLt
        | Opcode::CompareLe
        | Opcode::CompareGt
        | Opcode::CompareGe => {
            let compared = builder.compare(opcode, left, right);
            let byte = builder.unary(Opcode::Convert, b8_type, compared);
            builder.unary(Opcode::Convert, u32_type, byte)
        }
        Opcode::Convert => {
            let narrow = builder.unary(Opcode::Convert, Type::class(Class::S16), left);
            builder.unary(Opcode::Convert, u32_type, narrow)
        }
        Opcode::ConvertWrap => {
            let narrow = builder.unary(Opcode::ConvertWrap, Type::class(Class::U8), left);
            builder.unary(Opcode::Convert, u32_type, narrow)
        }
        Opcode::Field | Opcode::Load => {
            let text = symbols.add(SymbolKind::Text, b"field");
            let layout = string_layout(&mut builder);
            let literal = string_constant(&mut builder, layout, text, 5);
            let count_place = builder.field(layout, literal, 1);
            let count = builder.load(Type::class(Class::U64), count_place);
            builder.unary(Opcode::ConvertWrap, u32_type, count)
        }
        Opcode::Call => {
            let callee = symbols.add(SymbolKind::Function, b"unit.callee");
            let mut callee_builder = FunctionBuilder::new(callee, &[u32_type], u32_type);
            let argument = callee_builder.parameter(0);
            callee_builder.return_value(Some(argument));
            other_functions.push(callee_builder.finish());
            builder.call(callee, u32_type, &[left])
        }
        Opcode::CallC => {
            let abs = symbols.add(SymbolKind::CFunction, b"abs");
            let address = builder.address(abs);
            let signed = builder.unary(Opcode::Convert, Type::class(Class::S32), right);
            let absolute = builder.call_c(address, Type::class(Class::S32), &[signed]);
            builder.unary(Opcode::Convert, u32_type, absolute)
        }
        Opcode::Return => left,
    };
    builder.return_value(Some(returned));
    let mut functions = vec![builder.finish()];
    functions.extend(other_functions);
    Module { name: format!("opcode_{}", opcode.name()), symbols, functions, entry: None }
}

#[test]
fn every_opcode_has_codegen() {
    for opcode in Opcode::ALL {
        let module = opcode_module(*opcode);
        let used =
            module.functions.iter().any(|function| function.instructions.iter().any(|item| item.opcode == *opcode));
        assert!(used, "the `{opcode}` module uses `{opcode}`");
        assert_eq!(module_verify(&module), Ok(()), "the `{opcode}` module verifies");
        let object = generate_one(module).unwrap_or_else(|error| panic!("`{opcode}` generates: {error}"));
        assert!(!object.bytes.is_empty());
    }
}

// --------------------------------------------------------------------------------------------- random IR

fn text_scan(object: &Object) -> Result<(), String> {
    let text = object.text.as_deref().ok_or("no LLVM IR text was kept")?;
    for flag in POISON_FLAGS {
        if text.contains(flag) {
            return Err(format!("module `{}` carries `{}`", object.name, flag.trim()));
        }
    }
    let ordinary_tail = text
        .lines()
        .any(|line| (line.contains(" tail call ") || line.contains("musttail ")) && !line.contains("notail"));
    if ordinary_tail {
        return Err(format!("module `{}` marks an ordinary call tail", object.name));
    }
    Ok(())
}

fn random_ir_case(seed: Seed) -> Result<(), String> {
    let mut random = Random::from_seed(seed);
    let function_count = random.below(FUNCTIONS_PER_MODULE_MAX) + 1;
    let module = module_random(&mut random, "generated", function_count);
    module_verify(&module).map_err(|error| format!("the generator made invalid IR: {error}"))?;
    let object = generate_one(module).map_err(|error| error.to_string())?;
    if object.bytes.is_empty() {
        return Err("an empty object".to_owned());
    }
    text_scan(&object)
}

#[test]
fn codegen_random_ir_never_panics() {
    let test = SeededTest {
        target: "backend",
        name: "codegen_llvm::codegen_random_ir_never_panics",
        seeds_full: 300,
        seeds_nightly: 20_000,
    };
    seeded_run(&test, random_ir_case);
}

/// What the generator must reach for the property test to cover codegen's aggregate paths: a layout parameter, a call
/// passing an aggregate, and a field of a `ptr` and of an aggregate parameter.
#[test]
fn generated_ir_reaches_aggregate_parameters_arguments_and_places() {
    let (mut parameters, mut arguments, mut pointer_fields, mut parameter_fields) = (0, 0, 0, 0);
    for seed in 0..64 {
        let mut random = Random::from_seed(Seed(seed));
        let module = module_random(&mut random, "generated", FUNCTIONS_PER_MODULE_MAX);
        for function in &module.functions {
            let is_aggregate =
                |value| function.value_type(value).is_some_and(|value_type| value_type.as_layout().is_some());
            parameters +=
                function.parameters().iter().filter(|parameter| Type(**parameter).as_layout().is_some()).count();
            for instruction in &function.instructions {
                let [first, second] = instruction.operands;
                match instruction.opcode {
                    Opcode::Call => {
                        let list = function.list(second).unwrap_or_default();
                        arguments += list.iter().filter(|argument| is_aggregate(Value(**argument))).count();
                    }
                    Opcode::Field if function.value_type(Value(first)) == Some(Type::class(Class::Pointer)) => {
                        pointer_fields += 1;
                    }
                    Opcode::Field if Value(first).as_argument().is_some() && is_aggregate(Value(first)) => {
                        parameter_fields += 1;
                    }
                    _ => {}
                }
            }
        }
    }
    assert!(parameters > 0, "no layout parameter");
    assert!(arguments > 0, "no aggregate argument");
    assert!(pointer_fields > 0, "no field of a ptr");
    assert!(parameter_fields > 0, "no field of an aggregate parameter");
}

// ------------------------------------------------------------------------------------------- determinism

fn modules_for_determinism() -> Vec<Arc<Module>> {
    let mut random = Random::from_seed(GENERATED_SEED);
    let mut modules = vec![Arc::new(hello_module())];
    for index in 0..12 {
        let function_count = random.below(FUNCTIONS_PER_MODULE_MAX) + 1;
        modules.push(Arc::new(module_random(&mut random, &format!("generated{index}"), function_count)));
    }
    modules
}

fn objects_of(results: Vec<Result<Object, CodegenError>>) -> Vec<(String, Vec<u8>)> {
    results
        .into_iter()
        .map(|result| result.expect("every module generates"))
        .map(|object| (object.name, object.bytes))
        .collect()
}

#[test]
fn objects_byte_identical_at_1_2_and_8_threads() {
    let modules = modules_for_determinism();
    let options = CodegenOptions::host();
    let reference = objects_of(modules_generate(&ThreadExecutor::new(1), modules.clone(), &options));
    for threads in THREAD_COUNTS {
        let objects = objects_of(modules_generate(&ThreadExecutor::new(*threads), modules.clone(), &options));
        assert!(objects == reference, "the objects at {threads} threads differ from those at 1");
    }
    let simulated = objects_of(modules_generate(&SimulatedExecutor::new(Seed(7)), modules, &options));
    assert!(simulated == reference, "the objects under a simulated schedule differ from those at 1 thread");
}

// ---------------------------------------------------------------------------------------- emitted modules

#[test]
fn every_nya_function_takes_the_context_first_and_passes_it_on() {
    let object = generate_one(hello_module()).expect("hello generates");
    let text = object.text.expect("text was asked");
    assert!(text.contains("define void @hello.main(ptr %0)"), "{text}");
    assert!(text.contains("define void @io.print_line(ptr %0, ptr %1)"), "{text}");
    assert!(text.contains("notail call void @io.print_line(ptr %0, ptr @"), "{text}");
    assert!(!text.contains("@write(ptr"), "a C call passes no context: {text}");
}

#[test]
fn c_main_builds_the_empty_context_and_calls_the_root_main() {
    let object = generate_one(hello_module()).expect("hello generates");
    let text = object.text.expect("text was asked");
    let main_start = text.find("define i32 @main()").expect("the C main is emitted");
    let main = &text[main_start..];
    let main = &main[..main.find("\n}").expect("the C main ends")];
    assert!(main.contains("alloca [0 x i8]"), "{main}");
    assert!(main.contains("call void @hello.main(ptr "), "{main}");
    assert!(main.contains("ret i32 0"), "{main}");
}

#[test]
fn string_literals_are_read_only_with_a_zero_byte_after_the_count() {
    let object = generate_one(hello_module()).expect("hello generates");
    let text = object.text.expect("text was asked");
    assert!(
        text.contains("private unnamed_addr constant <{ [13 x i8] }> <{ [13 x i8] c\"hello, world\\00\" }>"),
        "{text}"
    );
    assert!(text.contains("<{ ptr @"), "the String's start relocates to the text: {text}");
    assert!(
        text.contains("[8 x i8] c\"\\0C\\00\\00\\00\\00\\00\\00\\00\""),
        "the count is 12, the zero byte outside it: {text}"
    );
}

#[test]
fn equal_literals_share_one_global() {
    let mut module = hello_module();
    module.symbols.add(SymbolKind::Text, b"hello, world");
    let text = generate_one(module).expect("hello generates").text.expect("text was asked");
    assert_eq!(text.matches("c\"hello, world\\00\"").count(), 1, "{text}");
}

#[test]
fn a_module_past_the_function_limit_splits_into_named_objects() {
    let mut symbols = Symbols::default();
    let functions = (0..MODULE_FUNCTIONS_MAX * 2 + 1)
        .map(|index| {
            let symbol = symbols.add(SymbolKind::Function, format!("big.f{index:03}").as_bytes());
            let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
            if index > 0 {
                let previous = SymbolIndex(index as u32 - 1);
                builder.call(previous, Type::VOID, &[]);
            }
            builder.return_value(None);
            builder.finish()
        })
        .collect();
    let module = Module { name: "big".to_owned(), symbols, functions, entry: None };
    let objects =
        objects_of(modules_generate(&ThreadExecutor::new(2), vec![Arc::new(module)], &CodegenOptions::host()));
    let names: Vec<&str> = objects.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["big.0", "big.1", "big.2"]);
}

#[test]
fn invalid_ir_is_an_internal_error_naming_the_function() {
    let mut module = hello_module();
    let print_line = &mut module.functions[1];
    print_line.instructions.pop();
    print_line.blocks[0].instruction_count -= 1;
    match generate_one(module) {
        Err(CodegenError::Invalid(error)) => {
            assert_eq!(error.function, "io.print_line");
            assert!(error.to_string().contains("terminator"), "{error}");
        }
        other => panic!("invalid IR generated: {other:?}"),
    }
}
