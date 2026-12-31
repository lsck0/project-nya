//! The `release` build of R-069, `codegen_llvm/sharing.rs`: small functions inline across files, a function no other
//! module names is its module's own, in `dev` too, and every trap still names its site, R-121.

use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, Object, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{
    Class, DataRelocation, FunctionBuilder, IrFunction, Module, SymbolIndex, SymbolKind, Symbols, Type, YIELD_SYMBOL,
};
use harness::jobs::{Executor, SimulatedExecutor, ThreadExecutor};
use harness::sim::{Platform, Seed};

use super::{CALLEE_SYMBOL, closure_module, elf_symbols, holder_module, options_for};
use crate::{executable_run, program_build, program_source};

/// Another file's functions: one that traps in reach of the inliner, one past the size a module copies, and one that is
/// a trap alone.
fn steps_source() -> String {
    let rounds = "    value = value ^ ((value & 65535) + 7);\n".repeat(40);
    format!(
        "scope steps;\n\npub const climb := fn(height: u64, step: u64) -> u64 {{\n    return height + step;\n}};\n\n\
         pub const mix := fn(seed: u64) -> u64 {{\n    let mut value := seed & 255;\n{rounds}    return value;\n}};\n\n\
         const meta := scope \"std/meta\";\n\npub const fail := fn() -> noreturn {{ meta.trap(.unreachable, \
         \"now\"); }};\n"
    )
}

const MAIN: &str = "scope main;\n\nconst steps := scope \"steps\";\n\n\
                    @c_import(.{ library = \"c\" }) const rand: fn() -> u32;\n\n\
                    const main := fn() {\n    let mut height := steps.mix(u64.(rand()));\n    \
                    if height == 1 { steps.fail(); }\n    \
                    loop {\n        height = steps.climb(height, 1152921504606846976);\n    }\n};\n";

fn steps_write(name: &str) {
    let source = program_source(name);
    Platform::real().files.write(&source.with_file_name("steps.nl"), steps_source().as_bytes()).expect("it writes");
    Platform::real().files.write(&source, MAIN.as_bytes()).expect("it writes");
}

fn steps_objects(name: &str, executor: &dyn Executor, mode: CodegenOptions) -> Vec<Object> {
    steps_write(name);
    let platform = Platform::real();
    let modules = fuzz::differential::modules_lower(&platform, executor, &program_source(name)).expect("it lowers");
    let options = CodegenOptions { text: true, passes: true, verify: true, ..mode };
    modules_generate(executor, modules, &options).into_iter().map(|object| object.expect("it generates")).collect()
}

fn object<'objects>(objects: &'objects [Object], name: &str) -> &'objects Object {
    objects.iter().find(|object| object.name == name).expect("the module generates")
}

/// The line that defines the function of `prefix`, and none when the text holds no such definition.
fn definition<'text>(text: &'text str, prefix: &str) -> Option<&'text str> {
    text.lines().find(|line| line.starts_with("define ") && line.contains(&format!("@\"{prefix}")))
}

#[test]
fn a_small_function_of_another_file_inlines_and_its_trap_names_its_own_site() {
    let objects = steps_objects("release_steps", &ThreadExecutor::new(1), CodegenOptions::release());
    let optimized = object(&objects, "main").text.as_deref().expect("text was asked");
    assert!(!optimized.contains("@\"steps.climb("), "climb inlines into main and leaves no copy: {optimized}");
    assert!(optimized.contains("call i64 @\"steps.mix("), "mix is past the limit and stays a call: {optimized}");
    let executable = program_build("release_steps", MAIN.as_bytes(), "release");
    let ran = executable_run(&executable, None);
    let stderr = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert_eq!(ran.code, Some(101), "{stderr}");
    assert!(stderr.starts_with("trap: overflow at ") && stderr.ends_with("steps.nl:4:19\n"), "{stderr}");
    let symbols = elf_symbols(&Platform::real().files.read(&executable).expect("the executable reads"));
    assert!(!symbols.iter().any(|(name, _, _)| name.starts_with("steps.climb(")), "no copy is left: {symbols:?}");
}

/// The linkage a module's function has before the passes, or its type where it has none.
fn linkage<'objects>(objects: &'objects [Object], module: &str, function: &str) -> &'objects str {
    let before = object(objects, module).passes.as_ref().expect("both sides were asked").before.as_str();
    let line = definition(before, function).expect("the module defines it");
    line.split_whitespace().nth(1).expect("a linkage or a type")
}

