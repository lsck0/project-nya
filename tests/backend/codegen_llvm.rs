//! `crates/backend/src/codegen_llvm.rs`: every opcode has codegen, the same IR gives byte-identical objects at 1, 2
//! and 8 threads, random valid IR of week 4's subset never panics codegen, and the emitted modules carry the context
//! pointer first and none of R-348's poison flags; and P1a's gate over programs `cli::run` builds: the calling
//! convention every nya function shares, the FastISel-shaped lowering of `debug` and the `*mut T` to `*T` narrowing
//! that emits nothing, read from the program's output, the `llvm` dump's IR and target machine, and the trace's
//! counters; `yield` is an opaque call at every level, R-350, an ordinary call is `notail` and a `tail_call`
//! `musttail`, R-390, and `release` inlines small `std` instances emitted `linkonce_odr`, R-069. P4's gate: `nya run`
//! in `debug` and `dev` compiles through ORC only the files its calls reach, a file whole at its first call, ahead of
//! time builds regenerate only an edited file's module, and ORC runs a module inside the compiler's own process, R-002,
//! R-069; `nya run` and `nya watch` in `debug` and `dev` generate only what runs, every other build, a cross-target one
//! included, every function, R-014.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use backend::codegen_llvm::{
    CallSlots, CodegenError, CodegenOptions, Jit, MODULE_FUNCTIONS_MAX, Object, module_generate, modules_generate,
};
use backend::ir::opcode::Opcode;
use backend::ir::{
    Class, FunctionBuilder, IrFunction, Module, SymbolIndex, SymbolKind, Symbols, Type, Value, module_verify,
};
use harness::jobs::{Executor, SimulatedExecutor, Spawner, ThreadExecutor};
use harness::sim::{Platform, ProcessCommand, Random, Seed, SeededTest, SimulatedConsole, files_remove, seeded_run};
use harness::trace::chrome_counter_total;

use fuzz::generate_ir::{hello_module, module_random, string_constant, string_layout};

use crate::{
    PROGRAM_DIRECTORY, arguments, executable_run, llvm_dump, platform_real_captured, program_build, program_run,
    program_write,
};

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
    let test = SeededTest { target: "backend", name: "codegen_llvm::codegen_random_ir_never_panics", seeds_full: 300 };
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

// ------------------------------------------------------------------------------- lazy and ahead of time, R-014

const LAZY_DIRECTORY: &str = "target/backend_tests/r014_lazy";
/// The public functions of the `Unused` program that nothing calls.
const LAZY_UNUSED_COUNT: u64 = 3;
const LAZY_OUTPUT: &str = "used\n";
/// What a watched program prints: `LAZY_OUTPUT`, then, once its `poll` is patched to return 1, `patched`. A restart
/// instead of a patch would print `LAZY_OUTPUT` twice.
const WATCHED_OUTPUT: &str = "used\npatched\n";
/// How long the editor of a watch session waits for the program's first line, in nanoseconds of the real clock.
const WATCH_START_WAIT_NS: u64 = 120_000_000_000;
const FUNCTIONS_COUNTER: &str = "codegen.functions";
const LAZY_PROGRAMS: [LazyProgram; 3] = [LazyProgram::Base, LazyProgram::Unused, LazyProgram::Guarded];

/// The three programs a lazy run is compared over. Each `main` calls `used`, which prints `LAZY_OUTPUT`, and holds a
/// branch its run never takes, since `write` to standard output returns 5.
#[derive(Clone, Copy, Debug)]
enum LazyProgram {
    /// The branch calls nothing.
    Base,
    /// `Base` and `LAZY_UNUSED_COUNT` public functions that nothing calls.
    Unused,
    /// The branch calls `never`, a function only that branch reaches, so a build that generates what the program can
    /// reach generates it, and one that generates a function at its first call does not.
    Guarded,
}

/// The source of `program`. With `watched`, `main` then polls `poll`, which returns `watched`, at a safe point until
/// it returns other than 0, and prints `patched`, so the program keeps running beside `nya watch` until an edit of
/// `poll` is patched into it.
fn lazy_program(program: LazyProgram, watched: Option<u8>) -> Vec<u8> {
    let mut source = String::from("scope main;\n\n");
    if watched.is_some() {
        source.push_str("const hot := scope \"std/hot\";\n\n");
    }
    source.push_str(
        "@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\npub const used := fn() -> s64 {\n    return write(1, \"used\\n\", 5);\n};\n",
    );
    let unused = if matches!(program, LazyProgram::Unused) { LAZY_UNUSED_COUNT } else { 0 };
    for index in 0..unused {
        source.push_str(&format!(
            "\npub const unused_{index} := fn() {{\n    let written := write(1, \"unused {index}\\n\", 9);\n}};\n"
        ));
    }
    let branch = match program {
        LazyProgram::Base | LazyProgram::Unused => "",
        LazyProgram::Guarded => {
            source.push_str("\nconst never := fn() {\n    let written := write(1, \"never\\n\", 6);\n};\n");
            "\n        never();"
        }
    };
    let poll = match watched {
        None => String::new(),
        Some(phase) => {
            source.push_str(&format!("\nconst poll := fn() -> u8 {{\n    return {phase};\n}};\n"));
            String::from(
                "\n    hot.safe_point();\n    let mut current := poll();\n    while current == 0 limit iterations 1000000000 {\n        hot.safe_point();\n        current = poll();\n    }\n    let patched := write(1, \"patched\\n\", 8);",
            )
        }
    };
    source.push_str(&format!(
        "\nconst main := fn() {{\n    let written := used();\n    if written < 0 {{\n        let failed := written;{branch}\n    }}{poll}\n}};\n"
    ));
    source.into_bytes()
}

/// What one `nya <command>` of a lazy program gave, from an empty `out/`.
struct LazyRun {
    code: u8,
    /// The program's standard output, its `output` events' texts joined in order.
    output: String,
    /// Every line `nya` wrote to the console, its diagnostics among them.
    console: String,
    functions_generated: u64,
}

/// The program's standard output so far, however its writes were split into `output` events.
fn program_output(console: &SimulatedConsole) -> String {
    String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect()
}

/// `nya <command>` of `program` under `-mode <mode>`, on `target` or the host. Under `nya watch` a second job saves the
/// edit of `poll` from 0 to 1 once the program printed `LAZY_OUTPUT`.
fn lazy_run(command: &str, mode: &str, target: Option<&str>, program: LazyProgram) -> LazyRun {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let name = format!("{command}_{mode}_{}_{program:?}", target.unwrap_or("host"));
    let directory = Path::new(LAZY_DIRECTORY).join(name);
    files_remove(platform.files.as_ref(), &directory).expect("the last run's files are removed");
    let source = directory.join("main.nl");
    let watched = command == "watch";
    platform.files.write(&source, &lazy_program(program, watched.then_some(0))).expect("the program writes");
    let trace_path = directory.join("trace.json");
    let mut words: Vec<String> = [
        command,
        &source.to_string_lossy(),
        "-mode",
        mode,
        "-format",
        "json",
        "-compiler_trace",
        &trace_path.to_string_lossy(),
    ]
    .map(str::to_owned)
    .into();
    if let Some(target) = target {
        words.extend(["-target".to_owned(), target.to_owned()]);
    }
    let finished = Arc::new(AtomicBool::new(false));
    let code: Arc<Mutex<Option<u8>>> = Arc::default();
    let (job_platform, job_console, job_finished, job_code) =
        (platform.clone(), console.clone(), finished.clone(), code.clone());
    ThreadExecutor::new(2).run(Box::new(move |spawner: &Spawner| {
        if watched {
            let (editor_platform, editor_finished) = (job_platform.clone(), job_finished.clone());
            spawner.spawn(Box::new(move |_: &Spawner| {
                let started_ns = editor_platform.clock.now_ns();
                while !editor_finished.load(Ordering::Acquire)
                    && editor_platform.clock.now_ns().saturating_sub(started_ns) < WATCH_START_WAIT_NS
                {
                    if program_output(&job_console).starts_with(LAZY_OUTPUT) {
                        let edited = lazy_program(program, Some(1));
                        editor_platform.files.write(&source, &edited).expect("the edit is saved");
                        return;
                    }
                    std::hint::spin_loop();
                }
            }));
        }
        let exit = cli::run(&words, &job_platform);
        *job_code.lock().unwrap_or_else(PoisonError::into_inner) = Some(exit);
        job_finished.store(true, Ordering::Release);
    }));
    let code = code.lock().unwrap_or_else(PoisonError::into_inner).expect("the command ran");
    let trace = platform.files.read(&trace_path).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let functions_generated = chrome_counter_total(&trace, FUNCTIONS_COUNTER)
        .unwrap_or_else(|| panic!("nya {command} -mode {mode} counted no generated function"));
    let console_text = String::from_utf8_lossy(&console.output()).into_owned();
    LazyRun { code, output: program_output(&console), console: console_text, functions_generated }
}

/// The three programs' runs under one command, each checked for exit code 0 and `output` when `output` is given.
fn lazy_runs(command: &str, mode: &str, target: Option<&str>, output: Option<&str>) -> [LazyRun; 3] {
    LAZY_PROGRAMS.map(|program| {
        let run = lazy_run(command, mode, target, program);
        if let Some(output) = output {
            assert_eq!((run.code, run.output.as_str()), (0, output), "nya {command} -mode {mode} of {program:?}");
        }
        run
    })
}

/// Lazy runs: the three programs generate the same functions, and some.
fn lazy_runs_generate_only_what_runs(runs: &[LazyRun; 3], what: &str) {
    let [base, unused, guarded] = runs;
    assert!(base.functions_generated > 0, "{what} generated no function");
    assert_eq!(
        (unused.functions_generated, guarded.functions_generated),
        (base.functions_generated, base.functions_generated),
        "{what} generated functions that never run"
    );
}

