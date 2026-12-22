//! `crates/backend/src/codegen_llvm.rs`: every opcode has codegen, the same IR gives byte-identical objects at 1, 2
//! and 8 threads, random valid IR of week 4's subset never panics codegen, and the emitted modules carry the context
//! pointer first and none of R-348's poison flags; and P1a's gate over programs `cli::run` builds: the calling
//! convention every nya function shares, the FastISel-shaped lowering of `debug` and the `*mut T` to `*T` narrowing
//! that emits nothing, read from the program's output, the `llvm` dump's IR and target machine, and the trace's
//! counters; `yield` is an opaque call at every level, R-350, an ordinary call is `notail` and a `tail_call`
//! `musttail`, R-390, and `release` inlines small `std` instances emitted `linkonce_odr`, R-069.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use backend::codegen_llvm::{CodegenError, CodegenOptions, MODULE_FUNCTIONS_MAX, Object, modules_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{
    Class, FunctionBuilder, IrFunction, Module, SymbolIndex, SymbolKind, Symbols, Type, Value, module_verify,
};
use harness::jobs::{SimulatedExecutor, ThreadExecutor};
use harness::sim::{Platform, Random, Seed, SeededTest, seeded_run};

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