/// A file inlines within itself at `-O1`, so what it inlines and nobody else names goes, and no other file has a copy.
#[test]
fn a_dev_build_keeps_no_function_that_only_its_own_file_names() {
    let objects = steps_objects("dev_linkage", &ThreadExecutor::new(1), CodegenOptions::dev());
    assert_eq!(linkage(&objects, "main", "main.main("), "internal", "only main's module names it");
    assert_eq!(linkage(&objects, "steps", "steps.climb("), "i64", "main calls it where it is");
    assert_eq!(linkage(&objects, "steps", "steps.mix("), "i64");
    assert_eq!(linkage(&objects, "steps", "steps.fail("), "void", "a trap alone counts no instruction and is no copy");
    let main = object(&objects, "main").passes.as_ref().expect("both sides were asked");
    for function in ["steps.climb(", "steps.mix(", "steps.fail("] {
        assert_eq!(definition(&main.before, function), None, "main copies no function outside `std`: {function}");
    }
}

/// Two files ask for one instance of a third's generic function, and the main one keeps to itself a function too large
/// to inline, whose name a debugger still finds.
#[test]
fn a_dev_build_links_an_instance_two_files_need_and_keeps_the_names_of_its_own_functions() {
    let rounds = "    value = value ^ ((value & 65535) + 7);\n".repeat(200);
    let main = format!(
        "scope main;\n\nconst io := scope \"std/io\";\nconst left := scope \"left\";\nconst right := scope \
         \"right\";\n\nconst own := fn(seed: u64) -> u64 {{\n    let mut value := seed;\n{rounds}    return \
         value;\n}};\n\nconst main := fn() {{\n    if own(left.asked(20)) == own(right.asked(20)) {{ \
         io.println(\"same\"); }}\n}};\n"
    );
    let asked = "const shared := scope \"shared\";\n\npub const asked := fn(value: u64) -> u64 { return \
                 shared.kept(u64, value); };\n";
    let shared = "scope shared;\n\npub const kept := fn(T: type, value: T) -> T { return value; };\n";
    let source = program_source("dev_instances");
    let left = format!("scope left;\n\n{asked}");
    let right = format!("scope right;\n\n{asked}");
    for (name, text) in [("left.nl", left.as_str()), ("right.nl", right.as_str()), ("shared.nl", shared)] {
        Platform::real().files.write(&source.with_file_name(name), text.as_bytes()).expect("it writes");
    }
    let executable = program_build("dev_instances", main.as_bytes(), "dev");
    let ran = executable_run(&executable, None);
    assert_eq!((ran.code, String::from_utf8_lossy(&ran.stdout).as_ref()), (Some(0), "same\n"));
    let symbols = elf_symbols(&Platform::real().files.read(&executable).expect("the executable reads"));
    assert!(symbols.iter().any(|(name, _, _)| name.starts_with("main.own(")), "{symbols:?}");

    let executor = ThreadExecutor::new(1);
    let modules = fuzz::differential::modules_lower(&Platform::real(), &executor, &source).expect("it lowers");
    let texts = texts_before_passes(modules, CodegenOptions::dev());
    let instances: Vec<&str> = texts.iter().filter_map(|text| definition(text, "shared.kept")).collect();
    let [instance] = instances.as_slice() else { panic!("one module defines the instance: {instances:?}") };
    assert!(instance.starts_with("define i64 "), "two modules call it from outside: {instance}");
}

#[test]
fn a_function_is_external_only_where_another_module_calls_it() {
    let objects = steps_objects("release_linkage", &ThreadExecutor::new(1), CodegenOptions::release());
    let before = |name| object(&objects, name).passes.as_ref().expect("both sides were asked").before.as_str();
    assert_eq!(linkage(&objects, "main", "main.main("), "internal", "only main's module names it");
    assert_eq!(linkage(&objects, "steps", "steps.mix("), "i64", "main calls it where it is");
    assert_eq!(linkage(&objects, "steps", "steps.climb("), "linkonce_odr");
    assert_eq!(linkage(&objects, "main", "steps.climb("), "linkonce_odr");
    assert_eq!(definition(before("main"), "steps.mix("), None, "main copies no large function");
}