/// Ahead of time builds: each function nothing calls and the function only an untaken branch calls is generated.
fn ahead_of_time_generates_every_function(runs: &[LazyRun; 3], what: &str) {
    let [base, unused, guarded] = runs;
    assert_eq!(
        (unused.functions_generated, guarded.functions_generated),
        (base.functions_generated + LAZY_UNUSED_COUNT, base.functions_generated + 1),
        "{what} left a function ungenerated"
    );
}

/// The link of a target other than the host is R-012's at P8, so until then a cross-target build generates its
/// objects and exits 2 with `not supported yet: P8`, Failure modes in `COMPILER_SPEC.md`, and from P8 it links and
/// exits 0.
const CROSS_LINK_PHASE: &str = "not supported yet: P8";

/// The cross-target build reached the link: it exited 0, or 2 naming the phase its link lands in.
fn cross_build_reached_the_link(runs: &[LazyRun; 3], what: &str) {
    for run in runs {
        match run.code {
            0 => {}
            2 => assert!(
                run.console.contains(CROSS_LINK_PHASE),
                "{what} exited 2 without {CROSS_LINK_PHASE}: {}",
                run.console
            ),
            other => panic!("{what} exited {other}: {}", run.console),
        }
    }
}

/// Under `nya run` on the host in `debug` and `dev`, code generation is lazy: a function is generated at its first
/// call, while the program runs, so the compiler is beside it, and a cold start generates only what runs: functions
/// nothing calls and a function only an untaken branch calls add nothing. Every other build generates every function
/// ahead of time: `nya build` in `debug` and `dev`, `nya run` in `release`, and a cross-target `nya build`, to a 64-bit
/// Linux of the other architecture, in every mode, generate each of them, the control that shows each program has the
/// functions the lazy runs leave out. The lazy half comes first, so the test passes only once `nya run` is lazy.
#[test]
fn r014_run_in_debug_and_dev_generates_only_the_functions_that_run() {
    for mode in ["debug", "dev"] {
        let runs = lazy_runs("run", mode, None, Some(LAZY_OUTPUT));
        lazy_runs_generate_only_what_runs(&runs, &format!("nya run -mode {mode}"));
    }
    let ahead_of_time = [("build", "debug", ""), ("build", "dev", ""), ("run", "release", LAZY_OUTPUT)];
    for (command, mode, output) in ahead_of_time {
        let runs = lazy_runs(command, mode, None, Some(output));
        ahead_of_time_generates_every_function(&runs, &format!("nya {command} -mode {mode}"));
    }
    let target = if std::env::consts::ARCH == "aarch64" { "x86_64-linux" } else { "aarch64-linux" };
    for mode in ["debug", "dev", "release"] {
        let what = format!("nya build -mode {mode} -target {target}");
        let runs = lazy_runs("build", mode, Some(target), None);
        cross_build_reached_the_link(&runs, &what);
        ahead_of_time_generates_every_function(&runs, &what);
    }
}

/// Under `nya watch` on the host in `debug` and `dev`, code generation is lazy as under `nya run`, and the program
/// keeps running beside the compiler: an edit of `poll` saved while the program polls is patched into the running
/// program, which prints `used` once, so it was not rebuilt and restarted, and then `patched`. The three programs
/// generate the same functions, the patch's included. The session ends when the program does: `nya watch` exits with
/// the program's own code, R-337, and the program's poll loop is bounded by its `limit`, so a patch that never comes
/// ends the run in the limit's trap at its 1000000001st back edge, R-067, not a hang.
#[test]
fn r014_watch_in_debug_and_dev_generates_only_the_functions_that_run_beside_the_program() {
    for mode in ["debug", "dev"] {
        let runs = lazy_runs("watch", mode, None, Some(WATCHED_OUTPUT));
        lazy_runs_generate_only_what_runs(&runs, &format!("nya watch -mode {mode}"));
    }
}

// ------------------------------------------------------------------------------------- per file and ORC, P4

/// Where the P4 cases write their projects, one directory each, a single file's project root and `out/` beside it.
const ORC_DIRECTORY: &str = "target/backend_tests/orc";
/// The code `main` exits with through `helper.value()`, which `nya run` exits with too, R-337.
const PROGRAM_EXIT_CODE: u8 = 42;
/// The functions the large variants of `helper.nl` and `cold.nl` add.
const SPARE_FUNCTION_COUNT: u64 = 3;
const MODES_ORC: &[&str] = &["debug", "dev"];
/// A mode `nya run` builds ahead of time on the host, R-002; `release` is `-O2` over per-file modules from P3.
const MODES_AHEAD_OF_TIME: &[&str] = &["release"];
/// The `ThreadExecutor`'s workers in the case that reads which threads generated code.
const WORKER_COUNT: usize = 4;
/// The counter of the compile threads LLJIT was built with, recorded once when it starts.
const COMPILE_THREADS_COUNTER: &str = "codegen.jit_compile_threads";
/// The counter of the TargetMachines ORC created, one the first time a worker generates.
const TARGET_MACHINES_COUNTER: &str = "codegen.target_machines";

/// Calls `helper` always and `cold` never: `getpid` is never negative, and no build folds a C call.
const MAIN_SOURCE: &str = "scope main;

const helper := scope \"helper\";
const cold := scope \"cold\";