#[test]
fn a_function_named_by_a_constant_alone_is_copied_with_it() {
    let mut symbols = Symbols::default();
    let mut builder =
        FunctionBuilder::new(symbols.add(SymbolKind::Function, CALLEE_SYMBOL), &[], Type::class(Class::U32));
    let seven = builder.constant(Type::class(Class::U32), &7u32.to_le_bytes(), &[]);
    builder.return_value(Some(seven));
    let callee = Module { name: "callee".to_owned(), symbols, functions: vec![builder.finish()], entry: None };
    let options = CodegenOptions { passes: true, verify: true, ..CodegenOptions::release() };
    let modules = vec![Arc::new(holder_module()), Arc::new(callee)];
    let objects: Vec<Object> = modules_generate(&ThreadExecutor::new(1), modules, &options)
        .into_iter()
        .map(|object| object.expect("it generates"))
        .collect();
    let holder = object(&objects, "main").passes.as_ref().expect("both sides were asked").before.as_str();
    let copy = definition(holder, "main.callee(").expect("the holder's module copies the callee");
    assert!(copy.starts_with("define linkonce_odr i32 "), "{copy}");
}

/// The module `name` with the one function `function` gives, the program's entry where `is_entry`.
fn module_of(name: &str, is_entry: bool, function: impl FnOnce(&mut Symbols) -> IrFunction) -> Arc<Module> {
    let mut symbols = Symbols::default();
    let functions = vec![function(&mut symbols)];
    Arc::new(Module { name: name.to_owned(), symbols, functions, entry: is_entry.then_some(0) })
}

/// A block of data that holds the address of `target`, eight bytes after `mark`.
fn data_pointing_to(symbols: &mut Symbols, mark: u8, target: SymbolIndex) -> SymbolIndex {
    let mut bytes = [0; 16];
    bytes[0] = mark;
    let relocation = DataRelocation { offset: 8, addend: 0, symbol: Some(target) };
    let record = symbols.data_record(8, &bytes, &[relocation]);
    symbols.add(SymbolKind::Data, &record)
}

/// A function of a `u32` that adds seven to it `additions` times.
fn sevens_function(symbols: &mut Symbols, symbol: &[u8], additions: usize) -> IrFunction {
    let u32_type = Type::class(Class::U32);
    let mut builder = FunctionBuilder::new(symbols.add(SymbolKind::Function, symbol), &[u32_type], u32_type);
    let seven = builder.integer(Class::U32, 7);
    let mut sum = builder.argument(0);
    for _ in 0..additions {
        sum = builder.binary(Opcode::AddWrap, u32_type, sum, seven);
    }
    builder.return_value(Some(sum));
    builder.finish()
}

/// The modules' LLVM IR before any pass, which LLVM's verifier has passed.
fn texts_before_passes(modules: Vec<Arc<Module>>, options: CodegenOptions) -> Vec<String> {
    let options = CodegenOptions { passes: true, verify: true, ..options };
    let generated = modules_generate(&ThreadExecutor::new(1), modules, &options);
    let objects = generated.into_iter().map(|object| object.expect("it generates"));
    objects.filter_map(|object| object.passes).map(|passes| passes.before).collect()
}

const LARGE_SYMBOL: &[u8] = b"steps.large(u32) -> u32";
const SMALL_SYMBOL: &[u8] = b"small.small(u32) -> u32";

/// A constant's data names a function through a block it points into, R-070, and no instruction names either.
#[test]
fn a_function_named_by_a_constants_data_alone_is_in_reach_of_its_module() {
    let main = module_of("main", true, |symbols| {
        let mut builder =
            FunctionBuilder::new(symbols.add(SymbolKind::Function, b"main.main() -> void"), &[], Type::VOID);
        for name in [LARGE_SYMBOL, SMALL_SYMBOL] {
            let function = symbols.add(SymbolKind::Function, name);
            let inner = data_pointing_to(symbols, 1, function);
            let outer = data_pointing_to(symbols, 2, inner);
            builder.address(outer);
        }
        builder.return_value(None);
        builder.finish()
    });
    let steps = module_of("steps", false, |symbols| sevens_function(symbols, LARGE_SYMBOL, 64));
    let small = module_of("small", false, |symbols| sevens_function(symbols, SMALL_SYMBOL, 1));
    let modules = vec![main, steps, small];
    for mode in [CodegenOptions::dev(), CodegenOptions::release()] {
        let texts = texts_before_passes(modules.clone(), mode);
        let large = definition(&texts[1], "steps.large(").expect("its module defines it");
        assert!(large.starts_with("define i32 "), "main's data names it from outside: {large}");
    }
    let texts = texts_before_passes(modules.clone(), CodegenOptions::release());
    let copy = definition(&texts[0], "small.small(").expect("main copies the small one");
    assert!(copy.starts_with("define linkonce_odr i32 "), "{copy}");
    let texts = texts_before_passes(modules, CodegenOptions::dev());
    assert_eq!(definition(&texts[0], "small.small("), None, "`dev` copies functions of `std` alone");
    let small = definition(&texts[2], "small.small(").expect("its module defines it");
    assert!(small.starts_with("define i32 "), "main's data names it from outside: {small}");
}

/// Whatever holds the rest of a program without an entry, C code or another build, may name any function.
#[test]
fn every_function_of_a_part_of_a_program_stays_external() {
    let steps = module_of("steps", false, |symbols| sevens_function(symbols, LARGE_SYMBOL, 64));
    for mode in [CodegenOptions::dev(), CodegenOptions::release()] {
        let texts = texts_before_passes(vec![steps.clone()], mode);
        let large = definition(&texts[0], "steps.large(").expect("its module defines it");
        assert!(large.starts_with("define i32 "), "{large}");
    }
}

/// `debug` copies the small functions of `std` alone, and what their data names is another module's.
#[test]
fn a_function_named_by_the_data_of_a_copied_function_is_in_reach_of_the_copy() {
    const TABLE_SYMBOL: &[u8] = b"std.table.table() -> *u8";
    const NAMED_SYMBOL: &[u8] = b"std.named.named(u32) -> u32";
    let main = module_of("main", true, |symbols| {
        let function = symbols.add(SymbolKind::Function, b"main.main() -> void");
        let table = symbols.add(SymbolKind::Function, TABLE_SYMBOL);
        let mut builder = FunctionBuilder::new(function, &[], Type::VOID);
        builder.call(table, Type::class(Class::Pointer), &[]);
        builder.return_value(None);
        builder.finish()
    });
    let table = module_of("table", false, |symbols| {
        let function = symbols.add(SymbolKind::Function, TABLE_SYMBOL);
        let [large, named] = [LARGE_SYMBOL, NAMED_SYMBOL].map(|name| symbols.add(SymbolKind::Function, name));
        let inner = data_pointing_to(symbols, 1, named);
        let outer = data_pointing_to(symbols, 2, inner);
        let to_large = data_pointing_to(symbols, 3, large);
        let mut builder = FunctionBuilder::new(function, &[], Type::class(Class::Pointer));
        builder.address(to_large);
        let address = builder.address(outer);
        builder.return_value(Some(address));
        builder.finish()
    });
    let steps = module_of("steps", false, |symbols| sevens_function(symbols, LARGE_SYMBOL, 64));
    let named = module_of("named", false, |symbols| sevens_function(symbols, NAMED_SYMBOL, 1));
    let modules = vec![main, table, steps, named];
    for options in [CodegenOptions::host(), CodegenOptions::release()] {
        let texts = texts_before_passes(modules.clone(), options);
        let copy = definition(&texts[0], "std.named.named(").expect("main copies what its copy's data names");
        assert!(copy.starts_with("define linkonce_odr i32 "), "{copy}");
        let large = definition(&texts[2], "steps.large(").expect("its module defines it");
        assert!(large.starts_with("define i32 "), "two modules name it from outside: {large}");
    }
}