@c_import(.{ library = \"c\" })
const exit: fn(status: s32);

@c_import(.{ library = \"c\" })
const getpid: fn() -> s32;

const main := fn() {
    if getpid() < 0 {
        cold.report();
    }
    exit(helper.value());
};
";

/// `MAIN_SOURCE` with a fourth file, `extra.nl`, called on the branch no run takes.
const MAIN_SOURCE_FOUR_FILES: &str = "scope main;

const helper := scope \"helper\";
const cold := scope \"cold\";
const extra := scope \"extra\";

@c_import(.{ library = \"c\" })
const exit: fn(status: s32);

@c_import(.{ library = \"c\" })
const getpid: fn() -> s32;

const main := fn() {
    if getpid() < 0 {
        cold.report();
        extra.touch();
    }
    exit(helper.value());
};
";

const HELPER_SOURCE: &str = "scope helper;

pub const value := fn() -> s32 {
    return offset() + 2;
};

const offset := fn() -> s32 {
    return 40;
};
";

const COLD_SOURCE: &str = "scope cold;

pub const report := fn() {};
";

/// The fourth file of `MAIN_SOURCE_FOUR_FILES`: one function.
const EXTRA_SOURCE: &str = "scope extra;

pub const touch := fn() {};
";

/// `EXTRA_SOURCE` with a second function, which changes the file's hashes but not `touch`'s, so no caller of `touch`
/// that inlined it under `dev` changes, R-016.
const EXTRA_SOURCE_EDITED: &str = "scope extra;

pub const touch := fn() {};

pub const touched := fn() {};
";

/// The functions every large variant appends: `SPARE_FUNCTION_COUNT` of them, none called.
const SPARE_FUNCTIONS: &str = "
pub const spare_0 := fn() -> s32 {
    return 0;
};

pub const spare_1 := fn() -> s32 {
    return 1;
};

pub const spare_2 := fn() -> s32 {
    return 2;
};
";

/// What one command generated, read from its trace through the `codegen` row of `benches/budgets.toml`: each
/// `codegen` span is one LLVM module, and `codegen.functions` counts the functions they held.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Generated {
    modules: u64,
    functions: u64,
}

/// Removes every file under `path`, leaving its directories, so no earlier run's `out/` is read.
fn directory_clear(platform: &Platform, path: &Path) {
    let Ok(entries) = platform.files.read_dir(path) else {
        return;
    };
    for entry in entries {
        if platform.files.read_dir(&entry).is_ok() {
            directory_clear(platform, &entry);
        } else {
            platform.files.remove_file(&entry).expect("an old file is removed");
        }
    }
}

/// The three files every case starts from: `main.nl` calling into `helper.nl` and, never, `cold.nl`.
fn three_files<'a>(main: &'a str, helper: &'a str, cold: &'a str) -> [(&'static str, &'a str); 3] {
    [("main.nl", main), ("helper.nl", helper), ("cold.nl", cold)]
}

/// Writes each named source into the case's directory, cleared first with its `out/`, and returns `main.nl`'s path.
fn project_write(platform: &Platform, case: &str, files: &[(&str, &str)]) -> PathBuf {
    let directory = Path::new(ORC_DIRECTORY).join(case);
    directory_clear(platform, &directory);
    for (name, source) in files {
        platform.files.write(&directory.join(name), source.as_bytes()).expect("the source is written");
    }
    directory.join("main.nl")
}

/// The executable `nya build` writes beside `main`, R-001.
fn executable_path(main: &Path) -> PathBuf {
    main.with_file_name("out").join("bin").join("main")
}

/// Runs `nya <command> <main> -mode <mode> <extra>` with its trace on and returns its exit code and trace events.
fn command_traced(
    platform: &Platform,
    command: &str,
    main: &Path,
    mode: &str,
    extra: &[&str],
) -> (u8, Vec<serde_json::Value>) {
    let trace_path = main.with_file_name("trace.json");
    let main_text = main.to_str().expect("the path is UTF-8");
    let trace_text = trace_path.to_str().expect("the path is UTF-8");
    let line: Vec<String> = [command, main_text, "-mode", mode, "-compiler_trace", trace_text]
        .iter()
        .chain(extra)
        .map(|word| (*word).to_owned())
        .collect();
    let code = cli::run(&line, platform);
    let trace = platform.files.read(&trace_path).expect("the trace is written");
    let mut trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let events = trace["traceEvents"].take();
    let serde_json::Value::Array(events) = events else { panic!("the trace has its events") };
    (code, events)
}

/// The running total a counter reached, its last `C` event; `None` when the command never recorded it.
fn counter_total(events: &[serde_json::Value], name: &str) -> Option<u64> {
    events
        .iter()
        .rev()
        .filter(|event| event["name"] == name && event["ph"] == "C")
        .find_map(|event| event["args"]["value"].as_u64())
}

/// The `codegen` spans a trace began.
fn codegen_spans(events: &[serde_json::Value]) -> impl Iterator<Item = &serde_json::Value> {
    events.iter().filter(|event| event["name"] == "codegen" && event["ph"] == "B")
}

/// `command_traced`, read as what it generated.
fn command_generated(platform: &Platform, command: &str, main: &Path, mode: &str) -> (u8, Generated) {
    let (code, events) = command_traced(platform, command, main, mode, &[]);
    let modules = codegen_spans(&events).count() as u64;
    let functions = counter_total(&events, "codegen.functions").unwrap_or(0);
    (code, Generated { modules, functions })
}

/// Runs the executable a build wrote beside `main` and returns its exit code.
fn executable_exit_code(platform: &Platform, main: &Path) -> Option<i32> {
    let command = ProcessCommand {
        program: executable_path(main),
        arguments: Vec::new(),
        directory: None,
        environment: Vec::new(),
    };
    platform.processes.run(&command).expect("the executable runs").code
}

#[test]
fn r002_run_in_debug_and_dev_never_generates_a_file_no_call_reaches() {
    let platform = Platform::real();
    let cold_large = format!("{COLD_SOURCE}{SPARE_FUNCTIONS}");
    for mode in MODES_ORC {
        let small = project_write(&platform, "r002_cold_small", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
        let large = project_write(&platform, "r002_cold_large", &three_files(MAIN_SOURCE, HELPER_SOURCE, &cold_large));
        let (code, run_small) = command_generated(&platform, "run", &small, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode {mode} exits with the program's code");
        let (code, run_large) = command_generated(&platform, "run", &large, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode {mode} exits with the program's code");
        for main in [&small, &large] {
            assert!(
                !platform.files.exists(&executable_path(main)),
                "nya run -mode {mode} runs through ORC and writes no executable"
            );
        }
        assert_ne!(run_small.modules, 0, "nya run -mode {mode} generated the functions its calls reached");
        assert_eq!(
            run_large, run_small,
            "nya run -mode {mode} generated functions of `cold.nl`, which no call reaches"
        );
        let small = project_write(&platform, "r002_cold_small", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
        let large = project_write(&platform, "r002_cold_large", &three_files(MAIN_SOURCE, HELPER_SOURCE, &cold_large));
        let (code, build_small) = command_generated(&platform, "build", &small, mode);
        assert_eq!(code, 0, "nya build -mode {mode}");
        let (code, build_large) = command_generated(&platform, "build", &large, mode);
        assert_eq!(code, 0, "nya build -mode {mode}");
        for main in [&small, &large] {
            assert!(platform.files.exists(&executable_path(main)), "nya build -mode {mode} writes the executable");
        }
        assert_eq!(
            build_large,
            Generated { modules: build_small.modules, functions: build_small.functions + SPARE_FUNCTION_COUNT },
            "nya build -mode {mode} generates every function ahead of time, `cold.nl`'s included"
        );
    }
    for mode in MODES_AHEAD_OF_TIME {
        let small = project_write(&platform, "r002_cold_small", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
        let large = project_write(&platform, "r002_cold_large", &three_files(MAIN_SOURCE, HELPER_SOURCE, &cold_large));
        let (code, run_small) = command_generated(&platform, "run", &small, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode {mode} exits with the program's code");
        let (code, run_large) = command_generated(&platform, "run", &large, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode {mode} exits with the program's code");
        for main in [&small, &large] {
            assert!(
                platform.files.exists(&executable_path(main)),
                "nya run -mode {mode} builds the executable ahead of time and runs it"
            );
        }
        assert_eq!(
            run_large,
            Generated { modules: run_small.modules, functions: run_small.functions + SPARE_FUNCTION_COUNT },
            "nya run -mode {mode} generates every function ahead of time, `cold.nl`'s included"
        );
    }
}

#[test]
fn r069_run_first_call_compiles_the_called_files_functions_in_one_module() {
    let platform = Platform::real();
    let helper_large = format!("{HELPER_SOURCE}{SPARE_FUNCTIONS}");
    let cold_large = format!("{COLD_SOURCE}{SPARE_FUNCTIONS}");
    for mode in MODES_ORC {
        let called =
            project_write(&platform, "r069_helper_large", &three_files(MAIN_SOURCE, &helper_large, COLD_SOURCE));
        let uncalled =
            project_write(&platform, "r069_cold_large", &three_files(MAIN_SOURCE, HELPER_SOURCE, &cold_large));
        let (code, run_called) = command_generated(&platform, "run", &called, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode {mode} exits with the program's code");
        let (code, run_uncalled) = command_generated(&platform, "run", &uncalled, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode {mode} exits with the program's code");
        for main in [&called, &uncalled] {
            assert!(
                !platform.files.exists(&executable_path(main)),
                "nya run -mode {mode} runs through ORC and writes no executable"
            );
        }
        assert_eq!(
            run_called,
            Generated { modules: run_uncalled.modules, functions: run_uncalled.functions + SPARE_FUNCTION_COUNT },
            "the first call into `helper.nl` under nya run -mode {mode} compiles all its functions, the uncalled spares \
             included, in its one module, while the spares of `cold.nl`, which no call reaches, are never generated"
        );
    }
}

#[test]
fn r069_debug_and_dev_cache_each_files_module_and_regenerate_only_an_edited_file() {
    let platform = Platform::real();
    for mode in MODES_ORC {
        let main = project_write(
            &platform,
            "r069_four_files",
            &[
                ("main.nl", MAIN_SOURCE_FOUR_FILES),
                ("helper.nl", HELPER_SOURCE),
                ("cold.nl", COLD_SOURCE),
                ("extra.nl", EXTRA_SOURCE),
            ],
        );
        let three = project_write(&platform, "r069_three_files", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
        let (code, cold_three) = command_generated(&platform, "build", &three, mode);
        assert_eq!(code, 0, "a cold nya build -mode {mode} of three files");
        let (code, cold) = command_generated(&platform, "build", &main, mode);
        assert_eq!(code, 0, "a cold nya build -mode {mode}");
        assert_eq!(
            cold,
            Generated { modules: cold_three.modules + 1, functions: cold_three.functions + 1 },
            "a cold nya build -mode {mode} generates one module per file ahead of time: `extra.nl` adds one module \
             holding its one function"
        );
        let (code, warm) = command_generated(&platform, "build", &main, mode);
        assert_eq!(code, 0, "a warm nya build -mode {mode}");
        assert_eq!(
            warm,
            Generated { modules: 0, functions: 0 },
            "an unchanged nya build -mode {mode} takes every file's object from `out/cache/`, R-017"
        );
        assert_eq!(executable_exit_code(&platform, &main), Some(i32::from(PROGRAM_EXIT_CODE)));
        let extra = main.with_file_name("extra.nl");
        platform.files.write(&extra, EXTRA_SOURCE_EDITED.as_bytes()).expect("the edit is written");
        let (code, edited) = command_generated(&platform, "build", &main, mode);
        assert_eq!(code, 0, "nya build -mode {mode} after an edit to `extra.nl`");
        assert_eq!(
            edited,
            Generated { modules: 1, functions: 2 },
            "nya build -mode {mode} regenerates only `extra.nl`'s module, both its functions, and takes the other \
             files' objects from `out/cache/`"
        );
        assert_eq!(executable_exit_code(&platform, &main), Some(i32::from(PROGRAM_EXIT_CODE)));
    }
}

#[test]
fn r069_orc_generates_on_the_executors_threads_with_no_fastisel_fallback() {
    let platform = Platform::real();
    let threads = WORKER_COUNT.to_string();
    let main = project_write(&platform, "r069_orc_threads", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
    let (code, events) = command_traced(&platform, "run", &main, "debug", &["-compiler_threads", &threads]);
    assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode debug exits with the program's code");
    assert!(!platform.files.exists(&executable_path(&main)), "nya run -mode debug runs through ORC");
    let caller = events
        .iter()
        .find(|event| event["name"] == "cli.command")
        .map(|event| event["tid"].clone())
        .expect("the command's log event names the thread that called nya");
    let codegen_threads: Vec<&serde_json::Value> = codegen_spans(&events).map(|event| &event["tid"]).collect();
    assert_ne!(codegen_threads.len(), 0, "nya run -mode debug generated the functions its calls reached");
    assert!(
        codegen_threads.iter().all(|thread| **thread != caller),
        "every module is generated on a worker of the executor, never on the calling thread: {codegen_threads:?}"
    );
    assert_eq!(
        counter_total(&events, COMPILE_THREADS_COUNTER),
        Some(0),
        "LLJIT is built with no compile threads of its own, so every thread the compiler runs is the executor's"
    );
    let mut generating: Vec<String> = codegen_threads.iter().map(ToString::to_string).collect();
    generating.sort();
    generating.dedup();
    assert_eq!(
        counter_total(&events, TARGET_MACHINES_COUNTER),
        Some(generating.len() as u64),
        "ORC holds one TargetMachine per worker that generated: {generating:?}"
    );
    assert_eq!(
        counter_total(&events, FALLBACK_COUNTER),
        Some(0),
        "ORC's small PIC code model leaves FastISel no fallback"
    );
}

#[test]
fn r069_orc_reuses_its_workers_target_machine_across_compilations() {
    let platform = Platform::real();
    let main = project_write(&platform, "r069_orc_reuse", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
    let (code, events) = command_traced(&platform, "run", &main, "debug", &["-compiler_threads", "1"]);
    assert_eq!(code, PROGRAM_EXIT_CODE, "nya run -mode debug exits with the program's code");
    let modules = codegen_spans(&events).count();
    assert!(modules >= 2, "the first calls into `main.nl` and `helper.nl` compile one module each: {modules}");
    assert_eq!(
        counter_total(&events, TARGET_MACHINES_COUNTER),
        Some(1),
        "the one worker's TargetMachine generates all {modules} modules, created once and reused"
    );
}

/// `jit.value(a, b)` is `jit.successor(a) * b` over `s64`, two functions of one module.
fn jit_module() -> Module {
    let mut symbols = Symbols::default();
    let s64_type = Type::class(Class::S64);
    let value = symbols.add(SymbolKind::Function, b"jit.value");
    let successor = symbols.add(SymbolKind::Function, b"jit.successor");
    let mut successor_builder = FunctionBuilder::new(successor, &[s64_type], s64_type);
    let one = successor_builder.integer(Class::S64, 1);
    let parameter = successor_builder.parameter(0);
    let next = successor_builder.binary(Opcode::Add, s64_type, parameter, one);
    successor_builder.return_value(Some(next));
    let mut value_builder = FunctionBuilder::new(value, &[s64_type, s64_type], s64_type);
    let (left, right) = (value_builder.parameter(0), value_builder.parameter(1));
    let next = value_builder.call(successor, s64_type, &[left]);
    let product = value_builder.binary(Opcode::Mul, s64_type, next, right);
    value_builder.return_value(Some(product));
    Module {
        name: "jit".to_owned(),
        symbols,
        functions: vec![value_builder.finish(), successor_builder.finish()],
        entry: None,
    }
}

#[test]
fn r069_orc_runs_a_module_in_the_compilers_own_process() {
    let module = jit_module();
    assert_eq!(module_verify(&module), Ok(()));
    let mut jit = Jit::new(&CodegenOptions::host()).expect("an LLJIT starts on the host");
    jit.module_add(Arc::new(module)).expect("the module compiles and links through ORC");
    assert_eq!(jit.call(b"jit.value", &[6, 7]), Ok(49));
    assert_eq!(jit.call(b"jit.successor", &[(-1_i64).cast_unsigned()]), Ok(0));
    assert_eq!(jit.call(b"jit.value", &[(-3_i64).cast_unsigned(), 7]), Ok((-14_i64).cast_unsigned()));
}

#[test]
fn r069_orc_places_jit_code_and_the_call_table_in_its_reserved_range() {
    let mut jit = Jit::new(&CodegenOptions::host()).expect("an LLJIT starts on the host");
    let reserved = jit.reserved();
    assert!(reserved.start < reserved.end, "the JIT reserves its address range at its start: {reserved:x?}");
    jit.module_add(Arc::new(jit_module())).expect("the module compiles and links through ORC");
    assert_eq!(jit.reserved(), reserved, "adding a module keeps the reserved range");
    let table = jit.call_table();
    assert!(table.start < table.end, "the call table holds a slot per added function: {table:x?}");
    assert!(
        reserved.start <= table.start && table.end <= reserved.end,
        "the call table {table:x?} lies in the reserved range {reserved:x?}"
    );
    for symbol in [&b"jit.value"[..], b"jit.successor"] {
        let address = jit.symbol_address(symbol).expect("the added function has an address");
        assert!(reserved.contains(&address), "the code at {address:#x} lies in the reserved range {reserved:x?}");
        assert!(!table.contains(&address), "the code at {address:#x} lies outside the call table {table:x?}");
    }
}

// ----------------------------------------------------------------------------------------- programs through the driver

const FIRST_LIGHT_PATH: &str = "examples/first_light/main.nl";
const HELLO_PATH: &str = "examples/hello/main.nl";
const FALLBACK_COUNTER: &str = "codegen.fastisel_fallbacks";
const FALLBACK_APART_COUNTER: &str = "codegen.fastisel_fallbacks_apart";
const FUNCTION_COUNTER: &str = "codegen.functions";
/// The symbol `codegen_llvm.rs` emits for C's entry, the `empty_context` temporary; every other definition is a nya
/// function.
const C_ENTRY_SYMBOL: &str = "main";
/// The types R-294 lets a value have: register-sized scalars and pointers.
const VALUE_TYPES: &[&str] = &["i8", "i16", "i32", "i64", "float", "double", "ptr"];
/// The intrinsics FastISel selects on `x86_64` and `aarch64`, each name matched whole or before its type suffix.
const INTRINSICS_SELECTED: &[&str] = &[
    "llvm.sadd.with.overflow",
    "llvm.uadd.with.overflow",
    "llvm.ssub.with.overflow",
    "llvm.usub.with.overflow",
    "llvm.smul.with.overflow",
    "llvm.umul.with.overflow",
    "llvm.memcpy",
    "llvm.memset",
    "llvm.trap",
    "llvm.dbg.declare",
    "llvm.dbg.value",
    "llvm.lifetime.start",
    "llvm.lifetime.end",
];
const CALLING_CONVENTIONS: &[&str] =
    &["fastcc", "tailcc", "coldcc", "ghccc", "swiftcc", "swifttailcc", "preserve_mostcc", "preserve_allcc", "cc"];
const MEMORY_PASSING: &[&str] = &["byval", "inalloca", "preallocated", "sret"];

/// A program in core forms that holds a struct in memory, passes it by pointer, keeps a `b8` in a local and a field,
/// branches on both and calls a C function.
const CORE_SOURCE: &str = "scope main;

const Sample := struct {
    value: u64;
    valid: b8;
};

const sample_check := fn(sample: *mut Sample, limit: u64) -> b8 {
    let below := sample.value < limit;
    sample.valid = below;
    return below;
};

const main := fn() {
    let mut sample: Sample = .{ value = 3, valid = false };
    let mut seen: b8 = sample_check(&mut sample, 10);
    switch seen {
        case true { decimal_put(sample.value + 1); }
        case false { decimal_put(0); }
    }
    switch sample.valid {
        case true { seen = false; }
        case false {}
    }
    let newline: u64 = 10;
    let written := byte_write(1, &newline, 1);
};
";

/// Each counter's total in a Chrome trace, the last value its `C` events carry.
fn counter_totals(trace: &serde_json::Value) -> BTreeMap<String, u64> {
    let mut totals = BTreeMap::new();
    for event in trace["traceEvents"].as_array().into_iter().flatten() {
        if event["ph"] == "C"
            && let (Some(name), Some(value)) = (event["name"].as_str(), event["args"]["value"].as_u64())
        {
            totals.insert(name.to_owned(), value);
        }
    }
    totals
}

/// `nya build <path> -mode debug -compiler_trace <trace>` with `extra` appended: the exit code and the trace's counter
/// totals.
fn build_counters(name: &str, path: &str, extra: &[&str]) -> (u8, BTreeMap<String, u64>) {
    let (platform, _console) = platform_real_captured();
    let trace_path = Path::new(PROGRAM_DIRECTORY).join(name).join("trace.json");
    let trace_text = trace_path.to_string_lossy().into_owned();
    let mut line = vec!["build", path, "-mode", "debug", "-compiler_trace", &trace_text];
    line.extend_from_slice(extra);
    let code = cli::run(&arguments(&line), &platform);
    let trace = platform.files.read(&trace_path).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    (code, counter_totals(&trace))
}

/// The LLVM IR text of each module an `llvm` dump holds.
fn module_texts(dumps: &[serde_json::Value]) -> Vec<String> {
    dumps.iter().map(|dump| dump["text"].as_str().expect("an llvm dump carries its module's IR").to_owned()).collect()
}

/// The words of an IR line, split at blanks and at the punctuation types and operands sit between.
fn words(line: &str) -> Vec<&str> {
    line.split(|character: char| character.is_whitespace() || ",(){}[]<>*".contains(character))
        .filter(|word| !word.is_empty())
        .collect()
}

/// `text` split at the commas outside any bracket.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_i32;
    let mut start = 0;
    for (index, character) in text.char_indices() {
        match character {
            '(' | '[' | '{' | '<' => depth += 1,
            ')' | ']' | '}' | '>' => depth -= 1,
            ',' if depth == 0 => {
                parts.push(text[start..index].trim());
                start = index + 1;
            }
            _ => {}
        }
    }
    let last = text[start..].trim();
    if !last.is_empty() {
        parts.push(last);
    }
    parts
}

/// The text between the bracket opening at `open` and the one closing it.
fn bracketed(text: &str, open: usize) -> &str {
    let mut depth = 0_i32;
    for (index, character) in text[open..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return &text[open + 1..open + index];
                }
            }
            _ => {}
        }
    }
    &text[open + 1..]
}

/// Where the name `@name(` or `%name(` that a call or definition applies starts and where its `(` is, the first such
/// name after `from`.
fn applied_name(line: &str, from: usize) -> Option<(usize, usize)> {
    let bytes = line.as_bytes();
    for open in (from..line.len()).filter(|index| bytes[*index] == b'(') {
        let mut start = open;
        if start > 0 && bytes[start - 1] == b'"' {
            start -= 1;
            while start > 0 && bytes[start - 1] != b'"' {
                start -= 1;
            }
            start = start.saturating_sub(1);
        }
        while start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || b"._$-".contains(&bytes[start - 1])) {
            start -= 1;
        }
        if start > 0 && start < open && (bytes[start - 1] == b'@' || bytes[start - 1] == b'%') {
            return Some((start - 1, open));
        }
    }
    None
}

/// A name as written after its sigil, quotes removed.
fn name_text(raw: &str) -> String {
    raw[1..].trim_matches('"').to_owned()
}

/// One call in an IR line: the callee's name, `@` for a direct callee, and its arguments.
struct Call {
    callee: String,
    direct: bool,
    arguments: Vec<String>,
}

fn call_parse(line: &str) -> Option<Call> {
    let position = line.find("call ")?;
    let (start, open) = applied_name(line, position)?;
    let arguments = split_top_level(bracketed(line, open)).into_iter().map(str::to_owned).collect();
    Some(Call { callee: name_text(&line[start..open]), direct: line.as_bytes()[start] == b'@', arguments })
}

/// One `define` of a module: its name, its header line and its body's lines.
struct Function {
    name: String,
    header: String,
    parameters: Vec<String>,
    body: Vec<String>,
}

fn functions_parse(text: &str) -> Vec<Function> {
    let mut functions = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if !line.starts_with("define ") {
            continue;
        }
        let (start, open) = applied_name(line, 0).expect("a definition names its function");
        let parameters = split_top_level(bracketed(line, open)).into_iter().map(str::to_owned).collect();
        let body = lines.by_ref().take_while(|body_line| *body_line != "}").map(str::to_owned).collect();
        functions.push(Function { name: name_text(&line[start..open]), header: line.to_owned(), parameters, body });
    }
    functions
}

/// The first word of a typed operand or parameter: its type.
fn type_word(operand: &str) -> &str {
    operand.split_whitespace().next().unwrap_or_default()
}

fn intrinsic_selected(name: &str) -> bool {
    INTRINSICS_SELECTED.iter().any(|selected| name == *selected || name.starts_with(&format!("{selected}.")))
}

/// An instruction line without its trailing metadata attachments, `, !dbg !5` and the like, which a debug build adds.
fn attachments_strip(line: &str) -> &str {
    let mut instruction = line;
    while let Some((head, tail)) = instruction.rsplit_once(", !") {
        let attachment: Vec<&str> = tail.split_whitespace().collect();
        let named = attachment.len() == 2
            && attachment[0].bytes().all(|byte| byte.is_ascii_alphanumeric() || b"._".contains(&byte))
            && attachment[1].starts_with('!');
        if !named {
            break;
        }
        instruction = head;
    }
    instruction
}

/// Every place `text` breaks R-294's shape: a value of a type that is not a register-sized scalar or a pointer, an
/// aggregate value, an `i1` outside a branch's condition, an intrinsic FastISel does not select, and a definition
/// without `no-builtins`.
fn shape_violations(text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    let mut attribute_groups: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("attributes ")
            && let Some((group, attributes)) = rest.split_once(" = ")
        {
            attribute_groups.insert(group.to_owned(), attributes.to_owned());
        }
    }
    let mut overflow_results = BTreeSet::new();
    for raw in text.lines() {
        let line = attachments_strip(raw.trim());
        let mut search = line;
        while let Some(position) = search.find("@llvm.") {
            let name: String = search[position + 1..]
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '.' || *character == '_')
                .collect();
            if !intrinsic_selected(&name) {
                violations.push(format!("an intrinsic FastISel does not select, `{name}`: {line}"));
            }
            search = &search[position + 1..];
        }
        if line.is_empty() || line.starts_with(['!', ';']) || line.starts_with("attributes ") {
            continue;
        }
        if line.starts_with("source_filename") || line.starts_with("target ") {
            continue;
        }
        let intrinsic_declaration = line.starts_with("declare") && line.contains("@llvm.");
        if (line.starts_with("define ") || line.starts_with("declare ")) && !intrinsic_declaration {
            let (start, open) = applied_name(line, 0).expect("a declaration names its function");
            let return_type = words(&line[..start]).last().copied().unwrap_or_default();
            if return_type != "void" && !VALUE_TYPES.contains(&return_type) {
                violations.push(format!("a return type that is no register-sized scalar or pointer: {line}"));
            }
            for parameter in split_top_level(bracketed(line, open)) {
                let parameter_type = type_word(parameter);
                if parameter_type != "..." && !VALUE_TYPES.contains(&parameter_type) {
                    violations.push(format!("a parameter that is no register-sized scalar or pointer: {line}"));
                }
            }
            if line.starts_with("define ") {
                let after = &line[open + bracketed(line, open).len() + 2..];
                let marked = after.contains("\"no-builtins\"")
                    || words(after)
                        .iter()
                        .filter(|word| word.starts_with('#'))
                        .any(|group| attribute_groups.get(*group).is_some_and(|set| set.contains("\"no-builtins\"")));
                if !marked {
                    violations.push(format!("a definition with library function recognition on: {line}"));
                }
            }
            continue;
        }
        if intrinsic_declaration {
            continue;
        }
        let overflow_call = line.contains(".with.overflow.");
        if overflow_call && let Some((result, _)) = line.split_once(" = ") {
            overflow_results.insert(result.trim().to_owned());
        }
        if line.contains("insertvalue ") {
            violations.push(format!("an aggregate built as a value: {line}"));
        }
        if let Some((_, operand)) = line.split_once("extractvalue ") {
            let aggregate = operand.rsplit_once("} ").map(|(_, rest)| rest).unwrap_or(operand);
            let register = aggregate.split(',').next().unwrap_or_default().trim();
            if !overflow_results.contains(register) {
                violations.push(format!("an aggregate read as a value from no overflow intrinsic: {line}"));
            }
        }
        let memory_operand = line
            .split_once(" = load ")
            .map(|(_, operand)| ("load", operand))
            .or_else(|| line.strip_prefix("store ").map(|operand| ("store", operand)))
            .or_else(|| line.strip_prefix("ret ").map(|operand| ("ret", operand)));
        if let Some((keyword, operand)) = memory_operand {
            let operand = operand.trim_start_matches("atomic ").trim_start_matches("volatile ");
            let operand_type = type_word(operand).trim_end_matches(',');
            if !(VALUE_TYPES.contains(&operand_type) || (keyword == "ret" && operand_type == "void")) {
                violations.push(format!("a {keyword} of a type that is no register-sized scalar or pointer: {line}"));
            }
        }
        if let Some(call) = call_parse(line)
            && !call.callee.starts_with("llvm.")
        {
            for argument in &call.arguments {
                if !VALUE_TYPES.contains(&type_word(argument)) {
                    violations.push(format!("an argument that is no register-sized scalar or pointer: {line}"));
                }
            }
        }
        let branch = line.starts_with("br i1 ");
        let conversion = line.contains("zext i1 ") || (line.contains("trunc ") && line.ends_with(" to i1"));
        let overflow_flag = overflow_call || line.contains("extractvalue ");
        if words(line).contains(&"i1") && !(branch || conversion || overflow_flag) {
            violations.push(format!("an i1 outside a branch's condition: {line}"));
        }
    }
    violations
}

/// Every place a module breaks R-315: a nya function whose first parameter is not the context pointer in a register
/// under the default convention, a nya call that does not pass its caller's context first or drops an argument, a C
/// call with an argument beyond its C signature's, and a nya function reading a thread-local slot.
fn context_violations(text: &str, c_arities: &[(&str, usize)]) -> Vec<String> {
    let mut violations = Vec::new();
    let functions = functions_parse(text);
    let arities: BTreeMap<&str, usize> =
        functions.iter().map(|function| (function.name.as_str(), function.parameters.len())).collect();
    let thread_locals: Vec<String> = text
        .lines()
        .filter(|line| line.starts_with('@') && line.contains(" thread_local "))
        .filter_map(|line| line.split_once(" = ").map(|(name, _)| name.to_owned()))
        .collect();
    for function in &functions {
        let nya = function.name != C_ENTRY_SYMBOL;
        let context = function.parameters.first().map(String::as_str).unwrap_or_default();
        if nya {
            let header_words = words(&function.header);
            if type_word(context) != "ptr" || MEMORY_PASSING.iter().any(|word| words(context).contains(word)) {
                violations.push(format!("`{}` takes no context pointer first: {}", function.name, function.header));
            }
            if header_words.iter().any(|word| CALLING_CONVENTIONS.contains(word)) {
                violations.push(format!("`{}` leaves the default convention: {}", function.name, function.header));
            }
        }
        let context_register = context.split_whitespace().last().unwrap_or_default();
        for line in &function.body {
            if nya
                && (line.contains("llvm.threadlocal.address") || thread_locals.iter().any(|slot| line.contains(slot)))
            {
                violations.push(format!("`{}` reads a thread-local slot: {}", function.name, line.trim()));
            }
            let Some(call) = call_parse(line) else { continue };
            if !call.direct {
                continue;
            }
            if let Some(arity) = arities.get(call.callee.as_str()).filter(|_| call.callee != C_ENTRY_SYMBOL) {
                let first = call.arguments.first().map(String::as_str).unwrap_or_default();
                let passes_context = if nya {
                    first.split_whitespace().collect::<Vec<_>>() == ["ptr", context_register]
                } else {
                    type_word(first) == "ptr"
                };
                if !passes_context || call.arguments.len() != *arity {
                    violations.push(format!("a nya call without its context first: {}", line.trim()));
                }
            }
            if let Some((_, arity)) = c_arities.iter().find(|(name, _)| *name == call.callee)
                && call.arguments.len() != *arity
            {
                violations.push(format!("a C call passing other than its {arity} arguments: {}", line.trim()));
            }
        }
    }
    violations
}

#[test]
fn r294_debug_build_of_first_light_counts_zero_fastisel_fallbacks() {
    let (code, totals) = build_counters("r294_first_light", FIRST_LIGHT_PATH, &[]);
    assert_eq!(code, 0, "first_light builds in debug");
    assert!(totals.get(FUNCTION_COUNTER).is_some_and(|functions| *functions > 0), "codegen counts its functions");
    assert_eq!(totals.get(FALLBACK_COUNTER), Some(&0), "FastISel selects every function of first_light");
}

#[test]
fn r294_fallbacks_are_counted_from_llvm_and_windows_argument_lowering_apart() {
    let (_code, totals) = build_counters("r294_windows_fallbacks", HELLO_PATH, &["-target", "x86_64-windows"]);
    let functions = totals.get(FUNCTION_COUNTER).copied().unwrap_or(0);
    assert!(functions > 0, "codegen counts hello's functions for x86_64-windows: {totals:?}");
    assert_eq!(
        totals.get(FALLBACK_APART_COUNTER),
        Some(&functions),
        "every function's argument lowering falls back on x86_64-windows and is counted apart: {totals:?}"
    );
    assert_eq!(totals.get(FALLBACK_COUNTER), Some(&0), "no fallback of hello is a performance bug: {totals:?}");
}

#[test]
fn r294_debug_ir_holds_only_what_fastisel_selects() {
    let (platform, console) = platform_real_captured();
    let path = program_write(&platform, "r294_core_shape", CORE_SOURCE);
    let (code, dumps) = llvm_dump(&platform, &console, &path, &[]);
    assert_eq!(code, 0, "the core program builds in debug");
    let texts = module_texts(&dumps);
    assert_eq!(texts.len(), 1, "one file is one module");
    assert!(texts[0].contains("define "), "the module defines the program's functions: {}", texts[0]);
    let violations = shape_violations(&texts[0]);
    assert!(violations.is_empty(), "the core program's IR is shaped for FastISel: {violations:#?}");
    let (platform, console) = platform_real_captured();
    let (code, dumps) = llvm_dump(&platform, &console, FIRST_LIGHT_PATH, &[]);
    assert_eq!(code, 0, "first_light builds in debug");
    let texts = module_texts(&dumps);
    assert!(!texts.is_empty(), "first_light lowers to at least one module");
    let violations: Vec<String> = texts.iter().flat_map(|text| shape_violations(text)).collect();
    assert!(violations.is_empty(), "first_light's IR is shaped for FastISel: {violations:#?}");
}

/// Every `-target` pair R-012 builds for, the target table's rows.
const TARGETS: &[&str] = &[
    "x86_64-linux",
    "aarch64-linux",
    "riscv64-linux",
    "x86_64-none",
    "aarch64-none",
    "riscv64-none",
    "aarch64-android",
    "x86_64-android",
    "riscv64-android",
    "x86_64-windows",
    "aarch64-windows",
    "wasm64-web",
];

/// A program that reaches neither `std` nor C, so it lowers for every target alike.
const EMPTY_SOURCE: &[u8] = b"scope main;\n\nconst main := fn() {};\n";

#[test]
fn r294_each_o0_target_machine_selects_fastisel_and_never_globalisel() {
    let path = Path::new(PROGRAM_DIRECTORY).join("r294_target_machines").join("main.nl");
    for target in TARGETS {
        let fast_isel = !target.starts_with("riscv64-");
        let (platform, console) = platform_real_captured();
        platform.files.write(&path, EMPTY_SOURCE).expect("the program writes");
        let (_code, dumps) = llvm_dump(&platform, &console, &path.to_string_lossy(), &["-target", target]);
        assert!(!dumps.is_empty(), "the empty program lowers to a module for {target}");
        for dump in &dumps {
            assert_eq!(
                (dump["target"].as_str(), dump["fast_isel"].as_bool(), dump["global_isel"].as_bool()),
                (Some(*target), Some(fast_isel), Some(false)),
                "the -O0 TargetMachine of {target}: {dump}"
            );
        }
    }
}

#[test]
fn r315_nya_calls_keep_every_argument_beside_the_context_and_c_calls_take_none() {
    let source = "scope main;

const eight := fn(first: u64, second: u64, third: u64, fourth: u64, fifth: u64, sixth: u64, seventh: u64, eighth: u64) {
    decimal_put(first);
    byte_put(32);
    decimal_put(second);
    byte_put(32);
    decimal_put(third);
    byte_put(32);
    decimal_put(fourth);
    byte_put(32);
    decimal_put(fifth);
    byte_put(32);
    decimal_put(sixth);
    byte_put(32);
    decimal_put(seventh);
    byte_put(32);
    decimal_put(eighth);
    byte_put(10);
};

const relay := fn(first: u64, second: u64, third: u64, fourth: u64, fifth: u64, sixth: u64, seventh: u64, eighth: u64) {
    eight(first, second, third, fourth, fifth, sixth, seventh, eighth);
    let mark: u64 = 33;
    let written := byte_write(1, &mark, 1);
    byte_put(10);
};

const main := fn() {
    relay(1, 2, 3, 4, 5, 6, 7, 8);
};
";
    let (code, output) = program_run("r315_context", source);
    assert_eq!(code, 0, "the program builds and runs: {output:?}");
    assert_eq!(output, "1 2 3 4 5 6 7 8\n!\n", "every nya argument and the C call's byte arrive in their place");
    let (platform, console) = platform_real_captured();
    let path = program_write(&platform, "r315_context_ir", source);
    let (code, dumps) = llvm_dump(&platform, &console, &path, &[]);
    assert_eq!(code, 0, "the program builds in debug");
    let texts = module_texts(&dumps);
    assert_eq!(texts.len(), 1, "one file is one module");
    let functions = functions_parse(&texts[0]);
    let nya_count = functions.iter().filter(|function| function.name != C_ENTRY_SYMBOL).count();
    assert!(nya_count >= 5, "eight, relay, main, byte_put and decimal_put are defined: {}", texts[0]);
    let eight_calls = functions
        .iter()
        .flat_map(|function| function.body.iter())
        .filter_map(|line| call_parse(line))
        .filter(|call| {
            call.arguments.len() == 9 && call.arguments[1..].iter().all(|argument| type_word(argument) == "i64")
        })
        .count();
    assert_eq!(eight_calls, 2, "relay's and main's calls pass the context and their eight u64s: {}", texts[0]);
    let violations = context_violations(&texts[0], &[("write", 3)]);
    assert!(violations.is_empty(), "every nya function takes the context first and C calls none: {violations:#?}");
}

/// The instructions a pointer passed to a call is computed by, inside `body`: the one defining `register`, then those
/// defining its operands, each with its registers written `%`, so two computations compare by shape alone.
fn computation(body: &[String], register: &str) -> Vec<String> {
    let mut shapes = Vec::new();
    let mut pending = vec![register.to_owned()];
    let mut seen = BTreeSet::new();
    while let Some(current) = pending.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        let prefix = format!("{current} = ");
        let Some(definition) =
            body.iter().map(|line| attachments_strip(line.trim())).find(|line| line.starts_with(&prefix))
        else {
            continue;
        };
        let operation = &definition[prefix.len()..];
        let mut shape = String::new();
        let mut rest = operation;
        while let Some(position) = rest.find('%') {
            shape.push_str(&rest[..=position]);
            let name: String = rest[position + 1..]
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || "._-".contains(*character))
                .collect();
            pending.push(format!("%{name}"));
            rest = &rest[position + 1 + name.len()..];
        }
        shape.push_str(rest);
        shapes.push(shape);
    }
    shapes
}

#[test]
fn r047_a_star_mut_pointer_narrows_to_a_star_pointer_emitting_no_code() {
    let source = "scope main;

const look := fn(value: *u32) {};

const change := fn(value: *mut u32) {};

const main := fn() {
    let mut count: u32 = 0;
    look(&mut count);
    change(&mut count);
};
";
    let (platform, console) = platform_real_captured();
    let path = program_write(&platform, "r047_narrowing_ir", source);
    let (code, dumps) = llvm_dump(&platform, &console, &path, &[]);
    assert_eq!(code, 0, "the program builds in debug");
    let texts = module_texts(&dumps);
    assert_eq!(texts.len(), 1, "one file is one module");
    let functions = functions_parse(&texts[0]);
    let pointer_calls: Vec<(&Function, String)> = functions
        .iter()
        .flat_map(|function| function.body.iter().map(move |line| (function, line)))
        .filter_map(|(function, line)| {
            let call = call_parse(line)?;
            let typed = call.arguments.len() == 2 && call.arguments.iter().all(|argument| type_word(argument) == "ptr");
            let pointer = call.arguments.last()?.split_whitespace().last()?.to_owned();
            typed.then_some((function, pointer))
        })
        .collect();
    assert_eq!(pointer_calls.len(), 2, "main's two calls pass the context and one pointer: {}", texts[0]);
    let (narrowing_function, narrowing) = &pointer_calls[0];
    let (exact_function, exact) = &pointer_calls[1];
    assert_eq!(narrowing_function.name, exact_function.name, "both calls are main's: {}", texts[0]);
    let narrowing_computation = computation(&narrowing_function.body, narrowing);
    assert!(!narrowing_computation.is_empty(), "`&mut count` is computed in main: {}", texts[0]);
    assert_eq!(
        narrowing_computation,
        computation(&exact_function.body, exact),
        "`&mut count` for a *u32 is computed as for a *mut u32, nothing narrowing it: {}",
        texts[0]
    );
}

// ------------------------------------------------------------------------------------------------------- yield

/// The `yield` row of nya IR's table, R-350.
fn yield_opcode() -> Opcode {
    Opcode::ALL.iter().copied().find(|opcode| opcode.name() == "yield").expect("nya IR declares `yield`, R-350")
}

/// The loop's trip count in `unit.counted`, small enough that `-O2` would unroll a loop of plain calls fully.
const COUNTED_TRIPS: u128 = 4;
/// The site of `unit.counted`'s one `yield`.
const COUNTED_SITE: u32 = 4;

/// `unit.f(u32) -> u32`: a yield at site 1, a doubling, a `mul_wrap` whose value nothing reads, and yields at sites 2,
/// 2 and 3, each a `yield` with its site number as the first operand; and `unit.counted(u32) -> u32`, a loop of
/// `COUNTED_TRIPS` iterations whose body is one yield at `COUNTED_SITE`, which unrolling would copy.
fn yield_module() -> Module {
    let yield_opcode = yield_opcode();
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.f");
    let u32_type = Type::class(Class::U32);
    let mut builder = FunctionBuilder::new(symbol, &[u32_type], u32_type);
    let value = builder.parameter(0);
    builder.instruction_push(yield_opcode, Type::VOID, [1, Value::NONE.0]);
    let doubled = builder.binary(Opcode::AddWrap, u32_type, value, value);
    builder.binary(Opcode::MulWrap, u32_type, doubled, value);
    for site in [2, 2, 3] {
        builder.instruction_push(yield_opcode, Type::VOID, [site, Value::NONE.0]);
    }
    builder.return_value(Some(doubled));
    let straight = builder.finish();
    let counted_symbol = symbols.add(SymbolKind::Function, b"unit.counted");
    let mut builder = FunctionBuilder::new(counted_symbol, &[u32_type], u32_type);
    let zero = builder.integer(Class::U32, 0);
    let (one, trips) = (builder.integer(Class::U32, 1), builder.integer(Class::U32, COUNTED_TRIPS));
    builder.jump(1, &[zero]);
    builder.block_begin(&[u32_type]);
    let index = builder.argument(0);
    builder.instruction_push(yield_opcode, Type::VOID, [COUNTED_SITE, Value::NONE.0]);
    let next = builder.binary(Opcode::AddWrap, u32_type, index, one);
    let more = builder.compare(Opcode::CompareLt, next, trips);
    builder.branch(more, (1, &[next]), (2, &[]));
    builder.block_begin(&[]);
    builder.return_value(Some(next));
    Module { name: "unit".to_owned(), symbols, functions: vec![straight, builder.finish()], entry: None }
}

/// The body lines of the function `name` in a module's LLVM IR text.
fn function_body<'text>(text: &'text str, name: &str) -> Vec<&'text str> {
    let definition = format!("@{name}(");
    let mut lines = text.lines().skip_while(|line| !(line.starts_with("define") && line.contains(&definition)));
    assert!(lines.next().is_some(), "`{name}` is defined: {text}");
    lines.take_while(|line| *line != "}").collect()
}

/// The calls in `body` that are not LLVM intrinsics: the module calls nothing else, so each is a `yield`, R-350.
fn yield_calls(body: &[&str]) -> usize {
    body.iter().filter(|line| line.contains("call ") && !line.contains("@llvm.")).count()
}

#[test]
fn r350_yield_is_an_opaque_call_llvm_neither_removes_nor_duplicates() {
    let module = Arc::new(yield_module());
    assert_eq!(module_verify(&module), Ok(()), "the yields verify");
    let debug = options_with_text();
    let release = CodegenOptions { verify: true, text: true, ..CodegenOptions::release() };
    for (mode, options, multiply_kept) in [("-O0", debug, true), ("-O2", release, false)] {
        let mut results = modules_generate(&ThreadExecutor::new(1), vec![module.clone()], &options);
        let object = results.remove(0).unwrap_or_else(|error| panic!("{mode}: the yields generate: {error}"));
        let text = object.text.expect("text was asked");
        let body = function_body(&text, "unit.f");
        assert_eq!(yield_calls(&body), 4, "{mode}: one opaque call per yield, none removed or merged: {text}");
        let multiply = body.iter().any(|line| line.contains(" mul "));
        assert_eq!(multiply, multiply_kept, "{mode}: the unread `mul_wrap` stays only without optimization: {text}");
        let counted = function_body(&text, "unit.counted");
        assert_eq!(yield_calls(&counted), 1, "{mode}: the loop's yield is never duplicated by unrolling: {text}");
    }
}

// ------------------------------------------------------------------------------------------- tail calls, R-390

/// `unit.<name>(count: u64, steps: u64) -> u64`: `steps` when `count` is 0, else itself on `count - 1` and
/// `steps + 1`, an ordinary `call` whose result it returns or, with `tail`, a `tail_call`.
fn countdown_function(symbols: &mut Symbols, name: &str, tail: bool) -> IrFunction {
    let symbol = symbols.add(SymbolKind::Function, format!("unit.{name}").as_bytes());
    let u64_type = Type::class(Class::U64);
    let mut builder = FunctionBuilder::new(symbol, &[u64_type, u64_type], u64_type);
    let (count, steps) = (builder.parameter(0), builder.parameter(1));
    let (zero, one) = (builder.integer(Class::U64, 0), builder.integer(Class::U64, 1));
    let done = builder.compare(Opcode::CompareEq, count, zero);
    builder.branch(done, (1, &[]), (2, &[]));
    builder.block_begin(&[]);
    builder.return_value(Some(steps));
    builder.block_begin(&[]);
    let rest = builder.binary(Opcode::SubWrap, u64_type, count, one);
    let taken = builder.binary(Opcode::AddWrap, u64_type, steps, one);
    if tail {
        builder.tail_call(symbol, &[rest, taken]);
    } else {
        let result = builder.call(symbol, u64_type, &[rest, taken]);
        builder.return_value(Some(result));
    }
    builder.finish()
}

/// The calls in `body` that are not LLVM intrinsics.
fn nya_calls<'text>(body: &[&'text str]) -> Vec<&'text str> {
    body.iter().copied().filter(|line| line.contains("call ") && !line.contains("@llvm.")).collect()
}

#[test]
fn r390_ordinary_calls_carry_no_tail_marker_and_tail_calls_are_musttail() {
    let mut symbols = Symbols::default();
    let ordinary = countdown_function(&mut symbols, "ordinary", false);
    let tailing = countdown_function(&mut symbols, "tailing", true);
    let module = Arc::new(Module { name: "unit".to_owned(), symbols, functions: vec![ordinary, tailing], entry: None });
    assert_eq!(module_verify(&module), Ok(()), "the calls verify");
    let release = CodegenOptions { verify: true, text: true, ..CodegenOptions::release() };
    for (mode, options) in [("-O0", options_with_text()), ("-O2", release)] {
        let mut results = modules_generate(&ThreadExecutor::new(1), vec![module.clone()], &options);
        let object = results.remove(0).unwrap_or_else(|error| panic!("{mode}: the calls generate: {error}"));
        let text = object.text.expect("text was asked");
        let ordinary = function_body(&text, "unit.ordinary");
        let calls = nya_calls(&ordinary);
        assert_eq!(calls.len(), 1, "{mode}: the self call stays a call, no `tailcallelim` loop: {text}");
        assert!(calls[0].contains("notail call "), "{mode}: an ordinary call is `notail`: {}", calls[0]);
        let tailing = function_body(&text, "unit.tailing");
        let calls = nya_calls(&tailing);
        assert_eq!(calls.len(), 1, "{mode}: one call in the tail calling function: {text}");
        assert!(calls[0].contains("musttail call "), "{mode}: a `tail_call` is `musttail`: {}", calls[0]);
        let after = tailing.iter().position(|line| *line == calls[0]).and_then(|at| tailing.get(at + 1));
        assert!(after.is_some_and(|line| line.trim_start().starts_with("ret ")), "{mode}: `ret` follows: {text}");
        let musttails = text.lines().filter(|line| line.contains("musttail ")).count();
        assert_eq!(musttails, 1, "{mode}: `musttail` marks the `tail_call` alone: {text}");
    }
}

// --------------------------------------------------------------------------------------------- release, R-069

/// A `for` over a `Range(u64)`, whose walk calls `std/core`'s `Range.next`, an instance under 64 IR instructions.
const RANGE_SOURCE: &[u8] = b"scope ranges;

const io := scope \"std/io\";

const triangle := fn(count: u64) -> u64 {
    let mut total: u64 = 0;
    for index in 0..count {
        total += index;
    }
    return total;
};

const main := fn() {
    if triangle(100) == 4950 {
        io.print_line(\"4950\");
    } else {
        io.print_line(\"wrong\");
    }
};
";

const ELF_SECTION_SYMBOLS: u32 = 2;
const ELF_BINDING_WEAK: u8 = 2;

/// Each symbol of an ELF64 little-endian file's `.symtab`: its name, whether it is defined and its binding.
fn elf_symbols(bytes: &[u8]) -> Vec<(String, bool, u8)> {
    let word = |at: usize, width: usize| -> usize {
        let field = bytes.get(at..at + width).expect("the field lies in the file");
        field.iter().rev().fold(0, |value, byte| (value << 8) | usize::from(*byte))
    };
    assert_eq!(bytes.get(..6), Some(&b"\x7fELF\x02\x01"[..]), "an ELF64 little-endian file");
    let (sections, section_size, section_count) = (word(0x28, 8), word(0x3a, 2), word(0x3c, 2));
    let mut symbols = Vec::new();
    for index in 0..section_count {
        let header = sections + index * section_size;
        if word(header + 4, 4) != ELF_SECTION_SYMBOLS as usize {
            continue;
        }
        let (start, size, entry_size) = (word(header + 0x18, 8), word(header + 0x20, 8), word(header + 0x38, 8));
        let strings = word(sections + word(header + 0x28, 4) * section_size + 0x18, 8);
        for symbol in (start..start + size).step_by(entry_size) {
            let name_start = strings + word(symbol, 4);
            let name_bytes = bytes.get(name_start..).expect("the name lies in the file");
            let name_end = name_bytes.iter().position(|byte| *byte == 0).expect("a name ends in a zero byte");
            let name = String::from_utf8_lossy(&name_bytes[..name_end]).into_owned();
            symbols.push((name, word(symbol + 6, 2) != 0, bytes[symbol + 4] >> 4));
        }
    }
    symbols
}

#[test]
fn r069_release_inlines_range_next_and_emits_it_linkonce_odr() {
    let platform = Platform::real();
    let mut range_next = Vec::new();
    for mode in ["debug", "release"] {
        let executable = program_build(&format!("r069_ranges_{mode}"), RANGE_SOURCE, mode);
        let output = executable_run(&executable, None);
        assert_eq!((String::from_utf8_lossy(&output.stdout).into_owned(), output.code), ("4950\n".to_owned(), Some(0)));
        let bytes = platform.files.read(&executable).expect("the executable reads");
        let symbols = elf_symbols(&bytes);
        assert!(
            symbols.iter().any(|(name, defined, _)| name == "main" && *defined),
            "{mode}: the symbol table is kept"
        );
        let instances: Vec<(String, bool, u8)> =
            symbols.into_iter().filter(|(name, _, _)| name.contains("Range") && name.contains(".next")).collect();
        range_next.push((mode, instances));
    }
    let (_, debug) = &range_next[0];
    assert!(!debug.is_empty(), "debug: the `Range.next` instance is emitted into the caller's module");
    for (name, defined, binding) in debug {
        assert!(*defined && *binding == ELF_BINDING_WEAK, "debug: `{name}` is linkonce_odr, a weak definition");
    }
    let (_, release) = &range_next[1];
    assert!(release.is_empty(), "release: `-O2` inlined every `Range.next` call, so no instance is left: {release:?}");
}

// ---------------------------------------------------------------------------------------------- call table, R-019

const CALLER_SYMBOL: &[u8] = b"main.caller() -> u32";
const CALLEE_SYMBOL: &[u8] = b"main.callee() -> u32";

/// `main.callee` returns 7 and `main.caller` calls it twice and adds the results.
fn calls_module() -> Module {
    let mut symbols = Symbols::default();
    let caller = symbols.add(SymbolKind::Function, CALLER_SYMBOL);
    let callee = symbols.add(SymbolKind::Function, CALLEE_SYMBOL);
    let u32_type = Type::class(Class::U32);
    let mut builder = FunctionBuilder::new(callee, &[], u32_type);
    let seven = builder.integer(Class::U32, 7);
    builder.return_value(Some(seven));
    let callee_function = builder.finish();
    let mut builder = FunctionBuilder::new(caller, &[], u32_type);
    let first = builder.call(callee, u32_type, &[]);
    let second = builder.call(callee, u32_type, &[]);
    let sum = builder.binary(Opcode::AddWrap, u32_type, first, second);
    builder.return_value(Some(sum));
    let caller_function = builder.finish();
    Module { name: "main".to_owned(), symbols, functions: vec![caller_function, callee_function], entry: None }
}

/// The text of the function `symbol` defines, from its `define` line to its closing brace.
fn function_text<'text>(text: &'text str, symbol: &[u8]) -> &'text str {
    let header = format!("@\"{}\"(", String::from_utf8_lossy(symbol));
    let start = text
        .lines()
        .find(|line| line.starts_with("define") && line.contains(&header))
        .and_then(|line| text.find(line))
        .unwrap_or_else(|| panic!("the module defines {header}: {text}"));
    let end = text[start..].find("\n}").map_or(text.len(), |end| start + end + 2);
    &text[start..end]
}

const CALL_TABLE: &str = "@__nya_call_table";
/// The size of one call table slot, a pointer, in bytes.
const SLOT_BYTES: u64 = 8;

/// The size in bytes of the LLVM type `text` a `getelementptr` indexes over: `ptr`, an integer or an array of them.
fn type_bytes(text: &str, line: &str) -> u64 {
    let text = text.trim();
    if text == "ptr" {
        return SLOT_BYTES;
    }
    if let Some(bits) = text.strip_prefix('i').and_then(|bits| bits.parse::<u64>().ok()) {
        return bits.div_ceil(8);
    }
    let inner = text.strip_prefix('[').and_then(|text| text.strip_suffix(']'));
    let (count, element) = inner
        .and_then(|inner| inner.split_once(" x "))
        .unwrap_or_else(|| panic!("the call table is indexed over a type of known size, not `{text}`: {line}"));
    let count: u64 = count.trim().parse().unwrap_or_else(|_| panic!("an array type's count is a number: {line}"));
    count * type_bytes(element, line)
}

/// The slot a line's `getelementptr` into the call table addresses, in whichever form LLVM prints it: an instruction
/// or a constant expression, with or without `inbounds` and the other flags, over `ptr`, `i8` or an array type.
fn call_table_slot(line: &str, function: &str) -> u64 {
    let table = line.find(CALL_TABLE).unwrap_or_else(|| panic!("the line reads the call table: {line}"));
    let gep = line[..table].rfind("getelementptr").unwrap_or_else(|| {
        panic!("the call table is read through a getelementptr, no raw address: {line}\n{function}")
    });
    let words = line[gep + "getelementptr".len()..table].split_whitespace();
    let source = words.skip_while(|word| matches!(*word, "inbounds" | "nuw" | "nusw")).collect::<Vec<_>>().join(" ");
    let source = source.trim_start_matches('(').trim_start();
    let source = source.strip_suffix("ptr").map(str::trim_end).and_then(|source| source.strip_suffix(','));
    let source = source.unwrap_or_else(|| panic!("a getelementptr names its source type, then the table: {line}"));
    let mut stride = type_bytes(source, line);
    let element = source.trim().strip_prefix('[').and_then(|text| text.strip_suffix(']'));
    let element = element.and_then(|inner| inner.split_once(" x ")).map(|(_, element)| element.to_owned());
    let mut offset = 0;
    let indices = line[table + CALL_TABLE.len()..].split([')', ';', '!']).next().unwrap_or_default();
    for (position, index) in indices.split(',').map(str::trim).filter(|index| !index.is_empty()).enumerate() {
        let value = index
            .split_whitespace()
            .last()
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or_else(|| panic!("a call table index is a constant: {line}"));
        if position == 1 {
            stride = type_bytes(
                element.as_deref().unwrap_or_else(|| panic!("a second index is into an array: {line}")),
                line,
            );
        }
        assert!(position < 2, "a call table address has at most two indices: {line}");
        offset += value * stride;
    }
    assert_eq!(offset % SLOT_BYTES, 0, "a call table address falls on a slot: {line}");
    offset / SLOT_BYTES
}

/// The call slots of this file's symbols: the caller 0, the callee 1, the holder 2.
fn call_slots() -> CallSlots {
    let slots = CallSlots::new();
    assert_eq!(slots.slot(CALLER_SYMBOL), 0, "the first symbol takes slot 0");
    assert_eq!(slots.slot(CALLEE_SYMBOL), 1, "a new symbol is appended");
    assert_eq!(slots.slot(CALLER_SYMBOL), 0, "a known symbol keeps its slot");
    assert_eq!(slots.slot(HOLDER_SYMBOL), 2, "the next new symbol comes after the last");
    slots
}

#[test]
fn r019_orc_calls_go_through_slots_and_ahead_of_time_calls_directly() {
    let module = Arc::new(calls_module());
    let direct_call = "notail call i32 @\"main.callee() -> u32\"(ptr %0)";
    let orc_options = CodegenOptions { verify: true, text: true, ..CodegenOptions::orc(Arc::new(call_slots())) };
    let orc = module_generate(&module, &orc_options).expect("the ORC module generates");
    let orc_text = orc.text.expect("text was asked");
    let caller = function_text(&orc_text, CALLER_SYMBOL);
    assert_eq!(caller.matches("notail call i32 %").count(), 2, "both calls are indirect: {caller}");
    let slots: Vec<u64> =
        caller.lines().filter(|line| line.contains(CALL_TABLE)).map(|line| call_table_slot(line, caller)).collect();
    assert!(!slots.is_empty(), "the calls load their callee from the call table: {caller}");
    assert!(
        slots.iter().all(|slot| *slot == 1),
        "every call table read is the callee's slot 1, not {slots:?}: {caller}"
    );
    assert_eq!(caller.matches(direct_call).count(), 0, "no call names the callee's address: {caller}");
    let ahead = module_generate(&module, &options_with_text()).expect("the ahead of time module generates");
    let ahead_text = ahead.text.expect("text was asked");
    assert_eq!(ahead_text.matches(direct_call).count(), 2, "ahead of time calls are direct: {ahead_text}");
    assert!(!ahead_text.contains("__nya_call_table"), "an ahead of time build has no call table: {ahead_text}");
}

const HOLDER_SYMBOL: &[u8] = b"main.holder() -> void";

/// `main.holder` makes the constant `Hooks.{ on_frame = callee }`, an 8-byte struct of one function value, whose
/// callee another module defines.
fn holder_module() -> Module {
    let mut symbols = Symbols::default();
    let holder = symbols.add(SymbolKind::Function, HOLDER_SYMBOL);
    let callee = symbols.add(SymbolKind::Function, CALLEE_SYMBOL);
    let mut builder = FunctionBuilder::new(holder, &[], Type::VOID);
    let hooks = builder.layout_add(8, 8, &[(0, Type::class(Class::Pointer))]);
    builder.constant(hooks, &[0; 8], &[(0, callee)]);
    builder.return_value(None);
    Module { name: "main".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

#[test]
fn r019_function_value_in_a_constant_is_its_slot_under_orc_and_its_address_ahead_of_time() {
    let module = Arc::new(holder_module());
    let callee = "@\"main.callee() -> u32\"";
    let orc_options = CodegenOptions { verify: true, text: true, ..CodegenOptions::orc(Arc::new(call_slots())) };
    let orc = module_generate(&module, &orc_options).expect("the ORC module generates");
    let orc_text = orc.text.expect("text was asked");
    assert!(
        orc_text.contains("<{ [8 x i8] c\"\\01\\00\\00\\00\\00\\00\\00\\00\" }>"),
        "under ORC the stored value is the callee's slot index 1: {orc_text}"
    );
    assert!(!orc_text.contains(callee), "under ORC no constant holds the callee's address: {orc_text}");
    let ahead = module_generate(&module, &options_with_text()).expect("the ahead of time module generates");
    let ahead_text = ahead.text.expect("text was asked");
    assert!(
        ahead_text.contains(&format!("<{{ ptr {callee} }}>")),
        "ahead of time the stored value is the callee's address: {ahead_text}"
    );
    assert!(!ahead_text.contains("__nya_call_table"), "an ahead of time build has no call table: {ahead_text}");
}