/// An address says nothing of a function's type, and the module writes it before the call that does.
#[test]
fn a_function_named_by_data_is_declared_as_its_calls_call_it() {
    let main = module_of("main", true, |symbols| {
        let function = symbols.add(SymbolKind::Function, b"main.main() -> void");
        let large = symbols.add(SymbolKind::Function, LARGE_SYMBOL);
        let data = data_pointing_to(symbols, 1, large);
        let u32_type = Type::class(Class::U32);
        let mut builder = FunctionBuilder::new(function, &[], Type::VOID);
        builder.address(data);
        let seven = builder.integer(Class::U32, 7);
        builder.call(large, u32_type, &[seven]);
        builder.return_value(None);
        builder.finish()
    });
    let steps = module_of("steps", false, |symbols| sevens_function(symbols, LARGE_SYMBOL, 64));
    for options in [CodegenOptions::release(), options_for("wasm64-unknown-unknown")] {
        let texts = texts_before_passes(vec![main.clone(), steps.clone()], options);
        assert!(texts[0].contains("declare i32 @\"steps.large(u32) -> u32\"(ptr, i32)"), "{}", texts[0]);
    }
}

/// The blocks of data of two modules have the same index in each one's symbols.
#[test]
fn a_copied_function_reads_the_data_of_its_own_module() {
    let main = module_of("main", true, |symbols| {
        let function = symbols.add(SymbolKind::Function, b"main.main() -> void");
        let record = symbols.data_record(1, b"main", &[]);
        let data = symbols.add(SymbolKind::Data, &record);
        let tables = symbols.add(SymbolKind::Function, b"tables.table() -> *u8");
        let mut builder = FunctionBuilder::new(function, &[], Type::VOID);
        builder.address(data);
        builder.call(tables, Type::class(Class::Pointer), &[]);
        builder.return_value(None);
        builder.finish()
    });
    let tables = module_of("tables", false, |symbols| {
        let function = symbols.add(SymbolKind::Function, b"tables.table() -> *u8");
        let record = symbols.data_record(1, b"table", &[]);
        let data = symbols.add(SymbolKind::Data, &record);
        let mut builder = FunctionBuilder::new(function, &[], Type::class(Class::Pointer));
        let address = builder.address(data);
        builder.return_value(Some(address));
        builder.finish()
    });
    let texts = texts_before_passes(vec![main, tables], CodegenOptions::release());
    let returned = |text: &str| {
        let line = text.lines().find(|line| line.trim_start().starts_with("ret ptr ")).expect("it returns an address");
        line.trim().to_owned()
    };
    assert!(returned(&texts[1]).contains("__nya_data_"), "{}", returned(&texts[1]));
    assert_eq!(returned(&texts[0]), returned(&texts[1]), "the copy returns what the function returns");
}

/// The module holds the address of a function that only a function it copies calls.
#[test]
fn a_copied_function_calls_what_its_new_module_knows_by_address_alone() {
    let main = module_of("main", true, |symbols| {
        let function = symbols.add(SymbolKind::Function, b"main.main() -> void");
        let large = symbols.add(SymbolKind::Function, LARGE_SYMBOL);
        let calling = symbols.add(SymbolKind::Function, b"calling.calling() -> u32");
        let mut builder = FunctionBuilder::new(function, &[], Type::VOID);
        builder.address(large);
        builder.call(calling, Type::class(Class::U32), &[]);
        builder.return_value(None);
        builder.finish()
    });
    let calling = module_of("calling", false, |symbols| {
        let u32_type = Type::class(Class::U32);
        let function = symbols.add(SymbolKind::Function, b"calling.calling() -> u32");
        let large = symbols.add(SymbolKind::Function, LARGE_SYMBOL);
        let mut builder = FunctionBuilder::new(function, &[], u32_type);
        let seven = builder.integer(Class::U32, 7);
        let sum = builder.call(large, u32_type, &[seven]);
        builder.return_value(Some(sum));
        builder.finish()
    });
    let steps = module_of("steps", false, |symbols| sevens_function(symbols, LARGE_SYMBOL, 64));
    let texts = texts_before_passes(vec![main, calling, steps], CodegenOptions::release());
    let call = "call i32 @\"steps.large(u32) -> u32\"(ptr %0, i32 7)";
    assert!(texts[0].contains(call), "the copy passes its argument and reads the result: {}", texts[0]);
}

/// A copy of a closure's code takes its environment where the code it copies does, R-053.
#[test]
fn a_closures_code_is_copied_with_its_environment() {
    let main = module_of("main", true, |symbols| {
        let function = symbols.add(SymbolKind::Function, b"main.main() -> void");
        let closure = symbols.add(SymbolKind::Function, b"unit.closure");
        let mut builder = FunctionBuilder::new(function, &[], Type::VOID);
        builder.address(closure);
        builder.return_value(None);
        builder.finish()
    });
    let texts = texts_before_passes(vec![main, Arc::new(closure_module())], CodegenOptions::release());
    let copy = texts[0].lines().find(|line| line.starts_with("define ") && line.contains("@unit.closure("));
    let copy = copy.unwrap_or_else(|| panic!("the closure is copied: {}", texts[0]));
    assert!(copy.starts_with("define linkonce_odr i32 ") && copy.contains("ptr nest "), "{copy}");
}

/// A `yield` names no symbol, and its function is still one another module calls, never copied, R-350.
#[test]
fn the_function_yield_calls_stays_external_for_the_modules_that_yield() {
    let void_function = |name: &str, symbol: &[u8], parameters: &[Type], is_yielding: bool| {
        let mut symbols = Symbols::default();
        let mut builder = FunctionBuilder::new(symbols.add(SymbolKind::Function, symbol), parameters, Type::VOID);
        if is_yielding {
            builder.yield_point(3);
        }
        builder.return_value(None);
        Module { name: name.to_owned(), symbols, functions: vec![builder.finish()], entry: is_yielding.then_some(0) }
    };
    let scheduler = void_function("scheduler", YIELD_SYMBOL.as_bytes(), &[Type::class(Class::U32)], false);
    let main = void_function("main", b"main.main() -> void", &[], true);
    let modules = vec![Arc::new(scheduler), Arc::new(main)];
    for mode in [CodegenOptions::dev(), CodegenOptions::release()] {
        let texts = texts_before_passes(modules.clone(), mode);
        let text = &texts[0];
        assert!(text.contains(&format!("define void @{YIELD_SYMBOL}(")), "external and defined: {text}");
    }
}

/// A mode that links functions as internal reads the linkages from the whole program, so a schedule could show in them.
fn objects_are_the_same_at_any_schedule(name: &str, mode: &CodegenOptions) {
    let one = steps_objects(name, &ThreadExecutor::new(1), mode.clone());
    assert!(one.len() >= 2, "the program has a module per file");
    assert_eq!(linkage(&one, "main", "main.main("), "internal", "a linkage the whole program decides");
    for threads in [2, 3, 8, 16] {
        assert_eq!(one, steps_objects(name, &ThreadExecutor::new(threads), mode.clone()), "{threads} threads");
    }
    for seed in 0..8 {
        assert_eq!(one, steps_objects(name, &SimulatedExecutor::new(Seed(seed)), mode.clone()), "schedule {seed}");
    }
}

#[test]
fn dev_objects_are_the_same_at_any_thread_count_and_schedule() {
    objects_are_the_same_at_any_schedule("dev_threads", &CodegenOptions::dev());
}

#[test]
fn release_objects_are_the_same_at_any_thread_count_and_schedule() {
    objects_are_the_same_at_any_schedule("release_threads", &CodegenOptions::release());
}

/// No path that goes on runs a trap's call, so the checks of a small function never keep it from inlining.
#[test]
fn a_function_of_many_checks_inlines_at_every_call() {
    let source = "scope main;\n\n@c_import(.{ library = \"c\" }) const rand: fn() -> u32;\n\n\
                  const blend := fn(a: u64, b: u64, c: u64) -> u64 {\n    return a * b + b * c + \
                  c * a + a * a + b * b + c * c - a - b;\n};\n\nconst main := fn() {\n    let first := \
                  blend(u64.(rand()), u64.(rand()), u64.(rand()));\n    let second := blend(first, first % 7, \
                  first % 9);\n    if second % 2 == 1 {\n        rand();\n    }\n};\n";
    let path = program_source("release_checks");
    let platform = Platform::real();
    platform.files.write(&path, source.as_bytes()).expect("it writes");
    let executor = ThreadExecutor::new(1);
    let modules = fuzz::differential::modules_lower(&platform, &executor, &path).expect("it lowers");
    let options = CodegenOptions { text: true, ..CodegenOptions::release() };
    let generated = modules_generate(&executor, modules, &options);
    let objects: Vec<Object> = generated.into_iter().map(|object| object.expect("it generates")).collect();
    let optimized = object(&objects, "main").text.as_deref().expect("text was asked");
    assert!(!optimized.contains("@\"main.blend("), "both calls inline and no body is left: {optimized}");
}
