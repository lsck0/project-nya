//! `crates/backend/src/codegen_llvm.rs`: every opcode has codegen, the same IR gives byte-identical objects at 1, 2 and
//! 8 threads, random valid IR of week 4's subset never panics codegen, and the emitted modules carry the context
//! pointer first and none of R-348's poison flags; and P1a's gate over programs `cli::run` builds: the calling
//! convention every nya function shares, the FastISel-shaped lowering of `debug` and the `*mut T` to `*T` narrowing
//! that emits nothing, read from the program's output, the `llvm` dump's IR and target machine, and the trace's
//! counters; `yield` is an opaque call at every level, R-350, an ordinary call is `notail` and a `tail_call`
//! `musttail`, R-390, and `release` inlines small `std` instances emitted `linkonce_odr`, R-069. P4's gate: `nya run`
//! in `debug` and `dev` compiles through ORC only the files its calls reach, at the first call into a file its
//! functions that `main` reaches, ahead of time builds regenerate only an edited file's module, and ORC runs a module
//! inside the compiler's own process, R-002, R-069; `nya run` and `nya watch` in `debug` and `dev` generate only what
//! runs, every other build, a cross-target one included, what `main` reaches, R-014. P6's gate: a `for` compiles to the
//! same code as its `while let` over `next`, R-194, and a capturing `std/iter` pipeline to its hand-written loop,
//! R-217; through the same dump at every mode and level: what every build hands LLVM before any pass, R-348; one call's
//! overlapping writable arguments, their alias scopes and no unaliased-pointer attribute, R-087; and the kinds
//! `checks = .off` removes, never as an assumption, R-121.

mod c_call;
mod number;
mod sharing;
mod wasm;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use backend::codegen_llvm::{
    CallSlots, CodegenError, CodegenOptions, Jit, MODULE_FUNCTIONS_MAX, Object, Optimization, PassedFunction,
    REPORT_OBJECT, module_generate, modules_generate,
};
use backend::ir::opcode::{AtomicOperation, MemoryOrdering, Opcode, TrapKind};
use backend::ir::{
    Class, FunctionBuilder, IrFunction, Module, SymbolIndex, SymbolKind, Symbols, Type, Value, module_verify,
};
use harness::jobs::{Executor, SimulatedExecutor, Spawner, ThreadExecutor};
use harness::log::Level;
use harness::sim::{
    FileSystem, Platform, ProcessCommand, Random, RealFileSystem, Seed, SeededTest, SimulatedClock, SimulatedConsole,
    files_remove, seeded_run,
};
use harness::trace::{SessionOptions, chrome_counter_total, session_begin};

use fuzz::generate_ir::{
    hello_module, module_halves, module_random, module_random_blocks, string_constant, string_layout,
};

use crate::{
    BUILD_DIRECTORY, PROGRAM_DIRECTORY, arguments, console_events, executable_run, exit_module, llc_run, llvm_dump,
    llvm_dump_of, module_run, platform_real_captured, program_build, program_run, program_write, source_write,
};

const GENERATED_SEED: Seed = Seed(0x0063_6f64_6567_656e);
const FUNCTIONS_PER_MODULE_MAX: u64 = 6;
/// How many generated modules run through `llc` on each target.
const FASTISEL_MODULES: usize = 24;
const THREAD_COUNTS: &[usize] = &[1, 2, 8];
/// What no emitted module may carry, R-348; `notail` is matched apart, since it contains no flag.
const POISON_FLAGS: &[&str] =
    &[" nsw", " nuw", " exact", " inbounds", "noundef", "noalias", "nocapture", "llvm.assume"];

fn options_with_text() -> CodegenOptions {
    CodegenOptions { verify: true, text: true, ..CodegenOptions::host() }
}

/// `options_with_text` for the target `triple`.
fn options_for(triple: &str) -> CodegenOptions {
    let mut options = options_with_text();
    options.target.triple = triple.to_owned();
    options
}

pub(crate) fn generate_one(module: Module) -> Result<Object, CodegenError> {
    let mut results = modules_generate(&ThreadExecutor::new(1), vec![Arc::new(module)], &options_with_text());
    results.remove(0)
}

// ---------------------------------------------------------------------------------------------- every opcode

/// A module using `opcode`, written as its row says; the match has no wildcard, so an opcode added to the table
/// without a case here fails to compile.
pub(crate) fn opcode_module(opcode: Opcode) -> Module {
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
        | Opcode::Subtract
        | Opcode::Multiply
        | Opcode::AddWrap
        | Opcode::SubtractWrap
        | Opcode::MultiplyWrap
        | Opcode::Divide
        | Opcode::Remainder
        | Opcode::DivideWrap
        | Opcode::RemainderWrap
        | Opcode::BitAnd
        | Opcode::BitOr
        | Opcode::BitXor => builder.binary(opcode, u32_type, left, right),
        Opcode::BitNot => builder.unary(opcode, u32_type, left),
        Opcode::ShiftLeft | Opcode::ShiftRight => {
            let count = builder.integer(Class::U8, 3);
            builder.binary(opcode, u32_type, left, count)
        }
        Opcode::AddOverflow | Opcode::SubtractOverflow | Opcode::MultiplyOverflow => {
            let tuple = builder.layout_add(8, 4, &[(0, u32_type), (4, Type::class(Class::B1))]);
            let pair = builder.binary(opcode, tuple, left, right);
            let flag_place = builder.field(tuple, pair, 1);
            let flag = builder.load(Type::class(Class::B1), flag_place);
            let flag = builder.unary(Opcode::Convert, u32_type, flag);
            let value_place = builder.field(tuple, pair, 0);
            let value = builder.load(u32_type, value_place);
            builder.binary(Opcode::BitXor, u32_type, value, flag)
        }
        Opcode::Equal
        | Opcode::NotEqual
        | Opcode::CompareLess
        | Opcode::CompareLessEqual
        | Opcode::CompareGreater
        | Opcode::CompareGreaterEqual => {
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
        Opcode::CallCVariadic => {
            let print = symbols.add(SymbolKind::CFunction, b"printf");
            let text = symbols.add(SymbolKind::Text, b"%u");
            let (address, format) = (builder.address(print), builder.address(text));
            let printed = builder.call_c_variadic(address, Type::class(Class::S32), 1, &[format, left]);
            builder.unary(Opcode::Convert, u32_type, printed)
        }
        Opcode::Local | Opcode::Store => {
            let slot = builder.local(u32_type);
            builder.store(u32_type, slot, left);
            builder.load(u32_type, slot)
        }
        Opcode::Context => {
            let [first, second] = [builder.context(), builder.context()];
            let is_one = builder.binary(Opcode::Equal, Type::class(Class::B1), first, second);
            builder.unary(Opcode::Convert, u32_type, is_one)
        }
        Opcode::Element => {
            let text = symbols.add(SymbolKind::Text, b"elements");
            let start = builder.address(text);
            let index = builder.unary(Opcode::Convert, Type::class(Class::U64), left);
            let place = builder.element(Type::class(Class::U8), start, index);
            let byte = builder.load(Type::class(Class::U8), place);
            builder.unary(Opcode::Convert, u32_type, byte)
        }
        Opcode::Copy => {
            let pair = builder.layout_add(8, 4, &[(0, u32_type), (4, u32_type)]);
            let (from, to) = (builder.local(pair), builder.local(pair));
            let written = builder.field(pair, from, 1);
            builder.store(u32_type, written, left);
            builder.copy(pair, to, from);
            let read = builder.field(pair, to, 1);
            builder.load(u32_type, read)
        }
        Opcode::CallValue => {
            let callee = symbols.add(SymbolKind::Function, b"unit.callee");
            let mut callee_builder = FunctionBuilder::new(callee, &[u32_type], u32_type);
            let argument = callee_builder.parameter(0);
            callee_builder.return_value(Some(argument));
            other_functions.push(callee_builder.finish());
            let value = builder.address(callee);
            builder.call_value(value, value, u32_type, &[left])
        }
        Opcode::Check => {
            let below = builder.compare(Opcode::CompareLess, left, right);
            builder.check(below, TrapKind::Limit, None);
            left
        }
        Opcode::Jump => {
            let next = builder.label();
            builder.jump(next.block(), &[left]);
            builder.label_begin(next, &[u32_type]);
            builder.argument(0)
        }
        Opcode::Branch | Opcode::Trap => {
            let (trapping, joined) = (builder.label(), builder.label());
            let below = builder.compare(Opcode::CompareLess, left, right);
            builder.branch(below, (joined.block(), &[right]), (trapping.block(), &[]));
            builder.label_begin(trapping, &[]);
            builder.trap(TrapKind::Tag, None);
            builder.label_begin(joined, &[u32_type]);
            builder.argument(0)
        }
        Opcode::Switch => {
            let joined = builder.label();
            let passed = [[left], [right]];
            let cases: Vec<(u128, u32, &[Value])> =
                (0..9).map(|index: usize| (index as u128 * 3, joined.block(), passed[index % 2].as_slice())).collect();
            builder.switch(left, (joined.block(), &[right]), &cases);
            builder.label_begin(joined, &[u32_type]);
            builder.argument(0)
        }
        Opcode::Return => left,
        Opcode::ReduceAnd | Opcode::ReduceOr => {
            let lanes = builder.vector(Class::U32, &[1, 2, 3]);
            let equal = builder.compare(Opcode::Equal, lanes, lanes);
            let reduced = builder.unary(opcode, Type::class(Class::B1), equal);
            builder.unary(Opcode::Convert, u32_type, reduced)
        }
        Opcode::FloatAdd
        | Opcode::FloatSubtract
        | Opcode::FloatMultiply
        | Opcode::FloatDivide
        | Opcode::FloatMultiplyAdd
        | Opcode::FloatNegate
        | Opcode::ConvertRound
        | Opcode::ConvertTruncate
        | Opcode::ConvertSaturate => {
            let f64_type = Type::class(Class::F64);
            let [left, right] = [left, right].map(|value| builder.unary(Opcode::ConvertRound, f64_type, value));
            let (computed, back) = match opcode {
                Opcode::FloatNegate => (builder.unary(opcode, f64_type, left), Opcode::ConvertSaturate),
                Opcode::FloatMultiplyAdd => {
                    (builder.float_multiply_add(f64_type, left, right, left), Opcode::ConvertSaturate)
                }
                opcode if opcode.is_conversion() => (left, opcode),
                opcode => (builder.binary(opcode, f64_type, left, right), Opcode::ConvertSaturate),
            };
            builder.unary(back, u32_type, computed)
        }
        Opcode::Bitcast => {
            let float = builder.unary(Opcode::Bitcast, Type::class(Class::F32), left);
            builder.unary(Opcode::Bitcast, u32_type, float)
        }
        Opcode::AtomicLoad | Opcode::AtomicStore | Opcode::AtomicRmw | Opcode::Fence => {
            let place = builder.local(u32_type);
            builder.atomic_store(Class::U32, place, left, MemoryOrdering::Release);
            builder.fence(MemoryOrdering::AcquireRelease);
            builder.atomic_rmw(AtomicOperation::BitXor, Class::U32, place, right, MemoryOrdering::Sequential);
            builder.atomic_load(Class::U32, place, MemoryOrdering::Acquire)
        }
        Opcode::CompareExchange | Opcode::CompareExchangeWeak => {
            let place = builder.local(u32_type);
            builder.store(u32_type, place, left);
            let tuple = builder.layout_add(8, 4, &[(0, u32_type), (4, Type::class(Class::B1))]);
            let orderings = [MemoryOrdering::Release, MemoryOrdering::Sequential];
            let pair = builder.compare_exchange(opcode, tuple, place, [left, right], orderings);
            let held = builder.field(tuple, pair, 0);
            builder.load(u32_type, held)
        }
        Opcode::Yield => {
            builder.yield_point(7);
            left
        }
        Opcode::TailCall => {
            builder.tail_call(symbol, &[right, left]);
            let unreached = builder.label();
            builder.label_begin(unreached, &[]);
            builder.integer(Class::U32, 0)
        }
        Opcode::Asm => builder.asm(),
    };
    builder.return_value(Some(returned));
    let mut functions = vec![builder.finish()];
    functions.extend(other_functions);
    Module { name: format!("opcode_{}", opcode.name()), symbols, functions, entry: None }
}

#[test]
fn every_opcode_has_codegen() {
    for opcode in Opcode::landed() {
        let module = opcode_module(opcode);
        let used =
            module.functions.iter().any(|function| function.instructions.iter().any(|item| item.opcode == opcode));
        assert!(used, "the `{opcode}` module uses `{opcode}`");
        assert_eq!(module_verify(&module), Ok(()), "the `{opcode}` module verifies");
        let object = generate_one(module).unwrap_or_else(|error| panic!("`{opcode}` generates: {error}"));
        assert!(!object.bytes.is_empty());
    }
}

/// A layout with a `void` part, a union's variant without a payload, returned and read back, and a value loaded from a
/// slot that keeps its bytes past a later write.
#[test]
fn an_aggregate_with_a_void_part_returns_whole_and_a_loaded_one_outlives_a_write() {
    let mut symbols = Symbols::default();
    let main = symbols.add(SymbolKind::Function, b"unit.main");
    let same = symbols.add(SymbolKind::Function, b"unit.same");
    let exit = symbols.add(SymbolKind::CFunction, b"exit");
    let (u8_type, s32_type) = (Type::class(Class::U8), Type::class(Class::S32));
    let parts = [(0, u8_type), (4, Type::VOID), (4, s32_type)];

    let mut builder = FunctionBuilder::new(same, &[Type::layout(0)], Type::layout(0));
    builder.layout_add(8, 4, &parts);
    let value = builder.parameter(0);
    builder.return_value(Some(value));
    let same_function = builder.finish();

    let mut builder = FunctionBuilder::new(main, &[], Type::VOID);
    let layout = builder.layout_add(8, 4, &parts);
    let slot = builder.local(layout);
    let payload = builder.field(layout, slot, 2);
    let (first, second) = (builder.integer(Class::S32, 40), builder.integer(Class::S32, 2));
    builder.store(s32_type, payload, first);
    let held = builder.load(layout, slot);
    builder.store(s32_type, payload, second);
    let returned = builder.call(same, layout, &[held]);
    let returned_payload = builder.field(layout, returned, 2);
    let (left, right) = (builder.load(s32_type, returned_payload), builder.load(s32_type, payload));
    let sum = builder.binary(Opcode::Add, s32_type, left, right);
    let exit_address = builder.address(exit);
    builder.call_c(exit_address, Type::VOID, &[sum]);
    builder.return_value(None);
    let functions = vec![builder.finish(), same_function];
    let module = Module { name: "void_part".to_owned(), symbols, functions, entry: Some(0) };
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module_run(module).code, Some(42));
}

/// The rows whose lowering differs by architecture, atomics, the fused multiply-add and tail calls among them, on every
/// target of R-012, and an atomic past a target's widest without a lock, an error there and never a library's call.
#[test]
fn every_target_generates_the_rows_and_refuses_an_atomic_too_wide() {
    let targets = [
        ("x86_64-pc-linux-gnu", false),
        ("aarch64-unknown-linux-gnu", true),
        ("riscv64-unknown-linux-gnu", false),
        ("wasm64-unknown-unknown", false),
    ];
    for (triple, wide_atomic) in targets {
        for mut options in [options_with_text(), CodegenOptions { verify: true, ..CodegenOptions::release() }] {
            options.target.triple = triple.to_owned();
            for opcode in Opcode::landed() {
                module_generate(&Arc::new(opcode_module(opcode)), &options)
                    .unwrap_or_else(|error| panic!("{triple}, {:?}, `{opcode}`: {error}", options.optimization));
            }
            for seed in 0..8 {
                let module = module_random_blocks(&mut Random::from_seed(Seed(seed)), "generated", 3);
                module_generate(&Arc::new(module), &options)
                    .unwrap_or_else(|error| panic!("{triple}, {:?}, seed {seed}: {error}", options.optimization));
            }
            for class in [Class::U8, Class::F32, Class::F64, Class::U128] {
                for lanes in [3, 64 / class.bytes()] {
                    let module = vector_tail_module(Type::vector(class, lanes));
                    module_generate(&Arc::new(module), &options)
                        .unwrap_or_else(|error| panic!("{triple}, a tail call giving {class:?}x{lanes}: {error}"));
                }
            }
            let wide = module_generate(&Arc::new(wide_atomic_module()), &options);
            match wide {
                Ok(_) => assert!(wide_atomic, "{triple} has no atomic of 128 bits"),
                Err(error) => {
                    assert!(!wide_atomic && error.to_string().contains("atomic of 128 bits"), "{triple}: {error}");
                }
            }
        }
    }
}

/// A tail call passing on and giving `vector`.
fn vector_tail_module(vector: Type) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.vector");
    let callee = symbols.add(SymbolKind::Function, b"unit.other");
    let mut builder = FunctionBuilder::new(symbol, &[vector], vector);
    builder.tail_call(callee, &[builder.parameter(0)]);
    Module { name: "vector".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

fn wide_atomic_module() -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.wide");
    let mut builder = FunctionBuilder::new(symbol, &[Type::class(Class::Pointer)], Type::class(Class::U128));
    let loaded = builder.atomic_load(Class::U128, builder.parameter(0), MemoryOrdering::Sequential);
    builder.return_value(Some(loaded));
    Module { name: "wide".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

/// A row the tests over `Opcode::landed` leave out stops at its phase, so one that is built has to give up its phase and
/// those tests ask for it again.
#[test]
fn a_row_of_a_later_phase_reports_it() {
    for opcode in Opcode::ALL.iter().copied() {
        let Some(phase) = opcode.phase() else { continue };
        let reached = std::panic::catch_unwind(|| opcode_module(opcode));
        let payload = reached.err().unwrap_or_else(|| panic!("`{opcode}` is built, so it has no phase to wait for"));
        assert_eq!(payload.downcast_ref::<harness::crash::NotSupported>(), Some(&harness::crash::NotSupported(phase)));
    }
}

// --------------------------------------------------------------------------------------------- random IR

fn text_scan(object: &Object) -> Result<(), String> {
    let text = object.text.as_deref().ok_or("no LLVM IR text was kept")?;
    // An intrinsic's declaration carries LLVM's own attributes, `llvm.memcpy`'s `noalias` among them.
    let own: Vec<&str> =
        text.lines().filter(|line| !(line.starts_with("declare ") && line.contains("@llvm."))).collect();
    for flag in POISON_FLAGS {
        if own.iter().any(|line| line.contains(flag)) {
            return Err(format!("module `{}` carries `{}`", object.name, flag.trim()));
        }
    }
    if text.lines().any(|line| line.contains(" tail call ")) {
        return Err(format!("module `{}` marks an ordinary call tail", object.name));
    }
    // The checks of a conversion, a validated load and a vector's lanes combine `i1`, all of which FastISel selects
    // over scalars and none of which it selects over vectors.
    let combined = [" and i1 ", " or i1 ", " xor i1 ", " select i1 ", " x i1>"];
    let is_moved = |violation: &&String| {
        violation.starts_with("an i1 ") && !combined.iter().any(|shape| violation.contains(shape))
    };
    if let Some(violation) = shape_violations(text).iter().find(is_moved) {
        return Err(format!("module `{}` holds {violation}", object.name));
    }
    if let Some(prototype) = narrow_prototypes(text).first() {
        return Err(format!("module `{}` holds a nya prototype with a narrow integer: {prototype}", object.name));
    }
    frame_pointers_scan(object)
}

/// Whether every function the module defines keeps its frame pointer, a leaf too, COMPILER_SPEC, Backends, linking and
/// targets.
fn frame_pointers_scan(object: &Object) -> Result<(), String> {
    let text = object.text.as_deref().ok_or("no LLVM IR text was kept")?;
    for definition in text.lines().filter(|line| line.starts_with("define ")) {
        let group = definition.rsplit_once(" #").and_then(|(_, rest)| rest.split_whitespace().next());
        let group = group.ok_or_else(|| format!("a function without attributes: {definition}"))?;
        let attributes = text.lines().find(|line| line.starts_with(&format!("attributes #{group} = ")));
        if !attributes.is_some_and(|line| line.contains("\"frame-pointer\"=\"all\"")) {
            return Err(format!("module `{}` drops a frame pointer: {definition}", object.name));
        }
    }
    Ok(())
}

/// The definitions and declarations of nya functions, whose symbols hold a `.` in these tests, that take or return an
/// integer under 32 bits, which FastISel lowers in no prototype, R-294.
fn narrow_prototypes(text: &str) -> Vec<&str> {
    text.lines()
        .filter(|line| line.starts_with("define ") || line.starts_with("declare "))
        .filter(|line| {
            let (start, open) = applied_name(line, 0).expect("a declaration names its function");
            let name = name_text(&line[start..open]);
            name.contains('.')
                && !name.starts_with("llvm.")
                && words(line).iter().any(|word| matches!(*word, "i1" | "i8" | "i16"))
        })
        .collect()
}

fn random_ir_case(seed: Seed) -> Result<(), String> {
    let mut random = Random::from_seed(seed);
    let function_count = random.below(FUNCTIONS_PER_MODULE_MAX) + 1;
    let generate = if seed.0.is_multiple_of(2) { module_random } else { module_random_blocks };
    let module = generate(&mut random, "generated", function_count);
    module_verify(&module).map_err(|error| format!("the generator made invalid IR: {error}"))?;
    let instructions = module.functions.iter().flat_map(|function| &function.instructions);
    let tail_calls = instructions.filter(|instruction| instruction.opcode == Opcode::TailCall).count();
    let release = CodegenOptions { verify: true, text: true, ..CodegenOptions::release() };
    // The module's functions in two files, so each half copies from the other what is small and calls the rest there.
    let mut defined = 0;
    for optimized in modules_generate(&ThreadExecutor::new(1), module_halves(&module).into(), &release) {
        let optimized = optimized.map_err(|error| format!("-O2: {error}"))?;
        frame_pointers_scan(&optimized)?;
        if optimized.name != REPORT_OBJECT {
            defined += optimized.text.as_deref().unwrap_or_default().matches("\ndefine ").count();
        }
    }
    if defined < module.functions.len() {
        return Err(format!("{defined} functions are left of {}, which other files may name", module.functions.len()));
    }
    let object = generate_one(module).map_err(|error| error.to_string())?;
    if object.bytes.is_empty() {
        return Err("an empty object".to_owned());
    }
    let musttails = object.text.as_deref().unwrap_or_default().matches(" musttail call ").count();
    if musttails != tail_calls {
        return Err(format!("{musttails} calls are `musttail` for {tail_calls} tail calls"));
    }
    text_scan(&object)
}

#[test]
fn codegen_random_ir_never_panics() {
    let test = SeededTest { target: "backend", name: "codegen_llvm::codegen_random_ir_never_panics", seeds_full: 300 };
    seeded_run(&test, random_ir_case);
}

/// What the generator must reach for the property test to cover codegen's aggregate paths: a layout parameter, a call
/// passing an aggregate, a field of a `ptr` and of an aggregate parameter, and an aggregate result, one that holds a
/// `b1` among them, defined and called.
#[test]
fn generated_ir_reaches_aggregate_parameters_arguments_places_and_results() {
    let (mut results, mut flag_results, mut called_results) = (0, 0, 0);
    let (mut parameters, mut arguments, mut pointer_fields, mut parameter_fields) = (0, 0, 0, 0);
    for seed in 0..64 {
        let mut random = Random::from_seed(Seed(seed));
        let module = module_random_blocks(&mut random, "generated", FUNCTIONS_PER_MODULE_MAX);
        for function in &module.functions {
            let is_aggregate =
                |value| function.value_type(value).is_some_and(|value_type| value_type.as_layout().is_some());
            if let Some(layout) = function.layout(function.result) {
                results += 1;
                let mut fields = (0..layout.field_count).filter_map(|index| function.field(layout, index));
                flag_results += usize::from(fields.any(|field| field.field_type == Type::class(Class::B1)));
            }
            parameters +=
                function.parameters().iter().filter(|parameter| Type(**parameter).as_layout().is_some()).count();
            for instruction in &function.instructions {
                let [first, second] = instruction.operands;
                match instruction.opcode {
                    Opcode::Call => {
                        let list = function.list(second).unwrap_or_default();
                        arguments += list.iter().filter(|argument| is_aggregate(Value(**argument))).count();
                        called_results += usize::from(instruction.type_word.as_layout().is_some());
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
    assert!(results > flag_results && flag_results > 0, "{results} aggregate results, {flag_results} with a b1");
    assert!(called_results > 0, "no call returning an aggregate");
}

// ------------------------------------------------------------------------------- every scalar row through FastISel

/// Functions named `rows.<row>_<class>` appended to one module.
struct RowsModule {
    symbols: Symbols,
    functions: Vec<IrFunction>,
}

impl RowsModule {
    fn function(
        &mut self,
        name: &str,
        parameters: &[Type],
        result: Type,
        body: impl FnOnce(&mut FunctionBuilder, &mut Symbols) -> Value,
    ) {
        let symbol = self.symbols.add(SymbolKind::Function, format!("rows.{name}").as_bytes());
        let mut builder = FunctionBuilder::new(symbol, parameters, result);
        let returned = body(&mut builder, &mut self.symbols);
        builder.return_value(Some(returned));
        self.functions.push(builder.finish());
    }
}

/// The type a value of `class` crosses a nya call as: a `b1`, which crosses none, as a `b8`.
fn crossing(class: Class) -> Type {
    Type::class(if class == Class::B1 { Class::B8 } else { class })
}

/// The parameter at `index`, of `crossing(class)`, as a value of `class`.
fn crossed(builder: &mut FunctionBuilder, class: Class, index: u32) -> Value {
    let parameter = builder.parameter(index);
    if class == Class::B1 { builder.unary(Opcode::Convert, Type::class(class), parameter) } else { parameter }
}

/// `value` of `class` as the result a function of `crossing(class)` returns.
fn crossing_value(builder: &mut FunctionBuilder, class: Class, value: Value) -> Value {
    if class == Class::B1 { builder.unary(Opcode::Convert, crossing(class), value) } else { value }
}

/// Every row of the opcode table but a float's conversions over every class of 64 bits or fewer it takes, one function
/// each, its operands the function's parameters and its value the result, so each class but `b1` also crosses a nya and
/// a C call both ways; the match names every opcode, so a row added to the table is a row here or says why it is none.
/// A shift also takes a constant count below, at and past the width, which LLVM folds into the shift. The 128-bit
/// classes are no register's, so R-294's lowering is not asked of them, and an `f16` is only moved and converted.
fn scalar_rows_module() -> Module {
    let mut rows = RowsModule { symbols: Symbols::default(), functions: Vec::new() };
    let classes =
        Class::ALL.iter().copied().filter(|class| !matches!(class, Class::Void | Class::F16) && class.bits() <= 64);
    let classes: Vec<Class> = classes.collect();
    let (b1, pointer) = (Type::class(Class::B1), Type::class(Class::Pointer));
    for &class in &classes {
        let (class_type, crossed_type, name) = (Type::class(class), crossing(class), class.name());
        for opcode in Opcode::ALL.iter().copied() {
            let row = format!("{opcode}_{name}");
            match opcode {
                Opcode::Const => rows.function(&row, &[], crossed_type, |builder, symbols| {
                    let value = if class == Class::Pointer {
                        let text = symbols.add(SymbolKind::Text, b"rows");
                        builder.address(text)
                    } else {
                        builder.integer(class, 1)
                    };
                    crossing_value(builder, class, value)
                }),
                Opcode::Add
                | Opcode::Subtract
                | Opcode::Multiply
                | Opcode::AddWrap
                | Opcode::SubtractWrap
                | Opcode::MultiplyWrap
                | Opcode::Divide
                | Opcode::Remainder
                | Opcode::DivideWrap
                | Opcode::RemainderWrap
                | Opcode::ShiftLeft
                | Opcode::ShiftRight
                | Opcode::BitAnd
                | Opcode::BitOr
                | Opcode::BitXor => {
                    if class.is_integer() || (opcode.is_bitwise() && class == Class::B1) {
                        rows.function(&row, &[crossed_type, crossed_type], crossed_type, |builder, _| {
                            let (left, right) = (crossed(builder, class, 0), crossed(builder, class, 1));
                            let value = builder.binary(opcode, class_type, left, right);
                            crossing_value(builder, class, value)
                        });
                    }
                    if opcode.is_shift() && class.is_integer() {
                        for (place, count) in [("in", class.bits() - 1), ("at", class.bits()), ("past", 215)] {
                            rows.function(&format!("{row}_{place}_width"), &[class_type], class_type, |builder, _| {
                                let count = builder.integer(Class::U32, u128::from(count));
                                builder.binary(opcode, class_type, builder.parameter(0), count)
                            });
                        }
                    }
                }
                Opcode::BitNot => {
                    if class.is_integer() || class == Class::B1 {
                        rows.function(&row, &[crossed_type], crossed_type, |builder, _| {
                            let operand = crossed(builder, class, 0);
                            let value = builder.unary(opcode, class_type, operand);
                            crossing_value(builder, class, value)
                        });
                    }
                }
                Opcode::AddOverflow | Opcode::SubtractOverflow | Opcode::MultiplyOverflow => {
                    if class.is_integer() {
                        let bytes = class.bytes();
                        rows.function(&row, &[class_type, class_type], Type::layout(0), |builder, _| {
                            let fields = [(0, class_type), (u64::from(bytes), b1)];
                            let tuple = builder.layout_add(u64::from(bytes) * 2, bytes, &fields);
                            builder.binary(opcode, tuple, builder.parameter(0), builder.parameter(1))
                        });
                    }
                }
                Opcode::Equal
                | Opcode::NotEqual
                | Opcode::CompareLess
                | Opcode::CompareLessEqual
                | Opcode::CompareGreater
                | Opcode::CompareGreaterEqual => {
                    let is_ordered = class.is_integer() || class.is_arithmetic_float();
                    let is_equality = matches!(opcode, Opcode::Equal | Opcode::NotEqual) && class != Class::F16;
                    if is_ordered || is_equality {
                        rows.function(&row, &[crossed_type, crossed_type], crossing(Class::B1), |builder, _| {
                            let (left, right) = (crossed(builder, class, 0), crossed(builder, class, 1));
                            let truth = builder.compare(opcode, left, right);
                            crossing_value(builder, Class::B1, truth)
                        });
                    }
                }
                Opcode::Convert | Opcode::ConvertWrap => {
                    for &target in &classes {
                        let taken = if opcode == Opcode::Convert {
                            class.is_bit_pattern() && target.is_bit_pattern()
                        } else {
                            class.is_integer() && target.is_integer() && target.bits() < class.bits()
                        };
                        if taken {
                            let row = format!("{row}_{}", target.name());
                            rows.function(&row, &[crossed_type], crossing(target), |builder, _| {
                                let operand = crossed(builder, class, 0);
                                let value = builder.unary(opcode, Type::class(target), operand);
                                crossing_value(builder, target, value)
                            });
                        }
                    }
                }
                Opcode::Field => rows.function(&row, &[pointer], pointer, |builder, _| {
                    let bytes = class.bytes();
                    let fields = [(0, class_type), (u64::from(bytes), class_type)];
                    let layout = builder.layout_add(u64::from(bytes) * 2, bytes, &fields);
                    builder.field(layout, builder.parameter(0), 1)
                }),
                Opcode::Load => rows.function(&row, &[pointer], crossed_type, |builder, _| {
                    let value = builder.load(class_type, builder.parameter(0));
                    crossing_value(builder, class, value)
                }),
                Opcode::Local | Opcode::Store => rows.function(&row, &[crossed_type], pointer, |builder, _| {
                    let value = crossed(builder, class, 0);
                    let slot = builder.local(class_type);
                    if opcode == Opcode::Store {
                        builder.store(class_type, slot, value);
                    }
                    slot
                }),
                Opcode::Context => rows.function(&row, &[], crossed_type, |builder, _| {
                    let context = builder.context();
                    let value = builder.load(class_type, context);
                    crossing_value(builder, class, value)
                }),
                Opcode::Element => rows.function(&row, &[pointer, Type::class(Class::U64)], pointer, |builder, _| {
                    builder.element(class_type, builder.parameter(0), builder.parameter(1))
                }),
                Opcode::Copy => rows.function(&row, &[pointer, pointer], pointer, |builder, _| {
                    let bytes = class.bytes();
                    let fields = [(0, class_type), (u64::from(bytes), class_type)];
                    let layout = builder.layout_add(u64::from(bytes) * 2, bytes, &fields);
                    let (to, from) = (builder.parameter(0), builder.parameter(1));
                    builder.copy(layout, to, from);
                    to
                }),
                // An edge passes no `b1`, so a block's argument is of the crossing type, as a call's is.
                Opcode::Check | Opcode::Trap | Opcode::Jump | Opcode::Branch => {
                    rows.function(&row, &[crossed_type, crossed_type], crossed_type, |builder, _| {
                        let (left, right) = (builder.parameter(0), builder.parameter(1));
                        let (first, second) = (crossed(builder, class, 0), crossed(builder, class, 1));
                        let holds = builder.compare(Opcode::Equal, first, second);
                        match opcode {
                            Opcode::Check => {
                                builder.check(holds, TrapKind::Overflow, None);
                                left
                            }
                            Opcode::Trap => {
                                let (done, failed) = (builder.label(), builder.label());
                                builder.branch(holds, (done.block(), &[]), (failed.block(), &[]));
                                builder.label_begin(failed, &[]);
                                builder.trap(TrapKind::Overflow, None);
                                builder.label_begin(done, &[]);
                                left
                            }
                            Opcode::Jump => {
                                let done = builder.label();
                                builder.jump(done.block(), &[left]);
                                builder.label_begin(done, &[crossed_type]);
                                builder.argument(0)
                            }
                            _ => {
                                let done = builder.label();
                                builder.branch(holds, (done.block(), &[left]), (done.block(), &[right]));
                                builder.label_begin(done, &[crossed_type]);
                                builder.argument(0)
                            }
                        }
                    });
                }
                Opcode::Switch => {
                    if class.is_integer() || class == Class::B8 {
                        rows.function(&row, &[class_type], class_type, |builder, _| {
                            let scrutinee = builder.parameter(0);
                            let (zero, done) = (builder.integer(class, 0), builder.label());
                            let cases = [(0, done.block(), &[scrutinee][..]), (1, done.block(), &[zero])];
                            builder.switch(scrutinee, (done.block(), &[zero]), &cases);
                            builder.label_begin(done, &[class_type]);
                            builder.argument(0)
                        });
                    }
                }
                Opcode::CallValue => {
                    if class != Class::B1 {
                        rows.function(&row, &[pointer, class_type], class_type, |builder, _| {
                            builder.call_value(
                                builder.parameter(0),
                                builder.parameter(0),
                                class_type,
                                &[builder.parameter(1)],
                            )
                        });
                    }
                }
                Opcode::Call | Opcode::CallC => {
                    if class != Class::B1 {
                        rows.function(&row, &[class_type], class_type, |builder, symbols| {
                            let argument = builder.parameter(0);
                            if opcode == Opcode::Call {
                                let callee = symbols.add(SymbolKind::Function, format!("other.{name}").as_bytes());
                                return builder.call(callee, class_type, &[argument]);
                            }
                            let callee = symbols.add(SymbolKind::CFunction, format!("c_{name}").as_bytes());
                            let address = builder.address(callee);
                            builder.call_c(address, class_type, &[argument])
                        });
                    }
                }
                Opcode::FloatAdd | Opcode::FloatSubtract | Opcode::FloatMultiply | Opcode::FloatDivide => {
                    if class.is_arithmetic_float() {
                        rows.function(&row, &[class_type, class_type], class_type, |builder, _| {
                            builder.binary(opcode, class_type, builder.parameter(0), builder.parameter(1))
                        });
                    }
                }
                Opcode::FloatNegate => {
                    if class.is_arithmetic_float() {
                        rows.function(&row, &[class_type], class_type, |builder, _| {
                            builder.unary(opcode, class_type, builder.parameter(0))
                        });
                    }
                }
                Opcode::ConvertSaturate => {
                    for target in classes.iter().filter(|target| class.is_integer() && target.is_integer()) {
                        let row = format!("{row}_{}", target.name());
                        rows.function(&row, &[class_type], Type::class(*target), |builder, _| {
                            builder.unary(opcode, Type::class(*target), builder.parameter(0))
                        });
                    }
                }
                Opcode::Bitcast => {
                    for &target in &classes {
                        let is_number = |class: Class| class.is_integer() || class.is_float();
                        if is_number(class) && is_number(target) && class != target && class.bits() == target.bits() {
                            let row = format!("{row}_{}", target.name());
                            rows.function(&row, &[class_type], Type::class(target), |builder, _| {
                                builder.unary(opcode, Type::class(target), builder.parameter(0))
                            });
                        }
                    }
                }
                Opcode::Yield => rows.function(&row, &[crossed_type], crossed_type, |builder, _| {
                    builder.yield_point(1);
                    builder.parameter(0)
                }),
                // The end of every function above.
                Opcode::Return => {}
                // Some of these rows fall back on one architecture at least, TODO.md's question on R-294.
                Opcode::ReduceAnd | Opcode::ReduceOr | Opcode::FloatMultiplyAdd | Opcode::TailCall => {}
                Opcode::AtomicLoad | Opcode::AtomicStore | Opcode::AtomicRmw | Opcode::Fence => {}
                Opcode::CompareExchange | Opcode::CompareExchangeWeak => {}
                // FastISel lowers no variadic call on `aarch64`; `tests/c_abi/c_call.rs` holds them to clang's.
                Opcode::CallCVariadic => {}
                // `every_float_conversion_falls_back_only_where_the_spec_says` and `number.rs` hold these.
                Opcode::ConvertRound | Opcode::ConvertTruncate => {}
                Opcode::Asm => assert!(opcode.phase().is_some(), "`{opcode}` is built, so its rows belong here"),
            }
        }
    }
    Module { name: "rows".to_owned(), symbols: rows.symbols, functions: rows.functions, entry: None }
}

/// `text` with its numbered values named, `%7` as `%v7`: a pass before selection that writes an atomic as a loop
/// numbers the values after it anew, so a remark's number would name another value of the text.
fn values_name(text: &str) -> String {
    let mut named = String::with_capacity(text.len() * 2);
    for line in text.lines() {
        // A block's label stands without its `%`.
        if line.starts_with(|first: char| first.is_ascii_digit()) {
            named.push('v');
        }
        // A global names no value but the blocks whose addresses it holds; a `%` elsewhere in one is text.
        let names_values = !line.starts_with('@') || line.contains("blockaddress(");
        let mut previous = ' ';
        for character in line.chars() {
            if previous == '%' && character.is_ascii_digit() && names_values {
                named.push('v');
            }
            named.push(character);
            previous = character;
        }
        named.push('\n');
    }
    named
}

/// The remarks `llc` writes for `module`'s IR on `triple` as codegen writes it, one a FastISel fallback, each with the
/// text of the function it names.
fn fastisel_fallbacks(platform: &Platform, triple: &str, module: Module) -> Vec<(String, String)> {
    let results = modules_generate(&ThreadExecutor::new(1), vec![Arc::new(module)], &options_for(triple));
    let mut fallbacks = Vec::new();
    for result in results {
        let object = result.unwrap_or_else(|error| panic!("the module generates for {triple}: {error}"));
        let text = values_name(&object.text.expect("text was asked"));
        let path = Path::new(BUILD_DIRECTORY).join("fastisel").join(format!("{triple}.{}.ll", object.name));
        platform.files.write(&path, text.as_bytes()).expect("the IR writes");
        let model = if triple.starts_with("wasm64") { "static" } else { "pic" };
        let mut words = arguments(&["-O0", "-fast-isel", "-global-isel=0", &format!("-relocation-model={model}")]);
        if triple.starts_with("wasm64") {
            words.push("-mattr=+tail-call".to_owned());
        }
        words.extend(arguments(&["-pass-remarks-missed=sdagisel", "-o", "/dev/null", &path.to_string_lossy()]));
        for remark in llc_run(platform, words).lines().filter(|line| line.contains("FastISel")) {
            let (_, named) = remark.rsplit_once("(in function: ").expect("a remark names its function");
            let name = named.trim_end_matches(')');
            let mut definitions = text.match_indices("define ").map(|(start, _)| start);
            let is_named =
                |start: &usize| text[*start..].lines().next().is_some_and(|line| line.contains(&format!("@{name}(")));
            let start = definitions.find(is_named).expect("the named function is defined");
            let end = start + text[start..].find("\n}").expect("the function ends");
            fallbacks.push((remark.to_owned(), text[start..end].to_owned()));
        }
    }
    fallbacks
}

/// Every row that converts between an `f32` or `f64` and another number of 64 bits or fewer, `f16` apart, each with its
/// source and target.
fn float_conversions_module() -> (Module, Vec<(String, Class, Class)>) {
    let mut rows = RowsModule { symbols: Symbols::default(), functions: Vec::new() };
    let mut conversions = Vec::new();
    let is_number = |class: &Class| (class.is_integer() || class.is_arithmetic_float()) && class.bits() <= 64;
    let numbers: Vec<Class> = Class::ALL.iter().copied().filter(is_number).collect();
    for &source in &numbers {
        for &target in numbers.iter().filter(|target| **target != source) {
            let opcodes: &[Opcode] = match (source.is_float(), target.is_float()) {
                (false, false) => &[],
                (_, true) => &[Opcode::Convert, Opcode::ConvertRound],
                (true, false) => {
                    &[Opcode::Convert, Opcode::ConvertRound, Opcode::ConvertTruncate, Opcode::ConvertSaturate]
                }
            };
            for opcode in opcodes {
                let name = format!("{}_{}_{}", opcode.name(), source.name(), target.name());
                // Loaded and stored, so that no conversion of the prototype stands beside the row's.
                let target_type = Type::class(target);
                rows.function(&name, &[Type::class(Class::Pointer)], Type::class(Class::Pointer), |builder, _| {
                    let place = builder.parameter(0);
                    let value = builder.load(Type::class(source), place);
                    let converted = builder.unary(*opcode, target_type, value);
                    builder.store(target_type, place, converted);
                    place
                });
                conversions.push((format!("rows.{name}"), source, target));
            }
        }
    }
    let module =
        Module { name: "conversions".to_owned(), symbols: rows.symbols, functions: rows.functions, entry: None };
    (module, conversions)
}

/// A module holds a trap, and as the whole output the handler, exactly where one of its conversions writes a check, each
/// alone in a module, so that no other row's trap stands in for a missing one. `Convert` from an integer to a
/// float writes one exactly where the float does not hold every value of the integer.
#[test]
fn a_module_knows_of_the_trap_of_its_one_conversion() {
    let opcodes =
        [Opcode::Convert, Opcode::ConvertRound, Opcode::ConvertTruncate, Opcode::ConvertWrap, Opcode::ConvertSaturate];
    let classes: Vec<Class> = Class::ALL.iter().copied().filter(|class| *class != Class::Pointer).collect();
    let mut trapping = 0;
    let mut silent = 0;
    for opcode in opcodes {
        for (&source, &target) in classes.iter().flat_map(|source| classes.iter().map(move |target| (source, target))) {
            let mut rows = RowsModule { symbols: Symbols::default(), functions: Vec::new() };
            rows.function("convert", &[Type::class(source)], Type::class(target), |builder, _| {
                builder.unary(opcode, Type::class(target), builder.parameter(0))
            });
            let module =
                Module { name: "one".to_owned(), symbols: rows.symbols, functions: rows.functions, entry: None };
            if module_verify(&module).is_err() {
                continue;
            }
            let row = format!("{} {} {}", opcode.name(), source.name(), target.name());
            let clock = Arc::new(SimulatedClock::new());
            let session = session_begin(SessionOptions { clock, fault_probe: None, log_level: Level::Error });
            let object = module_generate(&Arc::new(module), &options_with_text());
            let trace: serde_json::Value =
                serde_json::from_str(&session.end().chrome_json("build", Seed(0))).expect("JSON");
            let text = object.unwrap_or_else(|error| panic!("{row}: {error}")).text.expect("text was asked");
            let traps = text.contains("call void @llvm.trap()");
            // How many bits the magnitude of an integer may have for the float to hold its every value.
            let exact_bits = match target {
                Class::F16 => Some(11),
                Class::F32 => Some(24),
                Class::F64 => Some(53),
                _ => None,
            };
            if opcode == Opcode::Convert
                && source.is_integer()
                && let Some(exact_bits) = exact_bits
            {
                let magnitude_bits = source.bits() - u32::from(source.is_signed());
                assert_eq!(traps, magnitude_bits > exact_bits, "{row}: it checks what the float cannot hold\n{text}");
            }
            let functions = chrome_counter_total(&trace, FUNCTIONS_COUNTER);
            assert_eq!(
                functions,
                Some(1 + 3 * u64::from(traps)),
                "{row}: the handler, its end and what installs it are counted where they are written"
            );
            assert_eq!(text.contains("@__nya_trap_report"), traps, "{row}: the handler stands beside a trap\n{text}");
            trapping += u32::from(traps);
            silent += u32::from(!traps);
        }
    }
    assert!(trapping > 100 && silent > 100, "{trapping} conversions trap and {silent} do not");
}

/// The LLVM IR of a module whose one function takes two values of `class` and writes `body`.
fn row_text<Body>(class: Class, body: Body) -> String
where
    Body: FnOnce(&mut FunctionBuilder) -> Value,
{
    let mut rows = RowsModule { symbols: Symbols::default(), functions: Vec::new() };
    let class_type = Type::class(class);
    rows.function("row", &[class_type, class_type], class_type, |builder, _| body(builder));
    let object =
        generate_one(Module { name: "one".to_owned(), symbols: rows.symbols, functions: rows.functions, entry: None });
    object.unwrap_or_else(|error| panic!("the row generates: {error}")).text.expect("text was asked")
}

/// How many traps a function of the row's module writes, the report's own apart.
fn traps_count(text: &str) -> usize {
    let start = text.find("@rows.row(").or_else(|| text.find("@\"rows.row\"(")).expect("the row is defined");
    let function = text[start..].split("\n}").next().unwrap_or_default();
    function.matches("call void @llvm.trap()").count()
}

/// A division or a shift by a constant writes the checks that the constant can fail and no other, R-294: the test of a
/// constant would be four instructions of each one at `-O0`.
#[test]
fn a_constant_divisor_or_count_is_checked_only_for_what_it_can_fail() {
    let divisions = [
        (Class::U32, 10, 0, "no zero"),
        (Class::S32, 10, 0, "neither zero nor minus one"),
        (Class::S32, u128::MAX, 1, "minus one overflows"),
        (Class::S64, u128::MAX, 1, "minus one overflows"),
        (Class::S8, u128::MAX, 1, "minus one overflows"),
        (Class::U8, u128::MAX, 0, "255 is no minus one"),
        (Class::U32, 0, 1, "zero traps"),
        (Class::S32, 0, 1, "zero traps"),
    ];
    for opcode in [Opcode::Divide, Opcode::Remainder] {
        for (class, divisor, traps, reason) in divisions {
            let text = row_text(class, |builder| {
                let divisor = builder.integer(class, divisor);
                builder.binary(opcode, Type::class(class), builder.parameter(0), divisor)
            });
            assert_eq!(traps_count(&text), traps, "{} {} by {divisor}: {reason}\n{text}", opcode.name(), class.name());
        }
        let text = row_text(Class::S32, |builder| {
            builder.binary(opcode, Type::class(Class::S32), builder.parameter(0), builder.parameter(1))
        });
        assert_eq!(traps_count(&text), 2, "a divisor that is read is checked for both\n{text}");
    }
    for (count, traps) in [(3, 0), (31, 0), (32, 1)] {
        let text = row_text(Class::U32, |builder| {
            let count = builder.integer(Class::U8, count);
            builder.binary(Opcode::ShiftLeft, Type::class(Class::U32), builder.parameter(0), count)
        });
        assert_eq!(traps_count(&text), traps, "a shift by {count}\n{text}");
    }
}

/// A branch jumps on the compare it reads, and a check on its opposite with the code after it right behind, so that
/// FastISel writes one compare and one jump for each, R-294. A check of floats reads the byte, whose opposite holds for
/// a NaN too.
#[test]
fn a_branch_and_a_check_jump_on_the_compare_they_read() {
    let compares = [
        (Opcode::Equal, ["eq", "eq"], ["ne", "ne"]),
        (Opcode::NotEqual, ["ne", "ne"], ["eq", "eq"]),
        (Opcode::CompareLess, ["ult", "slt"], ["uge", "sge"]),
        (Opcode::CompareLessEqual, ["ule", "sle"], ["ugt", "sgt"]),
        (Opcode::CompareGreater, ["ugt", "sgt"], ["ule", "sle"]),
        (Opcode::CompareGreaterEqual, ["uge", "sge"], ["ult", "slt"]),
    ];
    let compare_before_branch = |text: &str| {
        let lines: Vec<&str> = text.lines().collect();
        let branch = lines.iter().position(|line| line.contains("br i1 ")).expect("the row branches");
        (lines[branch - 1].to_owned(), lines[branch].to_owned(), lines[branch + 2].to_owned())
    };
    for (opcode, held, failed) in compares {
        for (index, class) in [Class::U64, Class::S16].into_iter().enumerate() {
            let class_type = Type::class(class);
            let text = row_text(class, |builder| {
                let holds = builder.compare(opcode, builder.parameter(0), builder.parameter(1));
                let done = builder.label();
                builder.branch(holds, (done.block(), &[builder.parameter(0)]), (done.block(), &[builder.parameter(1)]));
                builder.label_begin(done, &[class_type]);
                builder.argument(0)
            });
            let (compare, ..) = compare_before_branch(&text);
            assert!(compare.contains(&format!("icmp {} i{}", held[index], class.bits())), "{compare}\n{text}");

            let text = row_text(class, |builder| {
                let holds = builder.compare(opcode, builder.parameter(0), builder.parameter(1));
                builder.check(holds, TrapKind::Bounds, None);
                builder.parameter(0)
            });
            let (compare, branch, after) = compare_before_branch(&text);
            assert!(compare.contains(&format!("icmp {} i{}", failed[index], class.bits())), "{compare}\n{text}");
            let (_, proceed) = branch.rsplit_once("label %").expect("the branch names two blocks");
            assert!(after.starts_with(&format!("{proceed}:")), "the code after a check stands behind it\n{text}");
        }
    }
    let text = row_text(Class::F32, |builder| {
        let holds = builder.compare(Opcode::CompareLess, builder.parameter(0), builder.parameter(1));
        builder.check(holds, TrapKind::Bounds, None);
        builder.parameter(0)
    });
    let (compare, ..) = compare_before_branch(&text);
    assert!(compare.contains("icmp eq i8"), "a NaN fails the check\n{text}");
}

/// What of one LLVM instruction FastISel does not select on every target: a 128-bit intrinsic, an `f16`, an atomic, the
/// value of the loop LLVM may write for one, `%newloaded`, among them, a fused multiply-add and a call that replaces
/// its frame. `is_unselected` adds the vectors, the conversions, `wasm64`'s `f64` compare and, off `x86_64`, the
/// variadic C calls.
const UNSELECTED: [&str; 9] =
    [".i128", "half", " atomic ", "atomicrmw ", "cmpxchg ", "%newloaded", "@llvm.fma.", "fence ", "musttail "];

/// Whether FastISel falls back on a conversion between a float and the integer or float `other`: on `x86_64` and
/// `wasm64` over an integer that is unsigned or under 32 bits, either way, on `aarch64` only to one under 32 bits, and
/// between `f32` and `f64` on `wasm64` alone.
fn is_conversion_unselected(triple: &str, is_from_float: bool, other: Class) -> bool {
    if other.is_float() {
        return triple.starts_with("wasm64");
    }
    if triple.starts_with("aarch64") {
        is_from_float && other.bits() < 32
    } else {
        !other.is_signed() || other.bits() < 32
    }
}

/// The conversion between a scalar `f32` or `f64` and an integer that `line` holds, whether from the float and the
/// integer's class.
fn conversion_of(line: &str) -> Option<(bool, Class)> {
    let integer = |is_signed: bool, bits: &str| {
        Class::ALL.iter().copied().find(|class| {
            class.is_integer() && class.is_signed() == is_signed && Some(class.bits()) == bits.parse().ok()
        })
    };
    [("fptosi ", true, true), ("fptoui ", true, false), ("sitofp ", false, true), ("uitofp ", false, false)]
        .into_iter()
        .find_map(|(operation, is_from_float, is_signed)| {
            let (_, operands) = line.split_once(operation)?;
            let integer_type = if is_from_float { operands.split_once(" to ")?.1 } else { operands };
            let bits = integer_type.split([' ', ',']).next()?.strip_prefix('i')?;
            Some((is_from_float, integer(is_signed, bits)?))
        })
}

fn is_unselected(line: &str, triple: &str) -> bool {
    // A vector's type, `<4 x i32>`; a remark's `<unknown>` and an array's `[4 x i8]` are none.
    let is_vector =
        line.match_indices('<').any(|(at, _)| line[at + 1..].starts_with(|next: char| next.is_ascii_digit()));
    let is_conversion =
        conversion_of(line).is_some_and(|(from_float, integer)| is_conversion_unselected(triple, from_float, integer));
    // An integer of no register's width: a 128-bit one, or a vector's `i1` lanes as one mask.
    let is_odd = |word: &&str| {
        word.strip_prefix('i')
            .is_some_and(|bits| bits.parse::<u32>().is_ok_and(|bits| ![1, 8, 16, 32, 64].contains(&bits)))
    };
    let is_wasm_float = triple.starts_with("wasm64")
        && ["fcmp one double ", "fpext float ", "fptrunc double "].iter().any(|shape| line.contains(shape));
    let is_variadic_call = !triple.starts_with("x86_64") && line.contains(" (ptr, ...) ");
    is_vector
        || is_variadic_call
        || is_conversion
        || is_wasm_float
        || UNSELECTED.iter().any(|shape| line.contains(shape))
        || words(line).iter().any(is_odd)
}

/// Whether the terminator `remark` names enters a block of `function` that takes an argument FastISel moves none of.
fn enters_wide_block(remark: &str, function: &str, triple: &str) -> bool {
    remark.contains("missed terminator")
        && remark.split("label %").skip(1).any(|rest| {
            let label = rest.split([',', ' ']).next().unwrap_or_default();
            let block = function.split_once(&format!("\n{label}:")).map(|(_, block)| block).unwrap_or_default();
            block.lines().skip(1).take_while(|line| line.contains(" = phi ")).any(|line| is_unselected(line, triple))
        })
}

/// The line of `function` that defines the value `name`.
fn definition<'text>(function: &'text str, name: &str) -> Option<&'text str> {
    let start = format!("  {name} = ");
    function.lines().find(|line| line.starts_with(&start))
}

/// Whether `remark` names the `extractvalue` that takes the value found out of an 8- or 16-bit compare exchange's pair,
/// which `wasm64`'s FastISel selects at no width under 32 bits.
fn extracts_narrow_exchange(remark: &str, function: &str, triple: &str) -> bool {
    let Some((before, after)) = remark.split_once(" = extractvalue ") else { return false };
    let is_narrow = after.starts_with("{ i8, i1 } ") || after.starts_with("{ i16, i1 } ");
    if !triple.starts_with("wasm64") || !is_narrow || !after.contains(", 0") {
        return false;
    }
    // The pass that writes the exchange as a load, a compare and a store renames the pair in the remark, so its name is
    // read in the text.
    let name = before.rsplit(' ').next().unwrap_or_default();
    let Some((_, pair)) = definition(function, name).and_then(|line| line.rsplit_once("} ")) else { return false };
    let pair = pair.split(',').next().unwrap_or_default();
    definition(function, pair).is_some_and(|line| line.contains("cmpxchg "))
}

/// Whether `remark` names an `insertvalue` of the plain load, compare and store that LLVM writes for a compare exchange
/// on `wasm64` without its `atomics` feature, building the exchange's pair; codegen writes no `insertvalue` itself.
fn builds_exchange_pair(remark: &str, function: &str, triple: &str) -> bool {
    let is_pair = remark.split_once(" = insertvalue { i").is_some_and(|(_, pair)| pair.contains(", i1 } "));
    triple.starts_with("wasm64") && is_pair && function.contains("cmpxchg ") && !function.contains("insertvalue ")
}

/// Whether `remark` names a call whose callee, the operand before the argument list, LLVM folded to an offset from a
/// global, which `wasm64` selects none of.
fn calls_folded_address(remark: &str, triple: &str) -> bool {
    let Some((_, call)) = remark.split_once("missed call:") else { return false };
    let is_folded = call.split_once('(').is_some_and(|(callee, _)| callee.ends_with(" getelementptr "));
    triple.starts_with("wasm64") && is_folded
}

/// The triples FastISel selects for whose every argument it can lower, each with the integers it passes in registers;
/// WebAssembly passes each as a value of its own.
const FASTISEL_TRIPLES: [(&str, usize); 3] =
    [("x86_64-unknown-linux-gnu", 6), ("aarch64-unknown-linux-gnu", 8), ("wasm64-unknown-unknown", usize::MAX)];

/// Whether `remark` names a call through a function value on `aarch64`, whose FastISel selects no `nest` argument.
fn passes_environment(remark: &str, triple: &str) -> bool {
    triple.starts_with("aarch64") && remark.contains("missed call:") && remark.contains(", ptr nest ")
}

/// Whether `remark` names an atomic of the trap report, which no FastISel selects. The report is no row, and an output
/// holds it once.
fn is_trap_report_atomic(remark: &str) -> bool {
    let is_atomic = remark.contains(" atomic ") || remark.contains("atomicrmw ");
    is_atomic && remark.contains("(in function: __nya_trap_")
}

/// No scalar row falls back from FastISel to SelectionDAG on any architecture that has it, over every module of the
/// rows as codegen writes it, a prototype's narrow integers included; `llc` reports each fallback as a remark. What
/// still falls back, every row over a 128-bit class and parameters past the registers, is TODO.md's question on R-294.
#[test]
fn every_scalar_row_selects_through_fastisel_without_a_fallback() {
    let platform = Platform::real();
    for (triple, _) in FASTISEL_TRIPLES {
        let remarks = fastisel_fallbacks(&platform, triple, scalar_rows_module()).into_iter().map(|(remark, _)| remark);
        let (environments, others): (Vec<String>, Vec<String>) =
            remarks.partition(|remark| passes_environment(remark, triple));
        let fallbacks: Vec<String> = others.into_iter().filter(|remark| !is_trap_report_atomic(remark)).collect();
        assert!(fallbacks.is_empty(), "{} fallbacks on {triple}: {fallbacks:#?}", fallbacks.len());
        let is_excepted = triple.starts_with("aarch64");
        assert_eq!(!environments.is_empty(), is_excepted, "calls with a `nest` argument on {triple}: {environments:?}");
    }
}

/// The conversions between floats and integers that fall back, per architecture and width, are exactly those
/// COMPILER_SPEC lists after R-294; nothing else of a conversion row does, its range check included, but
/// the ordered `!=` of `f64` on `wasm64`.
#[test]
fn every_float_conversion_falls_back_only_where_the_spec_says() {
    let platform = Platform::real();
    let (module, conversions) = float_conversions_module();
    for triple in ["x86_64-unknown-linux-gnu", "aarch64-unknown-linux-gnu", "wasm64-unknown-unknown"] {
        let fallbacks = fastisel_fallbacks(&platform, triple, module.clone());
        let operations = ["fptosi ", "fptoui ", "sitofp ", "uitofp ", "fpext ", "fptrunc "];
        let is_conversion = |remark: &str| operations.iter().any(|operation| remark.contains(operation));
        let is_listed = |remark: &str| is_conversion(remark) || is_unselected(remark, triple);
        assert!(fallbacks.iter().all(|(remark, _)| is_listed(remark)), "{triple}: {fallbacks:#?}");
        for (name, source, target) in &conversions {
            if triple.starts_with("wasm64") && name == "rows.convert_f64_f32" {
                // Its check stands in the conversion's block. FastISel goes from a block's end to its start and hands
                // all before a miss to SelectionDAG without a remark, so `convert_round` alone shows this conversion.
                continue;
            }
            let falls_back = fallbacks
                .iter()
                .any(|(remark, function)| is_conversion(remark) && function.contains(&format!("@{name}(")));
            let other = if source.is_float() { *target } else { *source };
            let listed = is_conversion_unselected(triple, source.is_float(), other);
            assert_eq!(falls_back, listed, "{name} on {triple}");
        }
    }
}

/// The shapes COMPILER_SPEC lists after R-294 are all that falls back where LLVM has FastISel, over generated IR
/// whose operands are often constants: an instruction over a value of `UNSELECTED`, the branch on its `i1` or a jump
/// passing it to a block, and the argument lowering of a function that takes one or has more parameters than the
/// target's integer registers.
#[test]
fn generated_ir_falls_back_only_on_the_listed_shapes() {
    let platform = Platform::real();
    let mut random = Random::from_seed(GENERATED_SEED);
    let mut unlisted = Vec::new();
    for index in 0..FASTISEL_MODULES {
        let generate = if index.is_multiple_of(2) { module_random } else { module_random_blocks };
        let module = generate(&mut random, &format!("generated{index}"), FUNCTIONS_PER_MODULE_MAX);
        for (triple, registers) in FASTISEL_TRIPLES {
            for (remark, function) in fastisel_fallbacks(&platform, triple, module.clone()) {
                let header = function.lines().next().unwrap_or_default();
                let parameters = header.split_once('(').map_or(0, |(_, rest)| rest.split(',').count());
                let condition = remark.split_once("br i1 ").and_then(|(_, rest)| rest.split(',').next());
                let listed = is_unselected(&remark, triple)
                    || enters_wide_block(&remark, &function, triple)
                    || (remark.contains("lower all arguments")
                        && (parameters > registers || is_unselected(header, triple)))
                    || extracts_narrow_exchange(&remark, &function, triple)
                    || builds_exchange_pair(&remark, &function, triple)
                    || calls_folded_address(&remark, triple)
                    || passes_environment(&remark, triple)
                    || condition
                        .and_then(|name| definition(&function, name))
                        .is_some_and(|line| is_unselected(line, triple));
                if !listed {
                    unlisted.push(format!("{triple}: {remark}"));
                }
            }
        }
    }
    assert!(unlisted.is_empty(), "{} unlisted fallbacks: {unlisted:#?}", unlisted.len());
}

fn target_object(triple: &str, module: Module) -> Result<Object, CodegenError> {
    module_generate(&Arc::new(module), &options_for(triple))
}

/// The kind of a vector's first failing lane, R-045: a zero divisor traps first only below every lane that overflows,
/// so both masks are read as integers and the zero lanes kept below the lowest overflowing one, `(overflows - 1) &
/// !overflows`, before either trap.
#[test]
fn a_signed_vector_division_asks_which_lane_fails_first() {
    let lanes = Type::vector(Class::S32, 4);
    for (opcode, division) in [(Opcode::Divide, "sdiv <4 x i32>"), (Opcode::Remainder, "srem <4 x i32>")] {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.divide");
        let mut builder = FunctionBuilder::new(symbol, &[lanes, lanes], lanes);
        let result = builder.binary(opcode, lanes, builder.parameter(0), builder.parameter(1));
        builder.return_value(Some(result));
        let module = Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None };
        let text = generate_one(module).expect("the division generates").text.expect("text was asked");
        let value = |operation: &str| {
            let line = text.lines().find(|line| line.split_once(" = ").is_some_and(|(_, right)| right == operation));
            let line = line.unwrap_or_else(|| panic!("no `{operation}` in\n{text}"));
            line.trim_start().split(' ').next().unwrap_or_default().to_owned()
        };
        let zero_lanes = value("icmp eq <4 x i32> %3, zeroinitializer");
        let zeros = value(&format!("bitcast <4 x i1> {zero_lanes} to i4"));
        let left = value("xor <4 x i32> %2, splat (i32 -2147483648)");
        let right = value("xor <4 x i32> %3, splat (i32 -1)");
        let difference = value(&format!("or <4 x i32> {left}, {right}"));
        let overflow_lanes = value(&format!("icmp eq <4 x i32> {difference}, zeroinitializer"));
        let overflows = value(&format!("bitcast <4 x i1> {overflow_lanes} to i4"));
        let lower = value(&format!("add i4 {overflows}, -1"));
        let unset = value(&format!("xor i4 {overflows}, -1"));
        let below = value(&format!("and i4 {lower}, {unset}"));
        let zeros_first = value(&format!("and i4 {zeros}, {below}"));
        let is_zero_first = value(&format!("icmp ne i4 {zeros_first}, 0"));
        let zero_trap = text.find(&format!("br i1 {is_zero_first}, ")).expect("the division trap");
        let overflow_trap = text.rfind("br i1 ").expect("the overflow trap");
        let divided = text.find(division).expect("the division");
        assert!(zero_trap < overflow_trap && overflow_trap < divided, "{text}");
    }
}

/// A function calling C's `write` with each of `results` as the call's result class, over one descriptor, start and
/// count.
fn write_calls_module(results: &[Class]) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.write_all");
    let write = symbols.add(SymbolKind::CFunction, b"write");
    let parameters = [Class::S32, Class::Pointer, Class::U64].map(Type::class);
    let mut builder = FunctionBuilder::new(symbol, &parameters, Type::VOID);
    let address = builder.address(write);
    for result in results {
        let words = [builder.parameter(0), builder.parameter(1), builder.parameter(2)];
        builder.call_c(address, Type::class(*result), &words);
    }
    builder.return_value(None);
    Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

#[test]
fn wasm64_declares_a_c_function_by_its_calls_signature_and_refuses_two() {
    let triple = "wasm64-unknown-unknown";
    let object = target_object(triple, write_calls_module(&[Class::S64, Class::S64])).expect("one signature");
    let text = object.text.expect("text was asked");
    assert!(text.contains("declare i64 @write(i32, ptr, i64)"), "{text}");
    let thunk = b"bitcast";
    assert!(
        !object.bytes.windows(thunk.len()).any(|window| window == thunk),
        "LLVM wrote a thunk that drops arguments"
    );
    let error = target_object(triple, write_calls_module(&[Class::S64, Class::S32])).expect_err("two signatures");
    assert!(error.to_string().contains("`write`"), "{error}");
    let mut uncalled = write_calls_module(&[]);
    uncalled.name = "uncalled".to_owned();
    let error = target_object(triple, uncalled).expect_err("no call states the signature");
    assert!(error.to_string().contains("`write`"), "{error}");
    let native = target_object("x86_64-unknown-linux-gnu", write_calls_module(&[Class::S64, Class::S32]));
    assert!(native.is_ok(), "a native call reads no declaration: {native:?}");
}

/// A nya function of another file module is typed on `wasm64` by the module's calls of it, wherever its address stands,
/// and one whose address alone the module names is refused, since its import would not be the definition's type.
#[test]
fn wasm64_declares_a_nya_function_by_its_calls_signature_and_refuses_none() {
    let module = |is_called: bool| {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.caller");
        let other = symbols.add(SymbolKind::Function, b"other.callee");
        let mut builder = FunctionBuilder::new(symbol, &[Type::class(Class::U64)], Type::class(Class::Pointer));
        let address = builder.address(other);
        if is_called {
            let argument = builder.parameter(0);
            builder.call(other, Type::class(Class::U8), &[argument]);
        }
        builder.return_value(Some(address));
        Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
    };
    for triple in ["wasm64-unknown-unknown", "x86_64-unknown-linux-gnu"] {
        let object = target_object(triple, module(true)).expect("one signature");
        let text = object.text.expect("text was asked");
        assert!(text.contains("declare i32 @other.callee(ptr, i64)"), "{text}");
        assert!(text.contains("call i32 @other.callee(ptr %0, i64 %1)"), "{text}");
        let thunk = b"bitcast";
        assert!(!object.bytes.windows(thunk.len()).any(|window| window == thunk), "LLVM wrote a thunk");
    }
    let error = target_object("wasm64-unknown-unknown", module(false)).expect_err("no call states the signature");
    assert!(error.to_string().contains("`other.callee`"), "{error}");
    let native = target_object("x86_64-unknown-linux-gnu", module(false));
    assert!(native.is_ok(), "a native address needs no type: {native:?}");
}

/// The same holds for an address anywhere in an aggregate constant, here behind a string literal's.
#[test]
fn a_nya_function_addressed_inside_an_aggregate_is_called_with_its_own_signature() {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.caller");
    let text = symbols.add(SymbolKind::Text, b"hi");
    let other = symbols.add(SymbolKind::Function, b"other.callee");
    let (byte, pointer) = (Type::class(Class::U8), Type::class(Class::Pointer));
    let mut builder = FunctionBuilder::new(symbol, &[Type::class(Class::U64)], byte);
    let layout = builder.layout_add(16, 8, &[(0, pointer), (8, pointer)]);
    builder.constant(layout, &[0; 16], &[(0, text), (8, other)]);
    let argument = builder.parameter(0);
    let called = builder.call(other, byte, &[argument]);
    builder.return_value(Some(called));
    let module = Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None };
    for triple in ["wasm64-unknown-unknown", "x86_64-unknown-linux-gnu"] {
        let object = target_object(triple, module.clone()).expect("one signature");
        let text = object.text.expect("text was asked");
        assert!(text.contains("declare i32 @other.callee(ptr, i64)"), "{text}");
        assert!(text.contains("call i32 @other.callee(ptr %0, i64 %1)"), "{text}");
    }
}

/// A C function's signature is its file module's, wherever the split into LLVM modules falls: on `wasm64` a call in one
/// part types an address another part takes, and two calls that disagree are refused from two parts as from one.
#[test]
fn wasm64_types_a_c_function_over_every_part_of_a_split_module() {
    let split = |first: Option<Class>, last: Class| {
        let mut symbols = Symbols::default();
        let write = symbols.add(SymbolKind::CFunction, b"write");
        let functions = (0..=MODULE_FUNCTIONS_MAX)
            .map(|index| {
                let symbol = symbols.add(SymbolKind::Function, format!("split.f{index:03}").as_bytes());
                let mut builder = FunctionBuilder::new(symbol, &[], Type::VOID);
                let result = if index == 0 { first } else { Some(last) };
                if index == 0 || index == MODULE_FUNCTIONS_MAX {
                    let address = builder.address(write);
                    if let Some(result) = result {
                        builder.call_c(address, Type::class(result), &[]);
                    }
                }
                builder.return_value(None);
                builder.finish()
            })
            .collect();
        let module = Module { name: "split".to_owned(), symbols, functions, entry: None };
        let options = options_for("wasm64-unknown-unknown");
        let results = modules_generate(&ThreadExecutor::new(2), vec![Arc::new(module)], &options);
        assert_eq!(results.len(), 2, "the module splits in two");
        results
    };
    for result in split(None, Class::S64) {
        let text = result.expect("the other part's call types the address").text.expect("text was asked");
        assert!(text.contains("declare i64 @write()"), "{text}");
    }
    for result in split(Some(Class::S64), Class::S32) {
        let error = result.expect_err("two parts disagree");
        assert!(error.to_string().contains("`write`"), "{error}");
    }
}

// ------------------------------------------------------------------------------------------- determinism

fn modules_for_determinism() -> Vec<Arc<Module>> {
    let mut random = Random::from_seed(GENERATED_SEED);
    let mut modules = vec![Arc::new(hello_module())];
    for index in 0..12 {
        let function_count = random.below(FUNCTIONS_PER_MODULE_MAX) + 1;
        let generate = if index % 2 == 0 { module_random } else { module_random_blocks };
        modules.push(Arc::new(generate(&mut random, &format!("generated{index}"), function_count)));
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
    assert!(text.contains("define void @io.println(ptr %0, ptr %1)"), "{text}");
    // The string literal is read-only data and the callee owns its parameter's bytes, so it gets a copy.
    assert!(text.contains("notail call void @io.println(ptr %0, ptr %1)"), "{text}");
    assert!(text.contains("@llvm.memcpy.p0.p0.i64(ptr align 8 %1, ptr align 8 @"), "{text}");
    assert!(!text.contains("@write(ptr"), "a C call passes no context: {text}");
}

/// A call passes an aggregate in the slot it lies in when nothing else reads it, R-390, and a copy when a second operand
/// does, in the call itself, after it or in a block a loop comes back to, and when it is a constant or a parameter.
#[test]
fn a_call_copies_an_aggregate_only_when_something_else_reads_it() {
    type Write = fn(&mut FunctionBuilder, SymbolIndex, Type, Value);
    let cases: [(&str, usize, Write); 9] = [
        ("read by the call alone", 1, |builder, callee, layout, place| {
            let loaded = builder.load(layout, place);
            builder.call(callee, layout, &[loaded]);
        }),
        ("a call's result", 1, |builder, callee, layout, place| {
            let loaded = builder.load(layout, place);
            let first = builder.call(callee, layout, &[loaded]);
            builder.call(callee, layout, &[first]);
        }),
        ("read by the call of a function value alone", 1, |builder, callee, layout, place| {
            let function = builder.constant(Type::class(Class::Pointer), &[0; 8], &[(0, callee)]);
            let loaded = builder.load(layout, place);
            builder.call_value(function, function, layout, &[loaded]);
        }),
        ("read by the call of a function value and by the next", 3, |builder, callee, layout, place| {
            let function = builder.constant(Type::class(Class::Pointer), &[0; 8], &[(0, callee)]);
            let loaded = builder.load(layout, place);
            builder.call_value(function, function, layout, &[loaded]);
            builder.call_value(function, function, layout, &[loaded]);
        }),
        ("a parameter", 1, |builder, callee, layout, _| {
            let parameter = builder.parameter(1);
            builder.call(callee, layout, &[parameter]);
        }),
        ("passed twice", 3, |builder, callee, layout, place| {
            let loaded = builder.load(layout, place);
            builder.call(callee, layout, &[loaded, loaded]);
        }),
        ("read after the call", 3, |builder, callee, layout, place| {
            let loaded = builder.load(layout, place);
            builder.call(callee, layout, &[loaded]);
            builder.copy(layout, place, loaded);
        }),
        ("called in a loop", 2, |builder, callee, layout, place| {
            let loaded = builder.load(layout, place);
            let (body, end) = (builder.label(), builder.label());
            builder.jump(body.block(), &[]);
            builder.label_begin(body, &[]);
            builder.call(callee, layout, &[loaded]);
            let again = builder.integer(Class::B1, 1);
            builder.branch(again, (body.block(), &[]), (end.block(), &[]));
            builder.label_begin(end, &[]);
        }),
        ("a constant", 1, |builder, callee, layout, _| {
            let constant = builder.constant(layout, &[0; 16], &[]);
            builder.call(callee, layout, &[constant]);
        }),
    ];
    for (name, copies, write) in cases {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.passes");
        let callee = symbols.add(SymbolKind::Function, b"other.takes");
        let parameters = [Type::class(Class::Pointer), Type::layout(0)];
        let mut builder = FunctionBuilder::new(symbol, &parameters, Type::VOID);
        let layout = string_layout(&mut builder);
        let place = builder.parameter(0);
        write(&mut builder, callee, layout, place);
        builder.return_value(None);
        let module = Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None };
        let text = generate_one(module).expect("the calls generate").text.expect("text was asked");
        assert_eq!(text.matches("call void @llvm.memcpy").count(), copies, "{name}: {text}");
    }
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
    let println = &mut module.functions[1];
    println.instructions.pop();
    println.blocks[0].instruction_count -= 1;
    match generate_one(module) {
        Err(CodegenError::Invalid(error)) => {
            assert_eq!(error.function, "io.println");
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

/// `nya <command>` of `program` under `<mode>`, on `target` or the host. Under `nya watch` a second job saves the
/// edit of `poll` from 0 to 1 once the program printed `LAZY_OUTPUT`.
fn lazy_run(command: &str, mode: &str, target: Option<&str>, program: LazyProgram) -> LazyRun {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let name = format!("{command}_{mode}_{}_{program:?}", target.unwrap_or("host"));
    let directory = Path::new(LAZY_DIRECTORY).join(name);
    files_remove(platform.files.as_ref(), &directory).expect("the last run's files are removed");
    let source = directory.join("main.nl");
    let watched = command == "watch";
    platform.files.write(&source, &lazy_program(program, watched.then_some(0))).expect("the program writes");
    let trace_path = directory.join("trace.json");
    let mut words: Vec<String> =
        [command, &source.to_string_lossy(), mode, "-format", "json", "-compiler_trace", &trace_path.to_string_lossy()]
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
        .unwrap_or_else(|| panic!("nya {command} {mode} counted no generated function"));
    let console_text = String::from_utf8_lossy(&console.output()).into_owned();
    LazyRun { code, output: program_output(&console), console: console_text, functions_generated }
}

/// The three programs' runs under one command, each checked for exit code 0 and `output` when `output` is given.
fn lazy_runs(command: &str, mode: &str, target: Option<&str>, output: Option<&str>) -> [LazyRun; 3] {
    LAZY_PROGRAMS.map(|program| {
        let run = lazy_run(command, mode, target, program);
        if let Some(output) = output {
            assert_eq!((run.code, run.output.as_str()), (0, output), "nya {command} {mode} of {program:?}");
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

/// Ahead of time builds: no function nothing calls is generated, and the function only an untaken branch calls is.
fn ahead_of_time_generates_what_main_reaches(runs: &[LazyRun; 3], what: &str) {
    let [base, unused, guarded] = runs;
    assert_eq!(
        (unused.functions_generated, guarded.functions_generated),
        (base.functions_generated, base.functions_generated + 1),
        "{what} generated a function `main` never reaches or left out one it reaches"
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
/// nothing calls and a function only an untaken branch calls add nothing. Every other build generates ahead of time
/// what `main` reaches: `nya build` in `debug` and `dev`, `nya run` in `release`, and a cross-target `nya build`, to a
/// 64-bit Linux of the other architecture, in every mode, leave out the functions nothing calls and generate the one an
/// untaken branch calls, the control that shows its program has the function the lazy runs leave out. The lazy half
/// comes first, so the test passes only once `nya run` is lazy.
#[test]
fn r014_run_in_debug_and_dev_generates_only_the_functions_that_run() {
    for mode in ["debug", "dev"] {
        let runs = lazy_runs("run", mode, None, Some(LAZY_OUTPUT));
        lazy_runs_generate_only_what_runs(&runs, &format!("nya run {mode}"));
    }
    let ahead_of_time = [("build", "debug", ""), ("build", "dev", ""), ("run", "release", LAZY_OUTPUT)];
    for (command, mode, output) in ahead_of_time {
        let runs = lazy_runs(command, mode, None, Some(output));
        ahead_of_time_generates_what_main_reaches(&runs, &format!("nya {command} {mode}"));
    }
    let target = if std::env::consts::ARCH == "aarch64" { "x86_64-linux" } else { "aarch64-linux" };
    for mode in ["debug", "dev", "release"] {
        let what = format!("nya build {mode} -target {target}");
        let runs = lazy_runs("build", mode, Some(target), None);
        cross_build_reached_the_link(&runs, &what);
        ahead_of_time_generates_what_main_reaches(&runs, &what);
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
        lazy_runs_generate_only_what_runs(&runs, &format!("nya watch {mode}"));
    }
}

// ------------------------------------------------------------------------------------- per file and ORC, P4

/// Where the P4 cases write their projects, one directory each, a single file's project root and `out/` beside it.
const ORC_DIRECTORY: &str = "target/backend_tests/orc";
/// The code `main` exits with through `helper.value()`, which `nya run` exits with too, R-337.
const PROGRAM_EXIT_CODE: u8 = 42;
/// The functions the large variants of `helper.nl` and `cold.nl` add.
const SPARE_FUNCTION_COUNT: u64 = 3;
/// The functions of `main.nl`'s module ahead of time: `main` and the C entry that calls it.
const MAIN_MODULE_FUNCTION_COUNT: u64 = 2;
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

/// `MAIN_SOURCE`, its branch no run takes calling the functions of `SPARE_FUNCTIONS` in `file` too.
fn main_source_reaching(file: &str) -> String {
    let calls: String = (0..SPARE_FUNCTION_COUNT)
        .map(|spare| format!("\n        let spare_{spare} := {file}.spare_{spare}();"))
        .collect();
    MAIN_SOURCE.replace("cold.report();", &format!("cold.report();{calls}"))
}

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

/// Runs `nya <command> <main> <mode> <extra>` with its trace on and returns its exit code and trace events.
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
    let line: Vec<String> = [command, main_text, mode, "-compiler_trace", trace_text]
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
    platform.processes.run(&crate::process::core_limited(&command)).expect("the executable runs").code
}

#[test]
fn r002_run_in_debug_and_dev_never_generates_a_file_no_call_reaches() {
    let platform = Platform::real();
    let cold_large = format!("{COLD_SOURCE}{SPARE_FUNCTIONS}");
    for mode in MODES_ORC {
        let small = project_write(&platform, "r002_cold_small", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
        let large = project_write(&platform, "r002_cold_large", &three_files(MAIN_SOURCE, HELPER_SOURCE, &cold_large));
        let (code, run_small) = command_generated(&platform, "run", &small, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run {mode} exits with the program's code");
        let (code, run_large) = command_generated(&platform, "run", &large, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run {mode} exits with the program's code");
        for main in [&small, &large] {
            assert!(
                !platform.files.exists(&executable_path(main)),
                "nya run {mode} runs through ORC and writes no executable"
            );
        }
        assert_ne!(run_small.modules, 0, "nya run {mode} generated the functions its calls reached");
        assert_eq!(run_large, run_small, "nya run {mode} generated functions of `cold.nl`, which no call reaches");
        let small = project_write(&platform, "r002_cold_small", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
        let large = project_write(&platform, "r002_cold_large", &three_files(MAIN_SOURCE, HELPER_SOURCE, &cold_large));
        let (code, build_small) = command_generated(&platform, "build", &small, mode);
        assert_eq!(code, 0, "nya build {mode}");
        let (code, build_large) = command_generated(&platform, "build", &large, mode);
        assert_eq!(code, 0, "nya build {mode}");
        for main in [&small, &large] {
            assert!(platform.files.exists(&executable_path(main)), "nya build {mode} writes the executable");
        }
        assert_eq!(
            build_large, build_small,
            "nya build {mode} generated functions of `cold.nl` that `main` never reaches"
        );
        assert_ne!(build_small.functions, 0, "nya build {mode} generated what `main` reaches");
    }
    for mode in MODES_AHEAD_OF_TIME {
        let small = project_write(&platform, "r002_cold_small", &three_files(MAIN_SOURCE, HELPER_SOURCE, COLD_SOURCE));
        let large = project_write(&platform, "r002_cold_large", &three_files(MAIN_SOURCE, HELPER_SOURCE, &cold_large));
        let (code, run_small) = command_generated(&platform, "run", &small, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run {mode} exits with the program's code");
        let (code, run_large) = command_generated(&platform, "run", &large, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run {mode} exits with the program's code");
        for main in [&small, &large] {
            assert!(
                platform.files.exists(&executable_path(main)),
                "nya run {mode} builds the executable ahead of time and runs it"
            );
        }
        assert_eq!(run_large, run_small, "nya run {mode} generated functions of `cold.nl` that `main` never reaches");
        assert_ne!(run_small.functions, 0, "nya run {mode} generated what `main` reaches");
    }
}

#[test]
fn r069_run_first_call_compiles_the_called_files_functions_in_one_module() {
    let platform = Platform::real();
    let helper_large = format!("{HELPER_SOURCE}{SPARE_FUNCTIONS}");
    let cold_large = format!("{COLD_SOURCE}{SPARE_FUNCTIONS}");
    for mode in MODES_ORC {
        let (main_helper, main_cold) = (main_source_reaching("helper"), main_source_reaching("cold"));
        let called =
            project_write(&platform, "r069_helper_large", &three_files(&main_helper, &helper_large, COLD_SOURCE));
        let uncalled =
            project_write(&platform, "r069_cold_large", &three_files(&main_cold, HELPER_SOURCE, &cold_large));
        let unreached =
            project_write(&platform, "r069_helper_unreached", &three_files(MAIN_SOURCE, &helper_large, COLD_SOURCE));
        let (code, run_called) = command_generated(&platform, "run", &called, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run {mode} exits with the program's code");
        let (code, run_uncalled) = command_generated(&platform, "run", &uncalled, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run {mode} exits with the program's code");
        for main in [&called, &uncalled] {
            assert!(
                !platform.files.exists(&executable_path(main)),
                "nya run {mode} runs through ORC and writes no executable"
            );
        }
        assert_eq!(
            run_called,
            Generated { modules: run_uncalled.modules, functions: run_uncalled.functions + SPARE_FUNCTION_COUNT },
            "the first call into `helper.nl` under nya run {mode} compiles all its functions that `main` \
             reaches, the uncalled spares included, in its one module, while the spares of `cold.nl`, which no call \
             reaches, are never generated"
        );
        let (code, run_unreached) = command_generated(&platform, "run", &unreached, mode);
        assert_eq!(code, PROGRAM_EXIT_CODE, "nya run {mode} exits with the program's code");
        assert_eq!(
            run_unreached, run_uncalled,
            "the first call into `helper.nl` under nya run {mode} generated spares `main` never reaches"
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
        assert_eq!(code, 0, "a cold nya build {mode} of three files");
        let (code, cold) = command_generated(&platform, "build", &main, mode);
        assert_eq!(code, 0, "a cold nya build {mode}");
        assert_eq!(
            cold,
            Generated { modules: cold_three.modules + 1, functions: cold_three.functions + 1 },
            "a cold nya build {mode} generates one module per file ahead of time: `extra.nl` adds one module \
             holding its one function"
        );
        let (code, warm) = command_generated(&platform, "build", &main, mode);
        assert_eq!(code, 0, "a warm nya build {mode}");
        assert_eq!(
            warm,
            Generated { modules: 0, functions: 0 },
            "an unchanged nya build {mode} takes every file's object from `out/cache/`, R-017"
        );
        assert_eq!(executable_exit_code(&platform, &main), Some(i32::from(PROGRAM_EXIT_CODE)));
        let extra = main.with_file_name("extra.nl");
        platform.files.write(&extra, EXTRA_SOURCE_EDITED.as_bytes()).expect("the edit is written");
        let (code, unreached) = command_generated(&platform, "build", &main, mode);
        assert_eq!(code, 0, "nya build {mode} after an edit to `extra.nl`");
        assert_eq!(
            unreached,
            Generated { modules: 0, functions: 0 },
            "a function `main` does not reach regenerates nothing under nya build {mode}"
        );
        let main_edited = MAIN_SOURCE_FOUR_FILES.replace("extra.touch();", "extra.touch();\n        extra.touched();");
        platform.files.write(&main, main_edited.as_bytes()).expect("the edit is written");
        let (code, edited) = command_generated(&platform, "build", &main, mode);
        assert_eq!(code, 0, "nya build {mode} after `main` calls `extra.touched`");
        assert_eq!(
            edited,
            Generated { modules: 2, functions: 2 + MAIN_MODULE_FUNCTION_COUNT },
            "nya build {mode} regenerates only `main.nl`'s module and `extra.nl`'s, both its functions, and \
             takes the other files' objects from `out/cache/`"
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
    assert_eq!(code, PROGRAM_EXIT_CODE, "nya run debug exits with the program's code");
    assert!(!platform.files.exists(&executable_path(&main)), "nya run debug runs through ORC");
    let caller = events
        .iter()
        .find(|event| event["name"] == "cli.command")
        .map(|event| event["tid"].clone())
        .expect("the command's log event names the thread that called nya");
    let codegen_threads: Vec<&serde_json::Value> = codegen_spans(&events).map(|event| &event["tid"]).collect();
    assert_ne!(codegen_threads.len(), 0, "nya run debug generated the functions its calls reached");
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
    assert_eq!(code, PROGRAM_EXIT_CODE, "nya run debug exits with the program's code");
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
    let product = value_builder.binary(Opcode::Multiply, s64_type, next, right);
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

// ------------------------------------------------------------------------------ the early return's paths, R-036

/// A program whose `admitted_age` makes one early return: its own `Checked(T)` attaches `(_!)` returning a `Branch`,
/// and the stop path is the only one calling `Checked.from_residual`; the proceed path does no arithmetic, so no
/// overflow trap of R-032 adds a cold block beside the stop, R-036, R-236.
const EARLY_RETURN_PROGRAM: &str = r#"scope main;

const io := scope "std/io";

const Checked := union(T: type) {
    @implicit fine: T;
    rejected: u8;
};

const Checked.(_!) := fn(checked: Checked($T)) -> Branch(T, u8) {
    return switch checked {
        case .fine(value): { .proceed(value) };
        case .rejected(code): { .stop(code) };
    };
};

const Checked.from_residual := fn(code: u8) -> Checked($T) {
    return .rejected(code);
};

const checked_age := fn(age: u32) -> Checked(u32) {
    if age > 150 {
        return .rejected(1);
    }
    return age;
};

const admitted_age := fn(age: u32) -> Checked(u32) {
    let checked := checked_age(age)!;
    return checked;
};

const main := fn() {
    switch admitted_age(30) {
        case .fine(age): {
            if age == 30 {
                io.println("30");
            } else {
                io.println("wrong");
            }
        };
        case .rejected(_): {
            io.println("rejected");
        };
    }
};
"#;

/// The modes whose builds hand LLVM the early return: every build mode of R-134, each a word of `EARLY_RETURN_BUILD`.
const EARLY_RETURN_MODES: &[&str] = &["debug", "dev", "release", "test", "bench", "fuzz", "coverage", "profile"];

/// A build program that takes any build mode as its word.
const EARLY_RETURN_BUILD: &str = r#"scope build;

const .{ build, cli } := scope "std";
const command_line := scope "std/build/command_line";

const Words := struct {
    #cli.Positional
    mode: build.Mode = .debug;
};

const main := fn(builder: *mut build.Builder) {
    build.settings(builder, .{ mode = .some(command_line.parse(builder, Words).mode) });
    build.add_executable(builder, .{ name = "main", root = "src/main.nl" });
    build.grant_all(builder);
};
"#;

/// One basic block of a function's text: its label and its lines, the terminator last.
struct EarlyReturnBlock<'text> {
    label: String,
    lines: Vec<&'text str>,
}

/// A label without its `%` and quotes.
fn early_return_label(label: &str) -> String {
    label.trim_start_matches('%').trim_matches('"').to_owned()
}

/// The `define` lines of `text` naming a function whose name ends in `.<name>`.
fn early_return_defines<'text>(text: &'text str, name: &str) -> Vec<&'text str> {
    let (suffix, quoted) = (format!(".{name}("), format!(".{name}\"("));
    text.lines()
        .filter(|line| line.starts_with("define ") && (line.contains(&suffix) || line.contains(&quoted)))
        .collect()
}

/// The blocks of the one function defined in `text` whose name ends in `.<name>`, in layout order.
fn early_return_blocks<'text>(text: &'text str, name: &str) -> Vec<EarlyReturnBlock<'text>> {
    let defines = early_return_defines(text, name);
    assert_eq!(defines.len(), 1, "one function `{name}` is defined: {defines:?}");
    let lines = text.lines().skip_while(|line| *line != defines[0]).skip(1);
    let mut blocks = vec![EarlyReturnBlock { label: String::new(), lines: Vec::new() }];
    for line in lines.map(str::trim).take_while(|line| *line != "}") {
        let head = line.split(';').next().unwrap_or_default().trim();
        if let Some(label) = head.strip_suffix(':').filter(|label| !label.contains(' ')) {
            if blocks.len() == 1 && blocks[0].lines.is_empty() {
                blocks[0].label = early_return_label(label);
            } else {
                blocks.push(EarlyReturnBlock { label: early_return_label(label), lines: Vec::new() });
            }
        } else if !head.is_empty() {
            blocks.last_mut().expect("a block is open").lines.push(line);
        }
    }
    blocks
}

/// The labels a block's terminator names, in the terminator's order: true then false for `br`, the default then
/// each case for `switch`.
fn early_return_successors(block: &EarlyReturnBlock<'_>) -> Vec<String> {
    let terminator = block.lines.last().copied().unwrap_or_default();
    terminator
        .split("label ")
        .skip(1)
        .filter_map(|rest| rest.split([',', ' ', ']']).next())
        .map(early_return_label)
        .collect()
}

/// Whether a block ends in `unreachable`, as a trap's block does, R-032: it neither proceeds nor stops.
fn early_return_traps(block: &EarlyReturnBlock<'_>) -> bool {
    block.lines.last().is_some_and(|line| line.starts_with("unreachable"))
}

/// Whether a line calls a function whose name contains `fragment`.
fn early_return_calls(line: &str, fragment: &str) -> bool {
    line.contains("call ")
        && line.split('@').skip(1).any(|named| named.split('(').next().unwrap_or_default().contains(fragment))
}

/// Whether the function `callee` called on `line` is defined or declared `cold` in `text`, directly or through an
/// attribute group.
fn early_return_calls_cold(text: &str, line: &str) -> bool {
    line.split('@').skip(1).filter_map(|named| named.split('(').next()).any(|callee| {
        text.lines().filter(|other| other.starts_with("define ") || other.starts_with("declare ")).any(|signature| {
            let Some(after) = signature.split_once(&format!("@{callee}(")).map(|(_, after)| after) else {
                return false;
            };
            let words: Vec<&str> =
                after.rsplit_once(')').map_or("", |(_, attributes)| attributes).split_whitespace().collect();
            words.contains(&"cold")
                || words.iter().filter(|word| word.starts_with('#')).any(|group| {
                    text.lines().any(|attributes| {
                        attributes.starts_with(&format!("attributes {group} = {{"))
                            && attributes.split_whitespace().any(|word| word == "cold")
                    })
                })
        })
    })
}

/// The weights of a terminator's `!prof` node when it is `branch_weights`, in successor order.
fn early_return_weights(text: &str, terminator: &str) -> Option<Vec<u64>> {
    let node = terminator.split("!prof ").nth(1)?.split([',', ' ']).next()?;
    let definition = text.lines().find(|line| line.starts_with(&format!("{node} = !{{")))?;
    if !definition.contains("!\"branch_weights\"") {
        return None;
    }
    Some(
        definition
            .split("i32 ")
            .skip(1)
            .filter_map(|weight| weight.trim_end_matches(['}', ' ', ',']).split([',', ' ', '}']).next()?.parse().ok())
            .collect(),
    )
}

/// The labels reachable from `start` over `successors`, `start` included.
fn early_return_reached(successors: &[(String, Vec<String>)], start: &str) -> Vec<String> {
    let mut reached = vec![start.to_owned()];
    let mut index = 0;
    while index < reached.len() {
        let label = reached[index].clone();
        for (_, next) in successors.iter().filter(|(from, _)| *from == label) {
            for successor in next {
                if !reached.contains(successor) {
                    reached.push(successor.clone());
                }
            }
        }
        index += 1;
    }
    reached
}

/// The backend keeps the proceeding path of an early return hot and moves the stopping path out of line: in every
/// mode, the one branch of `admitted_age` that chooses between proceeding and stopping weighs the stop below the
/// proceed by its `branch_weights`, or reaches it only through a `cold` call, and every block only the stop reaches is
/// laid out after every block the proceed reaches, or lies in a `cold` function, R-036.
#[test]
fn r036_backend_keeps_the_proceeding_path_hot_and_the_stopping_path_out_of_line() {
    let platform = Platform::real();
    let path = std::path::Path::new(super::BUILD_DIRECTORY).join("r036_early_return");
    platform.files.write(&path.join("build.nl"), EARLY_RETURN_BUILD.as_bytes()).expect("the build program writes");
    platform.files.write(&path.join("src/main.nl"), EARLY_RETURN_PROGRAM.as_bytes()).expect("the program writes");
    let path_text = path.to_str().expect("the path is UTF-8");
    for mode in EARLY_RETURN_MODES {
        let (building, console) = platform_real_captured();
        let (code, dumps) = llvm_dump_of(&building, &console, &["build", path_text, mode], &[]);
        assert_eq!(code, 0, "{mode} builds: {}", String::from_utf8_lossy(&console.output()));
        let defining: Vec<&str> = dumps
            .iter()
            .filter_map(|dump| dump["text"].as_str())
            .filter(|text| !early_return_defines(text, "admitted_age").is_empty())
            .collect();
        assert_eq!(defining.len(), 1, "{mode}: one module defines `admitted_age`");
        let text = defining[0];
        let blocks = early_return_blocks(text, "admitted_age");
        let successors: Vec<(String, Vec<String>)> =
            blocks.iter().map(|block| (block.label.clone(), early_return_successors(block))).collect();
        let stopping = |block: &EarlyReturnBlock<'_>| {
            !early_return_traps(block)
                && block.lines.iter().any(|line| {
                    early_return_calls(line, "from_residual")
                        || (line.contains("call ") && early_return_calls_cold(text, line))
                })
        };
        let reaches_stop = |label: &str| {
            early_return_reached(&successors, label)
                .iter()
                .any(|reached| blocks.iter().any(|block| block.label == *reached && stopping(block)))
        };
        let choosing: Vec<&EarlyReturnBlock<'_>> = blocks
            .iter()
            .filter(|block| {
                let next = early_return_successors(block);
                next.iter().any(|label| reaches_stop(label)) && next.iter().any(|label| !reaches_stop(label))
            })
            .collect();
        assert_eq!(choosing.len(), 1, "{mode}: one branch chooses between proceeding and stopping: {text}");
        let choice = choosing[0];
        let next = early_return_successors(choice);
        let terminator = choice.lines.last().copied().unwrap_or_default();
        let proceeding: Vec<String> = next
            .iter()
            .filter(|label| !reaches_stop(label))
            .flat_map(|label| early_return_reached(&successors, label))
            .collect();
        let stop_only: Vec<String> = next
            .iter()
            .filter(|label| reaches_stop(label))
            .flat_map(|label| early_return_reached(&successors, label))
            .filter(|label| !proceeding.contains(label))
            .collect();
        let outlined = blocks
            .iter()
            .filter(|block| stop_only.contains(&block.label))
            .any(|block| block.lines.iter().any(|line| line.contains("call ") && early_return_calls_cold(text, line)));
        let weighted = early_return_weights(text, terminator).is_some_and(|weights| {
            let weights_where = |stop: bool| {
                next.iter()
                    .zip(&weights)
                    .filter(move |(label, _)| reaches_stop(label) == stop)
                    .map(|(_, weight)| *weight)
            };
            weights.len() == next.len() && weights_where(true).max() < weights_where(false).min()
        });
        assert!(
            weighted || outlined,
            "{mode}: the stop is weighed below the proceed or reached through a cold call: {terminator}\n{text}"
        );
        let position =
            |label: &String| blocks.iter().position(|block| block.label == *label).expect("a successor is a block");
        let last_proceeding = proceeding
            .iter()
            .filter(|label| blocks.iter().any(|block| block.label == **label && !early_return_traps(block)))
            .map(position)
            .max()
            .expect("the proceed reaches a block");
        let first_stopping = stop_only.iter().map(position).min();
        assert!(
            outlined || first_stopping.is_some_and(|first| first > last_proceeding),
            "{mode}: the stopping path follows the proceeding one or lies in a cold function: {text}"
        );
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

const sample_check := fn(sample: *mut Sample, bound: u64) -> b8 {
    let below := sample.value < bound;
    sample.valid = below;
    return below;
};

const main := fn() {
    let mut sample: Sample = .{ value = 3, valid = false };
    let mut seen: b8 = sample_check(&mut sample, 10);
    switch seen {
        case true: { decimal_put(sample.value + 1); };
        case false: { decimal_put(0); };
    }
    switch sample.valid {
        case true: { seen = false; };
        case false: {};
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

/// `nya build <path> debug -compiler_trace <trace>` with `extra` appended: the exit code and the trace's counter
/// totals.
fn build_counters(name: &str, path: &str, extra: &[&str]) -> (u8, BTreeMap<String, u64>) {
    let (platform, _console) = platform_real_captured();
    let trace_path = Path::new(PROGRAM_DIRECTORY).join(name).join("trace.json");
    let trace_text = trace_path.to_string_lossy().into_owned();
    let mut line = vec!["build", path, "debug", "-compiler_trace", &trace_text];
    line.extend_from_slice(extra);
    let code = cli::run(&arguments(&line), &platform);
    let trace = platform.files.read(&trace_path).expect("the trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    (code, counter_totals(&trace))
}

/// A program of two functions and a C import, as `-compiler_dump` shows its LLVM IR.
const DUMPED_SOURCE: &str = "scope main;

@c_import const putchar: fn(character: s32) -> s32;

const letter := fn(offset: s32) -> s32 {
    return 65 + offset;
};

const main := fn() {
    let written := putchar(letter(1));
};
";

/// The console of `nya <command> main.nl -compiler_dump <stage>` over `DUMPED_SOURCE`, with `extra` appended.
fn dumped(name: &str, command: &str, stage: &str, extra: &[&str]) -> String {
    let (platform, console) = platform_real_captured();
    let path = source_write(&platform, name, DUMPED_SOURCE.as_bytes());
    let mut line = vec![command, path.as_str(), "-compiler_dump", stage];
    line.extend_from_slice(extra);
    let code = cli::run(&arguments(&line), &platform);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    assert_eq!(code, 0, "nya {command} dumps {stage}: {output}");
    output
}

/// `llvm` is the module as LLVM gets it and `llvm_passes` its functions, one event each, before and after the passes,
/// of which `-O0` runs none; the same bytes on every run and at every thread count, and none from `nya check`.
#[test]
fn llvm_dumps_show_the_module_and_each_function_across_the_passes() {
    let name = "llvm_dumps";
    let events = |stage: &str| -> Vec<serde_json::Value> {
        dumped(name, "build", stage, &["-format", "json"])
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("one JSON event a line"))
            .filter(|event| event["event"] == "dump")
            .collect()
    };
    let modules = events("llvm");
    assert_eq!(modules.len(), 1, "one file is one module: {modules:?}");
    let functions = events("llvm_passes");
    let symbols: Vec<&str> = functions.iter().filter_map(|event| event["symbol"].as_str()).collect();
    assert_eq!(symbols.len(), 3, "`letter`, `main` and C's entry, and no import: {symbols:?}");
    assert!(symbols[0].contains("letter") && symbols[1].contains("main") && symbols[2] == "main", "{symbols:?}");
    let text = modules[0]["text"].as_str().expect("the module's IR");
    let target = format!("{}-{}", std::env::consts::ARCH, std::env::consts::OS);
    for event in modules.iter().chain(&functions) {
        assert!(event["file"].as_str().is_some_and(|file| file.ends_with("main.nl")), "{event}");
        assert_eq!((event["target"].as_str(), event["level"].as_u64()), (Some(target.as_str()), Some(0)), "{event}");
        assert_eq!(event["global_isel"], false, "{event}");
    }
    for function in &functions {
        let before = function["before"].as_str().expect("the module defines it");
        assert!(text.contains(before.trim()), "the function as its module holds it: {before}");
        assert!(before.contains("entry:"), "a block shows its name: {before}");
        assert_eq!(function["before"], function["after"], "`-O0` runs no pass");
    }
    for stage in ["llvm", "llvm_passes"] {
        let short = dumped(name, "build", stage, &["-format", "short", "-compiler_threads", "1"]);
        assert_eq!(short, dumped(name, "build", stage, &["-format", "short", "-compiler_threads", "8"]), "{stage}");
        assert!(short.contains("\ndefine "), "the IR stands as LLVM writes it, a line each: {short}");
        assert!(dumped(name, "run", stage, &["-format", "short"]).starts_with(&short), "nya run dumps {stage} too");
        let (platform, _console) = platform_real_captured();
        let path = source_write(&platform, name, DUMPED_SOURCE.as_bytes());
        let line = arguments(&["check", path.as_str(), "-compiler_dump", stage]);
        assert_eq!(cli::run(&line, &platform), cli::EXIT_USAGE, "nya check hands LLVM nothing");
    }
}

/// The modules of a program of several files stand in one order at every thread count, each naming its own file.
#[test]
fn llvm_dumps_order_the_modules_of_several_files() {
    const PARTS: usize = 6;
    let (platform, console) = platform_real_captured();
    let mut main = "scope main;\n\n".to_owned();
    let mut calls = String::new();
    for part in 0..PARTS {
        main.push_str(&format!("const part{part} := scope \"part{part}\";\n"));
        calls.push_str(&format!("    let value{part} := part{part}.answer{part}();\n"));
        let path = Path::new(PROGRAM_DIRECTORY).join("llvm_dumps_files").join(format!("part{part}.nl"));
        let source =
            format!("scope part{part};\n\npub const answer{part} := fn() -> s32 {{\n    return {part};\n}};\n");
        platform.files.write(&path, source.as_bytes()).expect("the part writes");
    }
    main.push_str(&format!("\nconst main := fn() {{\n{calls}}};\n"));
    let path = source_write(&platform, "llvm_dumps_files", main.as_bytes());
    for stage in ["llvm", "llvm_passes"] {
        let dumps = ["1", "2", "8"].map(|threads| {
            let before = console.output().len();
            let line = ["build", &path, "-compiler_dump", stage, "-format", "short", "-compiler_threads", threads];
            assert_eq!(cli::run(&arguments(&line), &platform), 0, "nya build dumps {stage}");
            String::from_utf8_lossy(&console.output()[before..]).into_owned()
        });
        assert!(dumps.iter().all(|dump| *dump == dumps[0]), "{stage} at 1, 2 and 8 threads: {dumps:#?}");
        for part in 0..PARTS {
            let headers = dumps[0].lines().filter(|line| line.contains(&format!("part{part}.nl ")));
            assert_eq!(headers.count(), 1, "one event names part{part}.nl: {}", dumps[0]);
        }
    }
}

/// Each event names the file its functions stand in, where the paths of two files differ in a separator alone and where
/// a path is too long to name an object by all of it.
#[test]
fn llvm_dumps_name_the_file_of_each_module() {
    let (platform, console) = platform_real_captured();
    let deep = format!("{}deep", "directory_of_many_letters/".repeat(12));
    let files = ["a/b", "a-b", &format!("{deep}/one"), &format!("{deep}/two")];
    let directory = Path::new(PROGRAM_DIRECTORY).join("llvm_dumps_names");
    let mut main = "scope main;\n\n".to_owned();
    let mut calls = String::new();
    for (index, file) in files.iter().enumerate() {
        main.push_str(&format!("const file{index} := scope \"{file}\";\n"));
        calls.push_str(&format!("    let value{index} := file{index}.answer{index}();\n"));
        let source =
            format!("scope file{index};\n\npub const answer{index} := fn() -> s32 {{\n    return {index};\n}};\n");
        platform.files.write(&directory.join(format!("{file}.nl")), source.as_bytes()).expect("the file writes");
    }
    main.push_str(&format!("\nconst main := fn() {{\n{calls}}};\n"));
    let path = source_write(&platform, "llvm_dumps_names", main.as_bytes());
    let (code, dumps) = llvm_dump(&platform, &console, &path, &[]);
    assert_eq!(code, 0, "nya build dumps llvm");
    for (index, file) in files.iter().enumerate() {
        let defines = |dump: &&serde_json::Value| {
            let text = dump["text"].as_str().expect("the module's IR");
            text.lines().any(|line| line.starts_with("define ") && line.contains(&format!("answer{index}")))
        };
        let named: Vec<&str> = dumps.iter().filter(defines).filter_map(|dump| dump["file"].as_str()).collect();
        assert_eq!(named.len(), 1, "one module defines answer{index}");
        assert!(
            named[0].ends_with(&format!("llvm_dumps_names/{file}.nl")),
            "answer{index} stands in {file}: {named:?}"
        );
    }
}

/// Asking for both sides of the passes changes no object, and at `-O1` and `-O2` the sides differ.
#[test]
fn keeping_both_sides_of_the_passes_leaves_the_object_alone() {
    for optimization in [Optimization::None, Optimization::Less, Optimization::Default] {
        let module = Arc::new(jit_module());
        let plain = CodegenOptions { optimization, ..CodegenOptions::host() };
        let kept = CodegenOptions { passes: true, ..plain.clone() };
        let plain = module_generate(&module, &plain).expect("the module generates");
        let kept = module_generate(&module, &kept).expect("the module generates");
        assert!(plain.bytes == kept.bytes, "{optimization:?}: one object");
        assert_eq!(plain.passes, None);
        let functions = kept.passes.expect("both sides were asked").functions;
        let is_trap_report = |function: &&PassedFunction| function.symbol.starts_with("__nya_trap");
        assert_eq!(functions.iter().filter(is_trap_report).count(), 3, "the handler, its end and what installs it");
        assert_eq!(functions.len(), module.functions.len() + 3);
        let changed = functions.iter().any(|function| function.before != function.after);
        assert_eq!(changed, optimization != Optimization::None, "{functions:?}");
    }
}

/// R-069: a thread makes one TargetMachine and generates each later module for its target with it.
#[test]
fn a_second_module_reuses_the_threads_target_machine() {
    let main =
        "scope main;\n\nconst helper := scope \"helper\";\n\nconst main := fn() {\n    let x := helper.value();\n};\n";
    let (platform, _console) = platform_real_captured();
    let directory = Path::new(PROGRAM_DIRECTORY).join("target_machines");
    platform.files.write(&directory.join("main.nl"), main.as_bytes()).expect("the program writes");
    platform.files.write(&directory.join("helper.nl"), HELPER_SOURCE.as_bytes()).expect("the program writes");
    let paths = ["main.nl", "trace.json"].map(|file| directory.join(file).to_string_lossy().into_owned());
    let line = ["build", &paths[0], "-compiler_threads", "1", "-compiler_trace", &paths[1]];
    assert_eq!(cli::run(&arguments(&line), &platform), 0, "the program builds");
    let trace = platform.files.read(Path::new(&paths[1])).expect("the trace is written");
    let totals = counter_totals(&serde_json::from_slice(&trace).expect("the trace is JSON"));
    assert_eq!(totals.get(TARGET_MACHINES_COUNTER), Some(&1), "{totals:?}");
    assert!(totals.get("codegen.target_machines_reused").is_some_and(|reused| *reused > 0), "{totals:?}");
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

/// A module's attribute groups, `#3` to what it holds, braces included.
fn attribute_groups(text: &str) -> BTreeMap<&str, &str> {
    text.lines().filter_map(|line| line.strip_prefix("attributes ")?.split_once(" = ")).collect()
}

/// The parameters each declared intrinsic of a module takes as immediates, `immarg`, by its name.
fn immediate_parameters(text: &str) -> BTreeMap<String, Vec<usize>> {
    let declarations = text.lines().filter(|line| line.starts_with("declare ") && line.contains("@llvm."));
    declarations
        .map(|line| {
            let (start, open) = applied_name(line, 0).expect("a declaration names its function");
            let parameters = split_top_level(bracketed(line, open)).into_iter().enumerate();
            let immediates = parameters.filter(|(_, parameter)| words(parameter).contains(&"immarg"));
            (name_text(&line[start..open]), immediates.map(|(index, _)| index).collect())
        })
        .collect()
}

/// Every place `text` breaks R-294's shape: a value of a type that is not a register-sized scalar or a pointer, an
/// aggregate value, an `i1` outside a branch's condition, an intrinsic FastISel does not select, and a definition
/// without `no-builtins`. An intrinsic's immediate `i1 false`, as the one of `llvm.memcpy` that says it is not
/// volatile, is part of the call and no value; `i1 true` there is a volatile copy, which FastISel hands to
/// SelectionDAG.
fn shape_violations(text: &str) -> Vec<String> {
    let mut violations = Vec::new();
    let immediate_parameters = immediate_parameters(text);
    let attribute_groups = attribute_groups(text);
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
        let immediate = |call: Call| {
            let positions = immediate_parameters.get(&call.callee).into_iter().flatten();
            positions
                .filter(|&&index| call.arguments.get(index).is_some_and(|given| given.trim() == "i1 false"))
                .count()
        };
        let immediates = call_parse(line).map_or(0, immediate);
        let flags = words(line).iter().filter(|word| **word == "i1").count();
        if flags > immediates && !(branch || conversion || overflow_flag) {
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

/// The one `i1` a call may name is the `false` of a parameter its intrinsic declares `immarg`.
#[test]
fn a_shape_scan_passes_an_immediate_flag_and_no_other() {
    let module = |body: &str| {
        format!(
            "define void @f(ptr %0, ptr %1) #0 {{\nentry:\n  {body}\n  ret void\n}}\n\n\
             declare void @llvm.memcpy.p0.p0.i64(ptr noalias writeonly captures(none), ptr noalias readonly \
             captures(none), i64, i1 immarg) #1\n\ndeclare void @g(i8)\n\nattributes #0 = {{ \"no-builtins\" }}\n"
        )
    };
    let copy = "call void @llvm.memcpy.p0.p0.i64(ptr align 8 %0, ptr align 8 %1, i64 16, i1 false)";
    assert_eq!(shape_violations(&module(copy)), Vec::<String>::new());
    for body in [
        copy.replace("i1 false", "i1 true"),
        copy.replace("i1 false", "i1 %2"),
        "call void @g(i1 false)".to_owned(),
        "%2 = select i1 false, i8 1, i8 2".to_owned(),
    ] {
        let violations = shape_violations(&module(&body));
        assert!(violations.iter().any(|violation| violation.starts_with("an i1 outside")), "{body}: {violations:?}");
    }
}

/// The copies of the core program's structs are calls of `llvm.memcpy`, and FastISel selects its whole module, where
/// the control's volatile copies fall back.
#[test]
fn fastisel_selects_the_copies_of_aggregates() {
    const COPY_END: &str = ", i1 false)";
    let (platform, console) = platform_real_captured();
    let path = program_write(&platform, "core_copies", CORE_SOURCE);
    let (code, dumps) = llvm_dump(&platform, &console, &path, &[]);
    assert_eq!(code, 0, "the core program builds in debug");
    let text = &module_texts(&dumps)[0];
    assert!(text.contains("call void @llvm.memcpy.") && text.contains(COPY_END), "the core program copies a struct");
    let fallbacks = |name: &str, text: &str| {
        let module = Path::new(PROGRAM_DIRECTORY).join("core_copies").join(name);
        platform.files.write(&module, text.as_bytes()).expect("the module is written");
        let module = module.to_string_lossy();
        let line = ["-O0", "-fast-isel", "-pass-remarks-missed=sdagisel", "-filetype=null", &module];
        llc_run(&platform, arguments(&line)).lines().filter(|remark| remark.contains("FastISel")).count()
    };
    assert_eq!(fallbacks("copies.ll", text), 0, "FastISel selects the copies");
    assert_ne!(fallbacks("volatile.ll", &text.replace(COPY_END, ", i1 true)")), 0, "a volatile copy falls back");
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
    // A single file builds for every target but `none`, R-008.
    for target in TARGETS.iter().filter(|target| !target.ends_with("-none")) {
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

/// Whether `bytes` are an object of the row `target`: its container and machine.
fn object_is_of(target: &str, bytes: &[u8]) -> bool {
    let (architecture, system) = target.split_once('-').expect("a pair");
    if system == "web" {
        return bytes.starts_with(b"\0asm\x01\0\0\0");
    }
    if system == "windows" {
        let machine: u16 = if architecture == "x86_64" { 0x8664 } else { 0xaa64 };
        return bytes.starts_with(&machine.to_le_bytes());
    }
    let machine: u16 = match architecture {
        "x86_64" => 62,
        "aarch64" => 183,
        _ => 243,
    };
    bytes.starts_with(b"\x7fELF\x02\x01") && bytes.get(18..20) == Some(&machine.to_le_bytes()[..])
}

/// A reader over a wasm object's bytes.
struct WasmReader<'bytes> {
    bytes: &'bytes [u8],
}

impl<'bytes> WasmReader<'bytes> {
    fn take(&mut self, count: usize) -> &'bytes [u8] {
        let (taken, rest) = self.bytes.split_at_checked(count).expect("the object ends inside a section");
        self.bytes = rest;
        taken
    }

    /// An unsigned LEB128 number.
    fn number(&mut self) -> usize {
        let mut value = 0;
        let mut shift = 0;
        loop {
            let byte = self.take(1)[0];
            value |= usize::from(byte & 0x7f) << shift;
            shift += 7;
            if byte < 0x80 {
                return value;
            }
        }
    }

    /// A count and as many bytes.
    fn block(&mut self) -> &'bytes [u8] {
        let count = self.number();
        self.take(count)
    }
}

/// The parameters and results a wasm object imports the function `name` with, each a type's byte.
fn wasm_import_signature<'bytes>(object: &'bytes [u8], name: &str) -> Option<(&'bytes [u8], &'bytes [u8])> {
    const TYPE_SECTION: u8 = 1;
    const IMPORT_SECTION: u8 = 2;
    let mut reader = WasmReader { bytes: object };
    reader.take(8);
    let mut types = Vec::new();
    while !reader.bytes.is_empty() {
        let section = reader.take(1)[0];
        let mut contents = WasmReader { bytes: reader.block() };
        if section == TYPE_SECTION {
            for _ in 0..contents.number() {
                assert_eq!(contents.take(1), [0x60], "a function type");
                types.push((contents.block(), contents.block()));
            }
        }
        if section == IMPORT_SECTION {
            for _ in 0..contents.number() {
                let (_module, field) = (contents.block(), contents.block());
                match contents.take(1)[0] {
                    0 => {
                        let index = contents.number();
                        if field == name.as_bytes() {
                            return types.get(index).copied();
                        }
                    }
                    // A table's element type, then the limits a memory has alone: a flag byte, bit 0 a maximum.
                    kind @ (1 | 2) => {
                        contents.take(usize::from(kind == 1));
                        let limits = 1 + contents.number() % 2;
                        for _ in 0..limits {
                            contents.number();
                        }
                    }
                    _ => {
                        contents.take(2);
                    }
                }
            }
        }
    }
    None
}

/// Hello compiles, without running, to an object of each file for every row of the target table, R-012; the link of a
/// row other than the host's is P8's. FastISel hands on none of it, Windows' argument lowering on `x86_64` counted
/// apart, R-294, and `wasm64` imports `write` with C's signature, the call reaching it by no bridge.
#[test]
fn hello_compiles_to_an_object_for_every_target_row() {
    let rows: Vec<&str> = backend::codegen_llvm::TARGETS.iter().map(|target| target.name).collect();
    let pairs: Vec<&str> = TARGETS.iter().copied().filter(|target| !target.ends_with("-none")).collect();
    assert_eq!(rows, pairs, "the target table is R-012's pairs but `none`'s, P5's");
    let host = backend::codegen_llvm::Target::host().map(|target| target.name);
    let files = RealFileSystem::new();
    let source = files.read(Path::new(HELLO_PATH)).expect("examples/hello reads");
    for target in TARGETS.iter().filter(|target| !target.ends_with("-none")) {
        let (platform, console) = platform_real_captured();
        let name = format!("hello_{target}");
        let path = source_write(&platform, &name, &source);
        let directory = Path::new(PROGRAM_DIRECTORY).join(&name);
        let cache = directory.join("out/cache");
        let objects = if Some(*target) == host { cache } else { cache.join(target) };
        for object in ["main.o", "std-_io.o"].map(|object| objects.join(object)) {
            if platform.files.exists(&object) {
                platform.files.remove_file(&object).expect("an earlier run's object is removed");
            }
        }
        let trace = directory.join("trace.json");
        let trace_text = trace.to_str().expect("the trace's path is UTF-8");
        let code = cli::run(&arguments(&["build", &path, "-target", target, "-compiler_trace", trace_text]), &platform);
        let error = String::from_utf8_lossy(&console.error()).into_owned();
        assert!(code == 0 || (code == 2 && error.contains(CROSS_LINK_PHASE)), "{target} reached the link: {error}");
        let mut object_bytes = 0;
        for object in ["main.o", "std-_io.o"] {
            let bytes = platform.files.read(&objects.join(object)).expect("the object is written");
            assert!(object_is_of(target, &bytes), "{object} is an object of {target}");
            object_bytes += bytes.len() as u64;
            if *target == "wasm64-web" && object == "std-_io.o" {
                const S32: u8 = 0x7f;
                const S64: u8 = 0x7e;
                let signature = wasm_import_signature(&bytes, "write").expect("`write` is imported");
                assert_eq!(signature, (&[S32, S64, S64][..], &[S64][..]), "write(int, const void *, size_t)");
                assert!(!bytes.windows(8).any(|window| window == b"_bitcast"), "a call of `write` drops its arguments");
            }
        }
        let trace: serde_json::Value =
            serde_json::from_slice(&platform.files.read(&trace).expect("the trace is written")).expect("JSON");
        let totals = counter_totals(&trace);
        let apart = if *target == "x86_64-windows" { totals[FUNCTION_COUNTER] } else { 0 };
        assert_eq!(totals[FALLBACK_APART_COUNTER], apart, "{target}: {totals:?}");
        assert_eq!(totals[FALLBACK_COUNTER], 0, "{target}: {totals:?}");
        assert_eq!((totals["link.objects"], totals["link.bytes"]), (2, object_bytes), "{target}: {totals:?}");
        let spans = |name: &str| {
            let events = trace["traceEvents"].as_array().expect("the trace has events");
            events.iter().filter(|event| event["ph"] == "B" && event["name"] == name).count()
        };
        assert_eq!(spans("objects_write"), 1, "{target}: the write of the objects is one span");
        assert_eq!(spans("c_imports_check"), 1, "{target}: the imports' check");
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

/// `unit.f(u32) -> u32`: a yield at site 1, a doubling, a `multiply_wrap` whose value nothing reads, and yields at
/// sites 2, 2 and 3, each a `yield` with its site number as the first operand; and `unit.counted(u32) -> u32`, a loop
/// of `COUNTED_TRIPS` iterations whose body is one yield at `COUNTED_SITE`, which unrolling would copy.
fn yield_module() -> Module {
    let yield_opcode = yield_opcode();
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.f");
    let u32_type = Type::class(Class::U32);
    let mut builder = FunctionBuilder::new(symbol, &[u32_type], u32_type);
    let value = builder.parameter(0);
    builder.instruction_push(yield_opcode, Type::VOID, [1, Value::NONE.0]);
    let doubled = builder.binary(Opcode::AddWrap, u32_type, value, value);
    builder.binary(Opcode::MultiplyWrap, u32_type, doubled, value);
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
    let more = builder.compare(Opcode::CompareLess, next, trips);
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
        assert_eq!(
            multiply, multiply_kept,
            "{mode}: the unread `multiply_wrap` stays only without optimization: {text}"
        );
        let counted = function_body(&text, "unit.counted");
        assert_eq!(yield_calls(&counted), 1, "{mode}: the loop's yield is never duplicated by unrolling: {text}");
    }
}

// --------------------------------------------------------------------------- calls through function values, R-053

/// `unit.value(place: *fn, argument: u32) -> u32` calls the function value at `place`, its code and its environment,
/// and `unit.pointer` with the same parameters calls the C function whose address lies there.
fn calls_through_memory_module() -> Module {
    let mut symbols = Symbols::default();
    let [value_symbol, pointer_symbol] =
        ["unit.value", "unit.pointer"].map(|name| symbols.add(SymbolKind::Function, name.as_bytes()));
    let (pointer, u32_type) = (Type::class(Class::Pointer), Type::class(Class::U32));

    let mut builder = FunctionBuilder::new(value_symbol, &[pointer, u32_type], u32_type);
    let (place, argument) = (builder.parameter(0), builder.parameter(1));
    let function_layout = builder.layout_add(16, 8, &[(0, pointer), (8, pointer)]);
    let code_place = builder.field(function_layout, place, 0);
    let code = builder.load(pointer, code_place);
    let environment_place = builder.field(function_layout, place, 1);
    let environment = builder.load(pointer, environment_place);
    let result = builder.call_value(code, environment, u32_type, &[argument]);
    builder.return_value(Some(result));
    let through_value = builder.finish();

    let mut builder = FunctionBuilder::new(pointer_symbol, &[pointer, u32_type], u32_type);
    let (place, argument) = (builder.parameter(0), builder.parameter(1));
    let code = builder.load(pointer, place);
    let result = builder.call_c(code, u32_type, &[argument]);
    builder.return_value(Some(result));
    let through_pointer = builder.finish();

    Module { name: "unit".to_owned(), symbols, functions: vec![through_value, through_pointer], entry: None }
}

/// The environment's place and its load are the only instructions a call through a function value adds to C's.
#[test]
fn a_call_through_a_function_value_adds_only_its_environment_to_a_c_call() {
    let module = Arc::new(calls_through_memory_module());
    assert_eq!(module_verify(&module), Ok(()), "the calls verify");
    let targets = [
        ("x86_64-pc-linux-gnu", "ptr nest ", 2),
        ("aarch64-unknown-linux-gnu", "ptr nest ", 2),
        ("riscv64-unknown-linux-gnu", "ptr nest ", 2),
        ("wasm64-unknown-unknown", "@__nya_environment", 3),
    ];
    for (triple, environment_passed, instructions_added) in targets {
        let mut options = CodegenOptions { verify: true, text: true, ..CodegenOptions::release() };
        options.target.triple = triple.to_owned();
        let object = module_generate(&module, &options).unwrap_or_else(|error| panic!("{triple}: {error}"));
        let text = object.text.expect("text was asked");
        let instructions = |name: &str| {
            let body = function_body(&text, name);
            body.iter().filter(|line| line.starts_with("  ")).map(|line| (*line).to_owned()).collect::<Vec<_>>()
        };

        let (through_value, through_pointer) = (instructions("unit.value"), instructions("unit.pointer"));
        assert_eq!(through_value.len(), through_pointer.len() + instructions_added, "{triple}: {text}");
        let passes_environment = through_value.iter().any(|line| line.contains(environment_passed));
        assert!(passes_environment, "{triple}: the environment is passed beside the arguments: {text}");
    }
}

/// `unit.closure(environment, argument: u32) -> u32`, a closure's code that calls the function value its environment
/// holds before it reads anything else there.
fn closure_module() -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.closure");
    let (pointer, u32_type) = (Type::class(Class::Pointer), Type::class(Class::U32));
    let mut builder = FunctionBuilder::new(symbol, &[pointer, u32_type], u32_type);
    builder.environment_take();
    let (environment, argument) = (builder.parameter(0), builder.parameter(1));
    let code = builder.load(pointer, environment);
    let called = builder.call_value(code, code, u32_type, &[argument]);
    let captured = builder.load(u32_type, environment);
    let sum = builder.binary(Opcode::AddWrap, u32_type, called, captured);
    builder.return_value(Some(sum));
    Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

/// On wasm64 the call inside writes the word again, so the closure's code reads it before everything else.
#[test]
fn a_closures_code_reads_its_environment_first() {
    let module = Arc::new(closure_module());
    assert_eq!(module_verify(&module), Ok(()), "the closure verifies");
    for triple in ["x86_64-pc-linux-gnu", "aarch64-unknown-linux-gnu", "riscv64-unknown-linux-gnu"] {
        let mut options = options_with_text();
        options.target.triple = triple.to_owned();
        let object = module_generate(&module, &options).unwrap_or_else(|error| panic!("{triple}: {error}"));
        let text = object.text.expect("text was asked");
        let definition = text.lines().find(|line| line.starts_with("define") && line.contains("@unit.closure("));
        let definition = definition.unwrap_or_else(|| panic!("{triple}: the closure is defined: {text}"));
        assert!(definition.contains("ptr nest "), "{triple}: {definition}");
    }

    let mut options = options_with_text();
    options.target.triple = "wasm64-unknown-unknown".to_owned();
    let object = module_generate(&module, &options).unwrap_or_else(|error| panic!("wasm64: {error}"));
    let text = object.text.expect("text was asked");
    let body = function_body(&text, "unit.closure");
    let first = body.iter().find(|line| line.starts_with("  ")).expect("the closure has instructions");
    assert!(first.contains(" load ptr, ptr @__nya_environment"), "{text}");
    let reads = body.iter().filter(|line| line.contains(" load ") && line.contains("@__nya_environment")).count();
    assert_eq!(reads, 1, "the word is read once: {text}");
}

/// A `call` passes no environment, so it calls no closure's code.
#[test]
fn a_closures_code_is_called_with_its_environment_alone() {
    let mut module = closure_module();
    let symbol = module.symbols.add(SymbolKind::Function, b"unit.caller");
    let (pointer, u32_type) = (Type::class(Class::Pointer), Type::class(Class::U32));
    let mut builder = FunctionBuilder::new(symbol, &[pointer, u32_type], u32_type);
    let (environment, argument) = (builder.parameter(0), builder.parameter(1));
    let called = builder.call(module.functions[0].symbol, u32_type, &[environment, argument]);
    builder.return_value(Some(called));
    module.functions.push(builder.finish());
    let refused = module_verify(&module).expect_err("a direct call of a closure's code");
    assert!(refused.rule.contains("environment"), "{refused}");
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
    let done = builder.compare(Opcode::Equal, count, zero);
    builder.branch(done, (1, &[]), (2, &[]));
    builder.block_begin(&[]);
    builder.return_value(Some(steps));
    builder.block_begin(&[]);
    let rest = builder.binary(Opcode::SubtractWrap, u64_type, count, one);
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

/// A `for` over a `Range(u64)`, whose walk calls `language/core`'s `Range.next`, an instance under 64 IR instructions.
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
        io.println(\"4950\");
    } else {
        io.println(\"wrong\");
    }
};
";

const ELF_SECTION_SYMBOLS: u32 = 2;
const ELF_BINDING_WEAK: u8 = 2;

/// Each symbol of an ELF64 little-endian file's `.symtab`: its name, whether it is defined and its binding.
pub(crate) fn elf_symbols(bytes: &[u8]) -> Vec<(String, bool, u8)> {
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

// ------------------------------------------------------------------------- P6's gate: loops compile to one code

/// Where P6's same-code tests write the programs they build, under the tests' build directory.
const SAME_CODE_DIRECTORY: &str = "same_code";
/// The mode the same-code tests build at: "the same code" is the code written to the object, after LLVM's passes.
const SAME_CODE_MODE: &str = "release";
/// Callees that allocate: `std/arena`'s functions, by their prefix ending in `.`, and C's allocator, by name.
const ALLOCATING_CALLEES: &[&str] = &["@arena.", "@\"arena.", "@malloc", "@calloc", "@realloc", "@aligned_alloc"];

/// Whether the callee `called` is one of `ALLOCATING_CALLEES`.
fn allocates(called: &str) -> bool {
    ALLOCATING_CALLEES.iter().any(|allocating| {
        if allocating.ends_with('.') { called.starts_with(allocating) } else { called == *allocating }
    })
}

/// `nya build <program> release -format json` over `source` on the real platform, its console captured; the
/// build must succeed, and every module LLVM's passes left is returned.
fn optimized_build(name: &str, source: &str) -> Vec<cli::OptimizedModule> {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path = Path::new(crate::BUILD_DIRECTORY).join(SAME_CODE_DIRECTORY).join(name).join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    let path_text = path.to_str().expect("the build directory is UTF-8");
    let arguments: Vec<String> =
        ["build", path_text, SAME_CODE_MODE, "-format", "json"].iter().map(|word| (*word).to_owned()).collect();
    let (code, modules) = cli::run_keeping_optimized_modules(&arguments, &platform);
    assert_eq!(code, 0, "{name} builds: {}", String::from_utf8_lossy(&console.output()));
    assert!(modules.iter().all(|module| module.level == 2), "a release build runs its passes at level 2");
    modules
}

/// Whether `line` defines the function `name`, its symbol bare or quoted, with a body of its own: an
/// `available_externally` copy another module imported, as ThinLTO makes, defines nothing.
fn defines(line: &str, name: &str) -> bool {
    line.starts_with("define ")
        && !line.contains(" available_externally ")
        && (line.contains(&format!("@{name}(")) || line.contains(&format!("@\"{name}\"(")))
}

/// Whether the `define` line `header` is a one-definition copy, `linkonce_odr` or `weak_odr`, that the linker merges.
fn merged_copy(header: &str) -> bool {
    header.contains(" linkonce_odr ") || header.contains(" weak_odr ")
}

/// The lines of the function `name`, from its `define` to its closing brace: its one definition of strong linkage, or
/// where it has none, its first one-definition copy, all copies being one function by the one-definition rule.
fn function_lines<'a>(modules: &'a [cli::OptimizedModule], name: &str) -> Vec<&'a str> {
    let mut found: Vec<Vec<&str>> = Vec::new();
    for module in modules {
        let mut lines = module.text.lines().skip_while(|line| !defines(line, name));
        let Some(header) = lines.next() else { continue };
        let mut function = vec![header];
        for line in lines {
            function.push(line);
            if line == "}" {
                break;
            }
        }
        found.push(function);
    }
    let strong: Vec<usize> = (0..found.len()).filter(|&index| !merged_copy(found[index][0])).collect();
    match strong.as_slice() {
        [index] => found.swap_remove(*index),
        [] => {
            assert!(!found.is_empty(), "`{name}` is defined in some module");
            found.swap_remove(0)
        }
        _ => panic!("`{name}` has {} definitions of strong linkage, not one", strong.len()),
    }
}

/// The code of the function `name`: its own name, its local value and block names, comments, debug records and
/// metadata attachments made uniform, so two functions compare by the code alone.
fn function_code(modules: &[cli::OptimizedModule], name: &str) -> Vec<String> {
    let mut locals: BTreeMap<String, usize> = BTreeMap::new();
    let mut code = Vec::new();
    for line in function_lines(modules, name) {
        let trimmed = line.trim_start();
        if trimmed.starts_with("#dbg_") || trimmed.contains("@llvm.dbg.") {
            continue;
        }
        let without_comment = line.split(';').next().unwrap_or_default().trim_end();
        let without_metadata = without_comment.split(", !").next().unwrap_or_default();
        let mut text: String = if without_metadata.starts_with("define ") {
            without_metadata
                .replace(&format!("@\"{name}\"("), "@function(")
                .replace(&format!("@{name}("), "@function(")
                .split(' ')
                .filter(|word| !word.starts_with('!'))
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            without_metadata.to_owned()
        };
        if let Some(label) = text.strip_suffix(':')
            && !label.starts_with(' ')
        {
            text = format!("%{label}:");
        }
        if !text.is_empty() {
            code.push(locals_renamed(&text, &mut locals));
        }
    }
    code
}

/// `line` with each local name, `%` and a name or a quoted name, replaced by its index of first appearance.
fn locals_renamed(line: &str, locals: &mut BTreeMap<String, usize>) -> String {
    let mut renamed = String::new();
    let mut characters = line.chars().peekable();
    while let Some(character) = characters.next() {
        if character != '%' {
            renamed.push(character);
            continue;
        }
        let mut local = String::new();
        if characters.peek() == Some(&'"') {
            characters.next();
            local.push('"');
            for quoted in characters.by_ref() {
                local.push(quoted);
                if quoted == '"' {
                    break;
                }
            }
        } else {
            while let Some(&next) = characters.peek() {
                if !(next.is_ascii_alphanumeric() || "$._-".contains(next)) {
                    break;
                }
                local.push(next);
                characters.next();
            }
        }
        let next_index = locals.len();
        let index = *locals.entry(local).or_insert(next_index);
        renamed.push_str(&format!("%l{index}"));
    }
    renamed
}

/// The callee of a `call` or `invoke` line: the global, `@`, or local, `%`, written right before its argument list,
/// so a return type, `%main.Pair`, or a function type, `(ptr, ...)`, before it is never read as the callee.
fn callee(line: &str) -> Option<&str> {
    let after = line.split_once(" call ").or_else(|| line.split_once(" invoke ")).map(|(_, after)| after)?;
    after
        .split(' ')
        .find(|word| (word.starts_with('@') || word.starts_with('%')) && word.contains('('))
        .and_then(|word| word.split_once('('))
        .map(|(called, _)| called)
}

/// The name of the function the `define` line `header` defines, its symbol bare or quoted.
fn defined_name(header: &str) -> Option<&str> {
    let (_, symbol) = header.split_once(" @")?;
    match symbol.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"').map(|(name, _)| name),
        None => symbol.split_once('(').map(|(name, _)| name),
    }
}

/// The code of every function a program's modules define, by name, so two programs that differ in one form compare by
/// all the code they compile to: a function inlined into its caller and deleted is compared inside that caller.
fn program_code(modules: &[cli::OptimizedModule]) -> BTreeMap<String, Vec<String>> {
    let names: BTreeSet<&str> = modules
        .iter()
        .flat_map(|module| module.text.lines())
        .filter(|line| line.starts_with("define ") && !line.contains(" available_externally "))
        .filter_map(defined_name)
        .collect();
    names.into_iter().map(|name| (name.to_owned(), function_code(modules, name))).collect()
}

/// The callees of every call in a program's modules: a global by its name, every indirect callee as `%`.
fn program_callees(modules: &[cli::OptimizedModule]) -> BTreeSet<String> {
    modules
        .iter()
        .flat_map(|module| module.text.lines())
        .filter_map(callee)
        .map(|called| if called.starts_with('%') { "%".to_owned() } else { called.to_owned() })
        .collect()
}

/// The program `total` is built into: `{LOOP}` stands for `total`'s loop over `countdown`, the rest is one text.
const TOTAL_PROGRAM: &str = r#"scope main;

const .{ io } := scope "std";

const Countdown := struct {
    left: u32;
};

const Countdown.next := fn(state: *mut Countdown) -> ?u32 {
    if state.left == 0 {
        return .none;
    }
    state.left -= 1;
    return state.left;
};

const total := fn(start: u32) -> u32 {
    let countdown: Countdown = .{ left = start };
    let mut sum: u32 = 0;
{LOOP}
    return sum;
};

const main := fn() {
    io.println(f"{total(4)}");
};
"#;

const TOTAL_FOR: &str = "    for entry in countdown {
        sum += entry;
    }";

const TOTAL_WHILE_LET: &str = "    let mut walk := countdown.walk();
    while let .some(entry) := walk.next() {
        sum += entry;
    }";

#[test]
fn r194_for_compiles_to_the_same_code_as_while_let_over_next() {
    let with_for = optimized_build("r194_for", &TOTAL_PROGRAM.replace("{LOOP}", TOTAL_FOR));
    let with_while_let = optimized_build("r194_while_let", &TOTAL_PROGRAM.replace("{LOOP}", TOTAL_WHILE_LET));
    let for_code = program_code(&with_for);
    assert!(!for_code.is_empty(), "the program defines functions");
    assert_eq!(
        for_code,
        program_code(&with_while_let),
        "`for entry in countdown` is `while let .some(entry) := walk.next()`"
    );
}

/// The program `count` is built into: `{BODY}` stands for `count`'s body, the rest is one text.
const COUNT_PROGRAM: &str = r#"scope main;

const .{ io, iter } := scope "std";

const count := fn(values: Slice(*s32), threshold: s32) -> u64 {
{BODY}
};

const main := fn() {
    let values: s32[6] = .{ 3, 1, 4, 1, 5, 9 };
    io.println(f"{count(values[..], 2)}");
};
"#;

const COUNT_PIPELINE: &str =
    "    return values |> iter.filter(fn[threshold](value) *value > threshold) |> iter.count();";

const COUNT_LOOP: &str = "    let mut found: u64 = 0;
    for value in values {
        if *value > threshold {
            found += 1;
        }
    }
    return found;";

#[test]
fn r217_a_capturing_pipeline_compiles_to_its_hand_written_loop() {
    let pipeline = optimized_build("r217_pipeline", &COUNT_PROGRAM.replace("{BODY}", COUNT_PIPELINE));
    let hand_written = optimized_build("r217_loop", &COUNT_PROGRAM.replace("{BODY}", COUNT_LOOP));
    let loop_callees = program_callees(&hand_written);
    for called in program_callees(&pipeline).difference(&loop_callees) {
        assert!(called != "%", "a `$` literal capturing `threshold` is no indirect call");
        assert!(!allocates(called), "the pipeline allocates nothing: it calls {called}");
    }
    let pipeline_code = program_code(&pipeline);
    assert!(!pipeline_code.is_empty(), "the program defines functions");
    assert_eq!(
        pipeline_code,
        program_code(&hand_written),
        "`iter.filter(fn[threshold](value) ...) |> iter.count()` is the loop written out by hand"
    );
}

// ------------------------------------------------------------------------- what the backend hands to LLVM, P6

/// The modes a build runs at and the optimization level each runs its passes at, COMPILER_SPEC, Backends.
const MODE_LEVELS: &[(&str, u64)] = &[("debug", 0), ("dev", 1), ("release", 2), ("profile", 2)];
/// The modes whose `nya run` hands ORC modules of its own, one per file of first-called functions, and their levels.
const RUN_MODE_LEVELS: &[(&str, u64)] = &[("debug", 0), ("dev", 1)];
/// The examples P6's gate builds, besides any other `examples/` holds.
const EXAMPLES_REQUIRED: &[&str] = &["examples/hello", "examples/first_light", "examples/algebraic"];
const EXAMPLES_DIRECTORY: &str = "examples";
/// The facade's source, which never calls inkwell's inbounds GEP builders, R-348.
const FACADE_SOURCE: &str = "crates/nya_native/src/llvm.rs";
const FACADE_GEPS_FORBIDDEN: &[&str] = &["build_struct_gep", "build_in_bounds_gep"];
/// The parameter attributes that imply an unaliased pointer, R-087.
const UNALIASED_ATTRIBUTES: &[&str] = &["noalias", "nocapture", "captures(none)"];
/// The flags R-348 allows only where a nya check of their fact precedes them in the same block; the rest of
/// `POISON_FLAGS` no module carries at all.
const CHECKED_FLAGS: &[&str] = &["nsw", "nuw", "exact", "inbounds", "nusw"];
/// Beside `POISON_FLAGS`, the attributes, flags and metadata kinds that add undefinedness whose violation is not on
/// R-325's list, so no module the backend hands LLVM carries one, R-348: tokens of an instruction, a definition, a
/// declaration or an attribute group one of them names, matched as `token_matched` says.
const UNDEFINEDNESS_TOKENS: &[&str] = &[
    "!noundef",
    "!range",
    "range(",
    "captures(",
    "dereferenceable(",
    "dereferenceable_or_null(",
    "!dereferenceable",
    "!dereferenceable_or_null",
    "!invariant.load",
    "readonly",
    "writeonly",
    "readnone",
    "writable",
    "dead_on_unwind",
    "initializes(",
    "nofpclass(",
    "returned",
    "mustprogress",
    "willreturn",
    "nosync",
    "nofree",
    "memory(",
    "speculatable",
    "nneg",
    "disjoint",
    "samesign",
    "inrange(",
    "nnan",
    "ninf",
    "nsz",
    "arcp",
    "contract",
    "afn",
    "reassoc",
    "fast",
];
/// The metadata kinds an instruction may carry: a location, R-087's scopes, and the `nonnull` and alignment of a
/// loaded `*T`, R-254, `!nonnull` never on a load from C memory.
const METADATA_KINDS_ALLOWED: &[&str] = &["!dbg", "!alias.scope", "!noalias", "!nonnull", "!align"];
/// How far a value is followed back through the instructions defining it.
const DERIVATION_DEPTH_MAX: usize = 64;
const STATUS_TRAP: u64 = 101;
/// Where each P6 program's project is written, under `PROGRAM_DIRECTORY`.
const PROJECT_DIRECTORY: &str = "p6";

/// How a project's `build.nl` sets its checks, R-121, R-240.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Checks {
    On,
    /// `checks = .off` on the executable.
    OffForExecutable,
    /// `checks_off = .{ "src/main" }`, naming the one module, its path without the extension, R-026.
    OffForModule,
}

const CHECKS_OFF: [Checks; 2] = [Checks::OffForExecutable, Checks::OffForModule];

impl Checks {
    fn is_off(self) -> bool {
        self != Checks::On
    }
}

/// A nya project's `build.nl`: one executable `main` from `src/main.nl`, its checks set as `checks` says, the line's
/// kind read as without one.
fn build_source(checks: Checks) -> String {
    let setting = match checks {
        Checks::On => "",
        Checks::OffForExecutable => ", checks = .off",
        Checks::OffForModule => ", checks_off = .{ \"src/main\" }",
    };
    format!(
        "scope build;\n\nconst .{{ build }} := scope \"std\";\nconst default := scope \"std/build/default\";\n\nconst \
         main := fn(builder: *mut build.Builder) {{\n    default.line_read(builder);\n    build.add_executable(builder, .{{ name = \"main\", root = \"src/main.nl\"{setting} }});\n}};\n"
    )
}

/// Writes the project `name` with `source` as `src/main.nl` under `PROGRAM_DIRECTORY` and returns its path.
fn checks_project_write(platform: &Platform, name: &str, source: &str, checks: Checks) -> String {
    let directory = Path::new(PROGRAM_DIRECTORY).join(PROJECT_DIRECTORY).join(name);
    platform.files.write(&directory.join("build.nl"), build_source(checks).as_bytes()).expect("build.nl writes");
    platform.files.write(&directory.join("src/main.nl"), source.as_bytes()).expect("src/main.nl writes");
    directory.to_str().expect("the build directory is UTF-8").to_owned()
}

/// What one `nya run` of a project gave: its exit code and what it wrote to each stream.
#[derive(Debug)]
struct Ran {
    exit_code: u64,
    stdout: String,
    stderr: String,
}

impl Ran {
    fn stderr_first_line(&self) -> &str {
        self.stderr.lines().next().unwrap_or_default()
    }
}

/// `nya run <project> <mode> -format json` on the real platform, its console captured.
fn project_run(name: &str, source: &str, mode: &str, checks: Checks) -> Ran {
    let (platform, console) = platform_real_captured();
    let path = checks_project_write(&platform, name, source, checks);
    let code = cli::run(&arguments(&["run", &path, mode, "-format", "json"]), &platform);
    let events = console_events(&console);
    let stream = |name: &str| -> String {
        events
            .iter()
            .filter(|event| event["event"] == "output" && event["stream"] == name)
            .map(|event| event["text"].as_str().expect("an output event's text is a string"))
            .collect()
    };
    let summary = events.last().expect("a summary closes the output");
    assert_eq!(summary["event"], "summary", "{name}: {events:?}");
    let exit_code = summary["exit_code"].as_u64().expect("the summary names the exit code");
    assert_eq!(u64::from(code), exit_code, "{name}: cli::run returns the summary's exit code");
    Ran { exit_code, stdout: stream("stdout"), stderr: stream("stderr") }
}

/// One `llvm` dump event: the file its module lowers, the level its passes run at and the module's IR before them.
struct DumpedModule {
    file: String,
    level: Option<u64>,
    text: String,
}

/// `nya <command> <path> <mode> -compiler_dump llvm`, which must exit 0 and hand LLVM at least one module:
/// `build` hands the pass manager a module per file, and `run` in `debug` and `dev` hands ORC its own, COMPILER_SPEC,
/// R-069.
fn modules_handed_by(command: &str, path: &str, mode: &str) -> Vec<DumpedModule> {
    let (platform, console) = platform_real_captured();
    let (code, dumps) = llvm_dump_of(&platform, &console, &[command, path, mode], &[]);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    assert_eq!(code, 0, "nya {command} {path} {mode}: {output}");
    assert!(!dumps.is_empty(), "nya {command} {path} {mode} handed LLVM no module: {output}");
    dumps
        .iter()
        .map(|dump| DumpedModule {
            file: dump["file"].as_str().expect("an llvm dump names its file").to_owned(),
            level: dump["level"].as_u64(),
            text: dump["text"].as_str().expect("an llvm dump carries its module's IR").to_owned(),
        })
        .collect()
}

fn modules_handed(path: &str, mode: &str) -> Vec<DumpedModule> {
    modules_handed_by("build", path, mode)
}

fn modules_of_project(name: &str, source: &str, mode: &str, checks: Checks) -> Vec<DumpedModule> {
    let platform = Platform::real();
    let path = checks_project_write(&platform, name, source, checks);
    modules_handed(&path, mode)
}

/// Every program under `examples/`: a directory with `build.nl`, or else the directory's `main.nl`.
fn example_paths() -> Vec<String> {
    let platform = Platform::real();
    let mut paths: Vec<String> = Vec::new();
    for directory in platform.files.read_dir(Path::new(EXAMPLES_DIRECTORY)).expect("examples/ lists") {
        if platform.files.exists(&directory.join("build.nl")) {
            paths.push(directory.to_str().expect("an example's path is UTF-8").to_owned());
        } else if platform.files.exists(&directory.join("main.nl")) {
            paths.push(directory.join("main.nl").to_str().expect("an example's path is UTF-8").to_owned());
        }
    }
    paths.sort();
    for required in EXAMPLES_REQUIRED {
        assert!(
            paths.iter().any(|path| path == required || path.starts_with(&format!("{required}/"))),
            "`{required}` is among the examples: {paths:?}"
        );
    }
    paths
}

// -------------------------------------------------------------------------- reading a function's blocks

/// The lines a scan reads: instructions, definitions and declarations, without a metadata node, a global's
/// initializer, an attribute group, read where a scanned line names it, or an intrinsic's declaration, since
/// `llvm.memcpy` carries `noalias` by LLVM's contract.
fn scanned_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().map(str::trim).filter(|line| {
        !line.starts_with('!')
            && !line.starts_with('@')
            && !line.starts_with(';')
            && !line.starts_with("attributes ")
            && !(line.starts_with("declare") && line.contains("@llvm."))
    })
}

/// The tokens of a line, split at spaces and commas, outside any quoted name: a nya function's LLVM name is its
/// quoted stable symbol with its signature, R-025, whose words are no tokens of the line.
fn line_tokens(line: &str) -> impl Iterator<Item = &str> {
    line.split('"').step_by(2).flat_map(|unquoted| unquoted.split([' ', ','])).filter(|token| !token.is_empty())
}

/// The name a symbol declares, before its signature: `main.both` of `main.both(*mut u32) -> void`.
fn symbol_name(symbol: &str) -> &str {
    symbol.split_once('(').map_or(symbol, |(name, _)| name)
}

/// The item of `list`, its blanks trimmed, that `token`, its `@` dropped, is: an exact match, the item applied, as
/// `llvm.assume` is in `@llvm.assume(i1`, or a prefix where the item ends in `(`.
fn token_matched<'list>(token: &str, list: &[&'list str]) -> Option<&'list str> {
    let bare = token.trim_start_matches('@');
    list.iter().copied().find(|item| {
        let item = item.trim();
        bare == item
            || bare.strip_prefix(item).is_some_and(|rest| rest.starts_with('('))
            || (item.ends_with('(') && bare.starts_with(item))
    })
}

/// What `token` is of the undefinedness no module carries: `POISON_FLAGS` but the checked flags, and
/// `UNDEFINEDNESS_TOKENS`.
fn undefinedness_token(token: &str) -> Option<&'static str> {
    let unchecked = token_matched(token, POISON_FLAGS).filter(|flag| !CHECKED_FLAGS.contains(&flag.trim()));
    unchecked.or_else(|| token_matched(token, UNDEFINEDNESS_TOKENS))
}

/// The text of an instruction after the value it defines, the whole line for one that defines none.
fn instruction(line: &str) -> &str {
    line.split_once(" = ").map_or(line, |(_, rest)| rest)
}

/// The `%` names `text` mentions, in order.
fn names_in(text: &str) -> Vec<&str> {
    let is_name = |character: char| character.is_ascii_alphanumeric() || matches!(character, '.' | '_' | '-' | '$');
    let mut names = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        let after = &rest[start + 1..];
        let length = after.find(|character| !is_name(character)).unwrap_or(after.len());
        if length > 0 {
            names.push(&rest[start..start + 1 + length]);
        }
        rest = &after[length..];
    }
    names
}

/// A metadata attachment's kind, `!dbg` or `!alias.scope`, unlike a node, `!7`, or a specialized node, `!DIFile(`.
fn is_metadata_kind(token: &str) -> bool {
    token.strip_prefix('!').and_then(|rest| rest.chars().next()).is_some_and(|first| first.is_ascii_lowercase())
}

/// A function `functions_parse` read, by basic block: its parameters' names in order and its blocks, each its label
/// without the `%`, empty for an entry block printed without one, and its lines, trimmed.
struct FunctionText<'text> {
    parameters: Vec<&'text str>,
    blocks: Vec<(&'text str, Vec<&'text str>)>,
}

impl<'text> FunctionText<'text> {
    fn of(function: &'text Function) -> Self {
        let parameters = function
            .parameters
            .iter()
            .filter_map(|parameter| parameter.split_whitespace().last().filter(|word| word.starts_with('%')))
            .collect();
        let mut blocks: Vec<(&str, Vec<&str>)> = vec![("", Vec::new())];
        for line in function.body.iter().map(|line| line.trim()) {
            if line.is_empty() || line.starts_with(';') {
                continue;
            }
            let label = line.split_whitespace().next().and_then(|word| word.strip_suffix(':'));
            match (label, blocks.last_mut()) {
                (Some(label), _) => blocks.push((label.trim_matches('"'), Vec::new())),
                (None, Some((_, block))) => block.push(line),
                (None, None) => {}
            }
        }
        blocks.retain(|(label, block)| !(label.is_empty() && block.is_empty()));
        FunctionText { parameters, blocks }
    }

    fn lines(&self) -> impl Iterator<Item = &'text str> + '_ {
        self.blocks.iter().flat_map(|(_, block)| block.iter().copied())
    }

    /// The instruction defining `value`, the text after its ` = `.
    fn definition(&self, value: &str) -> Option<&'text str> {
        self.lines().find_map(|line| line.strip_prefix(value).and_then(|rest| rest.strip_prefix(" = ")))
    }

    /// The function's own values `text` names, its parameters and what it defines, in order.
    fn operands<'line>(&self, text: &'line str) -> Vec<&'line str> {
        names_in(text)
            .into_iter()
            .filter(|name| self.parameters.contains(name) || self.definition(name).is_some())
            .collect()
    }

    /// The pointer an element address `getelementptr` steps from, `None` for a global or another instruction.
    fn element_base<'line>(&self, definition: &'line str) -> Option<&'line str> {
        definition.strip_prefix("getelementptr ")?;
        let parts = split_top_level(definition);
        self.operands(parts.get(1)?).first().copied()
    }

    /// The value an address is an element or field address of, through every `getelementptr`.
    fn address_base<'value>(&self, mut address: &'value str) -> &'value str
    where
        'text: 'value,
    {
        for _ in 0..DERIVATION_DEPTH_MAX {
            match self.definition(address).and_then(|definition| self.element_base(definition)) {
                Some(base) => address = base,
                None => break,
            }
        }
        address
    }

    /// The values the function stores into the stack slot `slot` or a field of it, of every type or only pointers.
    fn stored_into(&self, slot: &str, pointers_only: bool) -> Vec<&'text str> {
        self.lines()
            .filter(|line| line.starts_with(if pointers_only { "store ptr " } else { "store " }))
            .filter_map(|line| {
                let operands = self.operands(line);
                let (value, address) = (operands.first()?, operands.last()?);
                (operands.len() >= 2 && self.address_base(address) == slot).then_some(*value)
            })
            .collect()
    }

    fn is_stack_slot(&self, value: &str) -> bool {
        self.definition(value).is_some_and(|definition| definition.starts_with("alloca "))
    }

    /// The one pointer the function stored to the stack slot `slot`, however often.
    fn pointer_stored_once(&self, slot: &str) -> Option<&'text str> {
        match self.stored_into(slot, true).into_iter().collect::<BTreeSet<_>>().into_iter().collect::<Vec<_>>()[..] {
            [stored] => Some(stored),
            _ => None,
        }
    }

    /// The address `address` is, through field and element addresses at offset zero and a pointer the function
    /// stored to one stack slot of its own, once, and loaded back.
    fn address_resolved<'value>(&self, mut address: &'value str) -> &'value str
    where
        'text: 'value,
    {
        for _ in 0..DERIVATION_DEPTH_MAX {
            let Some(definition) = self.definition(address) else { break };
            let next = match definition.split_whitespace().next() {
                Some("getelementptr") => {
                    let parts = split_top_level(definition);
                    let at_zero = parts.iter().skip(2).all(|index| index.split_whitespace().last() == Some("0"));
                    self.element_base(definition).filter(|_| at_zero)
                }
                Some("load") => self
                    .operands(definition)
                    .last()
                    .copied()
                    .filter(|slot| self.is_stack_slot(slot))
                    .and_then(|slot| self.pointer_stored_once(slot)),
                _ => None,
            };
            match next {
                Some(next) => address = next,
                None => break,
            }
        }
        address
    }

    /// Whether `value` is memory of the function's own frame, an `alloca`, or a global, so two of them at different
    /// names never overlap.
    fn is_own_place(&self, value: &str) -> bool {
        value.starts_with('@') || self.is_stack_slot(value)
    }

    /// Whether a `llvm.memcpy` from `source` to `destination` is the exact self-copy LangRef allows.
    fn is_self_copy(&self, destination: &str, source: &str) -> bool {
        self.address_resolved(destination) == self.address_resolved(source)
    }

    /// Whether a `llvm.memcpy` from `source` to `destination` is between places proven distinct: two of the
    /// function's own places, or field addresses of two, at different names, R-348.
    fn is_distinct_copy(&self, destination: &str, source: &str) -> bool {
        let destination = self.address_base(self.address_resolved(destination));
        let source = self.address_base(self.address_resolved(source));
        destination != source && self.is_own_place(destination) && self.is_own_place(source)
    }

    /// The parameter a pointer is the argument's own pointer of, R-087: the parameter itself, through element and
    /// field addresses, a part of an aggregate, a pointer spilled to the function's own stack slot and loaded back,
    /// and the `start` a slice parameter at `slice_from` or after holds, loaded from its first word. A pointer loaded
    /// from any other memory reached through an argument is no argument's own, so it gives `None`.
    fn pointer_origin(&self, value: &str, slice_from: usize, depth: usize) -> Option<usize> {
        if let Some(index) = self.parameters.iter().position(|parameter| *parameter == value) {
            return Some(index);
        }
        let definition = self.definition(value)?;
        let next = depth.checked_sub(1)?;
        match definition.split_whitespace().next()? {
            "getelementptr" => self.pointer_origin(self.element_base(definition)?, slice_from, next),
            "extractvalue" | "bitcast" | "addrspacecast" | "freeze" => {
                self.pointer_origin(self.operands(definition).first()?, slice_from, next)
            }
            "load" => {
                let address = *self.operands(definition).last()?;
                if self.is_stack_slot(self.address_base(address)) {
                    let origins: BTreeSet<Option<usize>> = self
                        .stored_into(self.address_base(address), true)
                        .into_iter()
                        .map(|stored| self.pointer_origin(stored, slice_from, next))
                        .collect();
                    return match origins.into_iter().collect::<Vec<_>>()[..] {
                        [Some(origin)] => Some(origin),
                        _ => None,
                    };
                }
                let header = self.address_resolved(address);
                self.parameters.iter().position(|parameter| *parameter == header).filter(|index| *index >= slice_from)
            }
            _ => None,
        }
    }

    /// Every value `value` is computed from in the function, itself included, through the instructions defining them
    /// and the values stored into a stack slot among them.
    fn sources<'value>(&self, value: &'value str) -> BTreeSet<&'value str>
    where
        'text: 'value,
    {
        let (mut values, mut pending) = (BTreeSet::new(), vec![value]);
        while let Some(value) = pending.pop() {
            if values.len() > DERIVATION_DEPTH_MAX || !values.insert(value) {
                continue;
            }
            if self.is_stack_slot(value) {
                pending.extend(self.stored_into(value, false));
            }
            if let Some(definition) = self.definition(value) {
                pending.extend(self.operands(definition));
            }
        }
        values
    }

    /// The direct calls of the function, each with its line.
    fn calls(&self) -> impl Iterator<Item = (Call, &'text str)> + '_ {
        self.lines().filter_map(|line| call_parse(line).filter(|call| call.direct).map(|call| (call, line)))
    }

    /// Whether `value` is derived from a call `callee_matched` accepts: its result, or a stack slot among its sources
    /// that such a call is passed, as a result returned through memory is.
    fn derives_from_call(&self, value: &str, callee_matched: impl Fn(&str) -> bool) -> bool {
        let sources = self.sources(value);
        sources.iter().any(|source| {
            let returned = self
                .definition(source)
                .and_then(call_parse)
                .is_some_and(|call| call.direct && callee_matched(&call.callee));
            let filled = self.is_stack_slot(source)
                && self
                    .calls()
                    .any(|(call, line)| callee_matched(&call.callee) && self.operands(line).contains(source));
            returned || filled
        })
    }

    /// Whether `value` is derived from what a C function returned: a callee that is no nya function, which are all
    /// dotted, and no intrinsic.
    fn derives_from_c_call(&self, value: &str) -> bool {
        self.derives_from_call(value, |callee| !callee.contains('.'))
    }

    /// The addresses of the loads the function freezes the value of.
    fn frozen_load_addresses(&self) -> Vec<&'text str> {
        self.lines()
            .filter(|line| instruction(line).starts_with("freeze "))
            .filter_map(|line| self.definition(self.operands(instruction(line)).first()?))
            .filter(|definition| definition.starts_with("load "))
            .filter_map(|definition| self.operands(definition).last().copied())
            .collect()
    }

    /// Every value `value` is computed from, itself included, with the instructions defining them, stack slots not
    /// followed.
    fn derivation(&self, value: &'text str) -> (BTreeSet<&'text str>, Vec<&'text str>) {
        let (mut values, mut definitions, mut pending) = (BTreeSet::new(), Vec::new(), vec![value]);
        while let Some(value) = pending.pop() {
            if !values.insert(value) || values.len() > DERIVATION_DEPTH_MAX {
                continue;
            }
            if let Some(definition) = self.definition(value) {
                definitions.push(definition);
                pending.extend(self.operands(definition));
            }
        }
        (values, definitions)
    }

    fn block(&self, label: &str) -> Option<&[&'text str]> {
        self.blocks.iter().find(|(name, _)| *name == label).map(|(_, block)| block.as_slice())
    }

    /// Whether the block `label` calls a trap, a call R-121 marks `nomerge`, directly or through its attribute group.
    fn is_trap_block(&self, label: &str, groups: &BTreeMap<&str, &str>) -> bool {
        self.block(label).is_some_and(|block| {
            block.iter().any(|line| {
                instruction(line).contains("call ")
                    && line_tokens(line).any(|token| {
                        token == "nomerge"
                            || groups.get(token).is_some_and(|group| line_tokens(group).any(|word| word == "nomerge"))
                    })
            })
        })
    }

    /// The condition a block's last line branches on to a trap block, with the other successor's label.
    fn check_branch(&self, block: &[&'text str], groups: &BTreeMap<&str, &str>) -> Option<(&'text str, &'text str)> {
        let tokens: Vec<&str> = line_tokens(block.last()?).collect();
        let ["br", "i1", condition, "label", first, "label", second, ..] = tokens[..] else { return None };
        let (first, second) = (first.strip_prefix('%')?, second.strip_prefix('%')?);
        if self.is_trap_block(first, groups) {
            Some((condition, second))
        } else if self.is_trap_block(second, groups) {
            Some((condition, first))
        } else {
            None
        }
    }

    /// The blocks whose last line branches to the block `label`.
    fn predecessors(&self, label: &str) -> Vec<usize> {
        let target = format!("%{label}");
        (0..self.blocks.len())
            .filter(|index| {
                let block = &self.blocks[*index].1;
                block.last().is_some_and(|last| line_tokens(last).any(|token| token == target))
            })
            .collect()
    }

    /// Whether a nya check of the fact `flag` states precedes the instruction at `line_index` of block `block_index`
    /// in the same block, R-348: a condition branched on to a trap, computed from every operand the flag speaks of,
    /// the base of an element address aside, through an overflow intrinsic of the flag's signedness for `nsw` and
    /// `nuw` arithmetic and through a comparison for any other. The condition is computed before the instruction in
    /// its block and branched on at the block's end, or branched on at the end of the block's one predecessor, or of
    /// that one's while each block has one.
    fn flag_checked(&self, groups: &BTreeMap<&str, &str>, block_index: usize, line_index: usize, flag: &str) -> bool {
        let (label, block) = &self.blocks[block_index];
        let flagged = instruction(block[line_index]);
        let opcode = flagged.split_whitespace().next().unwrap_or_default();
        let mut operands = self.operands(flagged);
        if let Some(base) = self.element_base(flagged) {
            operands.retain(|operand| *operand != base);
        }
        if operands.is_empty() {
            return false;
        }
        let fact_checked = |condition: &'text str| {
            let (values, definitions) = self.derivation(condition);
            let covered = operands.iter().all(|operand| values.contains(operand));
            let checks_the_fact = match (opcode, flag) {
                ("add" | "sub" | "mul", "nsw" | "nuw") => {
                    let signedness = if flag == "nsw" { "s" } else { "u" };
                    let intrinsic = format!("@llvm.{signedness}{opcode}.with.overflow");
                    definitions.iter().any(|definition| definition.contains(&intrinsic))
                }
                _ => definitions.iter().any(|definition| definition.starts_with("icmp ")),
            };
            covered && checks_the_fact
        };
        if let Some((condition, _)) = self.check_branch(block, groups) {
            let defined_before = block[..line_index]
                .iter()
                .any(|line| line.strip_prefix(condition).is_some_and(|rest| rest.starts_with(" = ")));
            if defined_before && fact_checked(condition) {
                return true;
            }
        }
        let mut current: &str = label;
        let mut visited = BTreeSet::new();
        while visited.insert(current) {
            let predecessors = self.predecessors(current);
            let [predecessor] = predecessors[..] else { break };
            let (predecessor_label, predecessor_block) = &self.blocks[predecessor];
            if let Some((condition, successor)) = self.check_branch(predecessor_block, groups)
                && successor == current
                && fact_checked(condition)
            {
                return true;
            }
            current = predecessor_label;
        }
        false
    }
}

/// Every function a module defines, as `functions_parse` reads them.
fn module_functions(module: &DumpedModule) -> Vec<Function> {
    functions_parse(&module.text)
}

/// What in `module` adds undefinedness R-348 forbids, with its line: a token `undefinedness_token` names, also inside
/// an attribute group a scanned line names; a metadata kind outside `METADATA_KINDS_ALLOWED`; a flag of
/// `CHECKED_FLAGS` with no nya check of its fact before it; or `!nonnull` on a load from C memory.
fn undefinedness_found(module: &DumpedModule) -> Option<String> {
    let groups = attribute_groups(&module.text);
    for line in scanned_lines(&module.text) {
        for token in line_tokens(line) {
            if let Some(item) = undefinedness_token(token) {
                return Some(format!("`{}`: {line}", item.trim()));
            }
            let in_group = groups.get(token).and_then(|group| line_tokens(group).find_map(undefinedness_token));
            if let Some(item) = in_group {
                return Some(format!("`{}` in attribute group {token}: {line}", item.trim()));
            }
            if is_metadata_kind(token) && !METADATA_KINDS_ALLOWED.contains(&token) {
                return Some(format!("metadata `{token}`: {line}"));
            }
        }
    }
    let parsed = module_functions(module);
    for function in parsed.iter().map(FunctionText::of) {
        for (block_index, (_, block)) in function.blocks.iter().enumerate() {
            for (line_index, line) in block.iter().enumerate() {
                let body = instruction(line);
                for flag in line_tokens(body).filter(|token| CHECKED_FLAGS.contains(token)) {
                    if !function.flag_checked(&groups, block_index, line_index, flag) {
                        return Some(format!("`{flag}` with no nya check of its fact before it: {line}"));
                    }
                }
                let nonnull_load = body.starts_with("load ") && line_tokens(line).any(|token| token == "!nonnull");
                if nonnull_load
                    && function.operands(body).last().is_some_and(|pointer| function.derives_from_c_call(pointer))
                {
                    return Some(format!("`!nonnull` on a load from C memory: {line}"));
                }
            }
        }
    }
    None
}

/// Every place the debug IR of `module` breaks R-294's shape, R-315's context rule or R-348's undefinedness rule.
pub fn debug_rules_broken(module: Module) -> Vec<String> {
    let object = generate_one(module).expect("the module generates");
    let text = object.text.expect("the text was asked for");
    let mut broken = shape_violations(&text);
    broken.extend(context_violations(&text, &[]));
    broken.extend(undefinedness_found(&DumpedModule { file: object.name, level: None, text }));
    broken
}

/// The first token of `forbidden` that `module` carries, with its line.
fn forbidden_token<'text>(module: &'text DumpedModule, forbidden: &[&str]) -> Option<(String, &'text str)> {
    scanned_lines(&module.text).find_map(|line| {
        line_tokens(line).find_map(|token| token_matched(token, forbidden)).map(|item| (item.to_owned(), line))
    })
}

/// The function `name` in the one module of `modules` defining it, with that module.
fn function_in<'modules>(modules: &'modules [DumpedModule], name: &str) -> (&'modules DumpedModule, Function) {
    let mut found = modules.iter().flat_map(|module| {
        module_functions(module)
            .into_iter()
            .filter(|function| symbol_name(&function.name) == name)
            .map(move |function| (module, function))
    });
    let first = found.next().unwrap_or_else(|| panic!("no module defines `{name}`"));
    assert!(found.next().is_none(), "two modules define `{name}`");
    first
}

/// Fails naming the module and line if `module` adds undefinedness R-348 forbids.
fn undefinedness_refused(module: &DumpedModule, case: &str) {
    if let Some(found) = undefinedness_found(module) {
        panic!("{case}: the module of `{}` carries {found}", module.file);
    }
}

/// A program holding each construct R-348 names: loads of a `b8`, an enum and a `u32` field from C memory, a
/// `@c_import` returning a pointer, the same loads through `meta.cast`, `meta.element`, checked `+` and `/`, and field
/// addresses through a `*mut`.
const CONSTRUCTS_PROGRAM: &str = "scope main;

const io := scope \"std/io\";

const Color := enum u8 {
    red;
    green;
    blue;
};

@c_layout
const Record := struct {
    ready: b8;
    color: Color;
    count: u32;
};

@c_import(.{ library = \"c\", symbol = \"calloc\" })
const records_zeroed: fn(count: u64, size: u64) -> ?*mut Record;

const Point := struct {
    x: u32;
    y: u32;
};

const point_shift := fn(point: *mut Point, step: u32) {
    point.x = point.x + step;
    point.y = point.y / step;
};

const record_weight := fn(record: *Record) -> u32 {
    let mut weight: u32 = record.count;
    if record.ready {
        weight += 1;
    }
    switch record.color {
        case .red: { weight += 2; };
        case .green: { weight += 3; };
        case .blue: { weight += 4; };
    }
    return weight;
};

const main := fn() {
    let .some(record) := records_zeroed(1, 8) else {
        return;
    };
    let mut total: u32 = record.count;
    if record.ready {
        total += 1;
    }
    switch record.color {
        case .red: { total += 2; };
        case .green: { total += 3; };
        case .blue: { total += 4; };
    }
    let local: Record = .{ ready = true, color = .green, count = 5 };
    if let .some(found) := meta.cast(Record, meta.any(&local)) {
        total += record_weight(found);
    }
    let values: u32[4] = .{ 1, 2, 3, 4 };
    let all := values[0..4];
    total += *meta.element(all.start, 2);
    let mut point: Point = .{ x = total, y = 12 };
    point_shift(&mut point, total / 3 + 1);
    io.println(f\"{point.x} {point.y}\");
};
";
const CONSTRUCTS_FUNCTION: &str = "main.main";
/// The C function `CONSTRUCTS_PROGRAM` takes its memory from.
const CONSTRUCTS_C_CALLEE: &str = "calloc";

#[test]
fn r348_modules_handed_to_llvm_carry_no_attribute_outside_the_illegal_list() {
    let facade = Platform::real().files.read(Path::new(FACADE_SOURCE)).expect("the facade's source reads");
    let facade = String::from_utf8(facade).expect("the facade's source is UTF-8");
    for call in FACADE_GEPS_FORBIDDEN {
        assert!(!facade.contains(call), "the facade calls inkwell's `{call}`, which emits `inbounds nuw`");
    }
    for path in example_paths() {
        let mut levels: Vec<u64> = Vec::new();
        for (command, mode_levels) in [("build", MODE_LEVELS), ("run", RUN_MODE_LEVELS)] {
            for (mode, level) in mode_levels {
                let case = format!("nya {command} {path} {mode}");
                for module in modules_handed_by(command, &path, mode) {
                    assert_eq!(module.level, Some(*level), "{case}: the level of `{}`'s module", module.file);
                    undefinedness_refused(&module, &case);
                    levels.push(*level);
                }
            }
        }
        levels.sort_unstable();
        levels.dedup();
        assert_eq!(levels, [0, 1, 2], "{path} is scanned at every optimization level");
    }
}

#[test]
fn r348_loads_from_c_and_casts_checked_arithmetic_and_addresses_add_no_undefinedness() {
    for (mode, level) in MODE_LEVELS {
        let case = format!("constructs {mode}");
        let modules = modules_of_project(&format!("constructs_{mode}"), CONSTRUCTS_PROGRAM, mode, Checks::On);
        for module in &modules {
            assert_eq!(module.level, Some(*level), "{case}: the level of `{}`'s module", module.file);
            undefinedness_refused(module, &case);
        }
        let (_, parsed) = function_in(&modules, CONSTRUCTS_FUNCTION);
        let function = FunctionText::of(&parsed);
        let lines: Vec<&str> = function.lines().collect();
        assert!(
            function.calls().any(|(call, _)| call.callee == CONSTRUCTS_C_CALLEE),
            "{case}: `main` calls C: {lines:?}"
        );
        let c_loads = lines
            .iter()
            .filter(|line| instruction(line).starts_with("load "))
            .filter(|line| {
                function.operands(instruction(line)).last().is_some_and(|pointer| function.derives_from_c_call(pointer))
            })
            .count();
        assert!(c_loads >= 3, "{case}: `main` loads `ready`, `color` and `count` from C memory: {lines:?}");
        assert!(
            lines.iter().any(|line| instruction(line).starts_with("getelementptr ")),
            "{case}: `main` computes field and element addresses: {lines:?}"
        );
        let all_lines: Vec<String> = modules
            .iter()
            .flat_map(module_functions)
            .flat_map(|function| function.body.into_iter().map(|line| line.trim().to_owned()))
            .collect();
        assert!(all_lines.iter().any(|line| line.contains("@llvm.uadd.with.overflow")), "{case}: `+` is checked");
        assert!(all_lines.iter().any(|line| instruction(line).starts_with("udiv ")), "{case}: `/` divides");
    }
}

/// `first` is copied onto `second`, onto itself through a pointer and into `copied`; each block sums to 36.
const COPY_PROGRAM: &str = "scope main;

const io := scope \"std/io\";

const Block := struct {
    words: u64[8];
};

const block_sum := fn(summed: *Block) -> u64 {
    let mut sum: u64 = 0;
    for word in summed.words[0..8] {
        sum += *word;
    }
    return sum;
};

const main := fn() {
    let mut first: Block = .{ words = .{ 1, 2, 3, 4, 5, 6, 7, 8 } };
    let mut second: Block = .{};
    second = first;
    let place := &mut first;
    *place = first;
    let copied: Block = second;
    io.println(f\"{block_sum(&first)} {block_sum(&second)} {block_sum(&copied)}\");
};
";
const COPY_OUTPUT: &str = "36 36 36\n";
const COPY_FUNCTION: &str = "main.main";
const MEMCPY: &str = "llvm.memcpy";
/// The copies between two of `main`'s locals, `second = first` and `copied = second`.
const COPIES_BETWEEN_LOCALS_MIN: usize = 2;

#[test]
fn r348_a_copy_overlaps_only_as_the_exact_self_copy() {
    for mode in ["debug", "release"] {
        let ran = project_run(&format!("copies_run_{mode}"), COPY_PROGRAM, mode, Checks::On);
        assert_eq!((ran.exit_code, ran.stdout.as_str(), ran.stderr.as_str()), (0, COPY_OUTPUT, ""), "{mode}");
    }
    for (mode, _) in MODE_LEVELS {
        let modules = modules_of_project(&format!("copies_{mode}"), COPY_PROGRAM, mode, Checks::On);
        let (_, parsed) = function_in(&modules, COPY_FUNCTION);
        let function = FunctionText::of(&parsed);
        let (mut self_copies, mut copies_between_locals) = (0, 0);
        for (call, line) in function.calls().filter(|(call, _)| call.callee.starts_with(MEMCPY)) {
            let place = |index: usize| -> &str {
                call.arguments
                    .get(index)
                    .and_then(|argument| argument.split_whitespace().last())
                    .unwrap_or_else(|| panic!("{mode}: a memcpy names two places: {line}"))
            };
            let (destination, source) = (place(0), place(1));
            if function.is_self_copy(destination, source) {
                self_copies += 1;
                continue;
            }
            assert!(
                function.is_distinct_copy(destination, source),
                "{mode}: `main` copies between places that may overlap: {line}"
            );
            let locals = function.address_base(function.address_resolved(destination));
            let from = function.address_base(function.address_resolved(source));
            if function.is_stack_slot(locals) && function.is_stack_slot(from) {
                copies_between_locals += 1;
            }
        }
        assert!(self_copies >= 1, "{mode}: `*place = first` is inspected as the exact self-copy");
        assert!(
            copies_between_locals >= COPIES_BETWEEN_LOCALS_MIN,
            "{mode}: `second = first` and `copied = second` are inspected as copies between locals, \
             {copies_between_locals} found"
        );
    }
}

/// Scopes of `std/` that import others whole, with files that wait for later phases, and a program that names little of
/// them, its shader entries among what it declares.
const STD_BY_NAME_PROGRAM: &str = "scope main;

const io := scope \"std/io\";
const gpu := scope \"std/gpu\";
const math := scope \"std/math\";
const rect := scope \"std/rect\";

const Varying := struct {
    @gpu.position position: f32x4;
    color: f32x3;
};

@shader(.vertex)
const triangle_vertex := fn(@gpu.vertex_index index: u32) -> Varying {
    let x: f32 = if index == 0 { -0.5 } else { if index == 1 { 0.5 } else { 0.0 } };
    let y: f32 = if index == 2 { 0.5 } else { -0.5 };
    return Varying.{ position = .{ x, y, 0.0, 1.0 }, color = .{ 1.0, 0.0, 0.0 } };
};

@shader(.fragment)
const triangle_fragment := fn(input: Varying) -> @gpu.target(0) f32x4 {
    return .{ input.color.x, input.color.y, input.color.z, 1.0 };
};

const main := fn() {
    let area := rect.Rect.{ width = 2.0 };
    if area.is_empty() { io.println(\"empty\"); }
    let turn: f64 = math.tau;
    if turn > 6.28 { io.println(\"turn\"); }
};
";

#[test]
fn a_program_that_names_little_of_the_std_it_imports_runs() {
    for mode in ["debug", "release"] {
        let executable = program_build(&format!("std_by_name_{mode}"), STD_BY_NAME_PROGRAM.as_bytes(), mode);
        let output = executable_run(&executable, None);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert_eq!((stdout.as_str(), output.code), ("empty\nturn\n", Some(0)), "-mode {mode}");
    }
}

// ---------------------------------------------------------------------------------- argument overlap, R-087

const OVERLAP_PROGRAM_HEAD: &str = "scope main;\n\nconst io := scope \"std/io\";\n\n";

/// A program whose `main` makes one call `call` after the locals `locals`, then prints `returned`; the call is on
/// line `OVERLAP_CALL_LINE`, the declarations `declarations` above `main` taking `OVERLAP_DECLARATION_LINES` lines.
/// `call` may hold statements after the call, on lines of their own.
fn overlap_program(declarations: &str, locals: &str, call: &str) -> String {
    assert_eq!(declarations.lines().count(), OVERLAP_DECLARATION_LINES, "{declarations}");
    assert_eq!(locals.lines().count(), OVERLAP_LOCAL_LINES, "{locals}");
    format!(
        "{OVERLAP_PROGRAM_HEAD}{declarations}\nconst main := fn() {{\n{locals}    {call}\n    \
         io.println(\"returned\");\n}};\n"
    )
}

const OVERLAP_DECLARATION_LINES: usize = 5;
const OVERLAP_LOCAL_LINES: usize = 2;
/// Head 4 lines, declarations, a blank, the `main` line, the locals, then the call.
const OVERLAP_CALL_LINE: usize = 4 + OVERLAP_DECLARATION_LINES + 1 + 1 + OVERLAP_LOCAL_LINES + 1;

const TWO_WRITERS: &str =
    "const write_both := fn(left: *mut u32, right: *mut u32) {\n    *left = 1;\n    *right = 2;\n};\n\n";
const WRITER_AND_READER: &str =
    "const write_from := fn(target: *mut u32, source: *u32) {\n    *target = *source;\n    *target = 2;\n};\n\n";
const WRITER_AND_SLICE_READER: &str = "const sum_into := fn(target: *mut u32, source: Slice(*u32)) {
    *target = 0;
    for value in source { *target += *value; }
};

";
const TWO_READERS: &str = "const read_both := fn(left: *u32, right: *u32) {
    io.println(f\"{*left}\");
    io.println(f\"{*right}\");
};

";
const TWO_SLICES: &str = "const fill_both := fn(low: Slice(*mut u32), high: Slice(*mut u32)) {
    for value in low { *value = 1; }
    for value in high { *value = 2; }
};

";
const SLICE_AND_READER: &str = "const fill_from := fn(target: Slice(*mut u32), source: *u32) {
    let read := *source;
    for value in target { *value = read; }
};

";
const SLICE_AND_SLICE_READER: &str = "const copy_into := fn(target: Slice(*mut u32), source: Slice(*u32)) {
    for value in target { *value = 2; }
    for value in source { assert *value < 9; }
};

";
const HOLDER_AND_TARGET: &str = "const Holder := struct { target: *mut u32; };
const write_through := fn(holder: *mut Holder, other: *mut u32) {
    *holder.target = 1;
    *other = 2;
};
";
const READER_AND_TARGET: &str = "const Reader := struct { target: *u32; };
const read_through := fn(reader: *Reader, other: *mut u32) {
    *other = 2;
    io.println(f\"{*reader.target}\");
};
";

const ONE_VALUE: &str = "    let mut value: u32 = 7;\n    let mut spare: u32 = 0;\n";
const FOUR_VALUES: &str = "    let mut values: u32[4] = .{ 1, 2, 3, 4 };\n    let mut spare: u32 = 0;\n";
const HELD_VALUE: &str = "    let mut value: u32 = 7;\n    let mut holder: Holder = .{ target = &mut value };\n";
const READ_VALUE: &str = "    let mut value: u32 = 7;\n    let reader: Reader = .{ target = &value };\n";

/// Each call whose writable arguments overlap another argument's bytes: the case, its declarations, locals and call.
const OVERLAPPING_CALLS: &[(&str, &str, &str, &str)] = &[
    ("two_writers", TWO_WRITERS, ONE_VALUE, "write_both(&mut value, &mut value);"),
    ("writer_and_reader", WRITER_AND_READER, ONE_VALUE, "write_from(&mut value, &value);"),
    ("writer_inside_a_reading_slice", WRITER_AND_SLICE_READER, FOUR_VALUES, "sum_into(&mut values[1], values[0..2]);"),
    ("slices_sharing_one_element", TWO_SLICES, FOUR_VALUES, "fill_both(values[0..3], values[2..4]);"),
    ("slice_and_reader_inside", SLICE_AND_READER, FOUR_VALUES, "fill_from(values[0..2], &values[1]);"),
    (
        "slice_and_reading_slice_sharing_one_element",
        SLICE_AND_SLICE_READER,
        FOUR_VALUES,
        "copy_into(values[0..2], values[1..3]);",
    ),
];

/// Each call whose arguments share no byte: the case, its declarations, locals, call and expected output.
const DISJOINT_CALLS: &[(&str, &str, &str, &str, &str)] = &[
    ("two_readers", TWO_READERS, ONE_VALUE, "read_both(&value, &value);", "7\n7\nreturned\n"),
    ("two_writers_apart", TWO_WRITERS, ONE_VALUE, "write_both(&mut value, &mut spare);", "returned\n"),
    (
        "writer_after_a_reading_slice",
        WRITER_AND_SLICE_READER,
        FOUR_VALUES,
        "sum_into(&mut values[2], values[0..2]);",
        "returned\n",
    ),
    ("adjacent_slices", TWO_SLICES, FOUR_VALUES, "fill_both(values[0..2], values[2..4]);", "returned\n"),
    ("slice_and_reader_outside", SLICE_AND_READER, FOUR_VALUES, "fill_from(values[0..2], &values[2]);", "returned\n"),
    (
        "slice_and_adjacent_reading_slice",
        SLICE_AND_SLICE_READER,
        FOUR_VALUES,
        "copy_into(values[0..2], values[2..4]);",
        "returned\n",
    ),
    (
        "pointer_written_through_a_struct",
        HOLDER_AND_TARGET,
        HELD_VALUE,
        "write_through(&mut holder, &mut value);\n    io.println(f\"{value}\");",
        "2\nreturned\n",
    ),
    (
        "pointer_read_through_a_struct",
        READER_AND_TARGET,
        READ_VALUE,
        "read_through(&reader, &mut value);\n    io.println(f\"{value}\");",
        "2\n2\nreturned\n",
    ),
];

#[test]
fn r087_overlapping_writable_arguments_trap_alias_at_the_call() {
    for (name, declarations, locals, call) in OVERLAPPING_CALLS {
        let source = overlap_program(declarations, locals, call);
        for mode in ["debug", "release"] {
            let ran = project_run(&format!("overlap_{name}_{mode}"), &source, mode, Checks::On);
            assert_eq!(ran.exit_code, STATUS_TRAP, "{name} {mode}: {ran:?}");
            assert_eq!(ran.stdout, "", "{name} {mode}: the call never returns");
            let line = ran.stderr_first_line();
            assert!(line.starts_with("trap: alias at "), "{name} {mode}: {line}");
            assert!(line.contains(&format!("main.nl:{OVERLAP_CALL_LINE}:")), "{name} {mode}: {line}");
        }
    }
}

#[test]
fn r087_disjoint_byte_ranges_and_memory_reached_through_arguments_never_trap() {
    for (name, declarations, locals, call, expected) in DISJOINT_CALLS {
        let source = overlap_program(declarations, locals, call);
        for mode in ["debug", "release"] {
            let ran = project_run(&format!("disjoint_{name}_{mode}"), &source, mode, Checks::On);
            assert_eq!((ran.exit_code, ran.stdout.as_str(), ran.stderr.as_str()), (0, *expected, ""), "{name} {mode}");
        }
    }
}

/// `both` writes through two checked `*mut` arguments, through a `*mut Holder`'s own field read and through the start
/// of a checked `Slice(*mut T)`, reads a `*T` one, writes through the pointer the holder keeps, which is no argument's
/// own, and calls `bump`, which may alias anything; the slice comes last, whatever LLVM parameters it lowers to.
const ALIAS_SCOPES_PROGRAM: &str = "scope main;

const io := scope \"std/io\";

const Holder := struct {
    target: *mut u32;
};

const bump := fn(target: *mut u32) {
    *target += 1;
};

const both := fn(left: *mut u32, right: *mut u32, source: *u32, holder: *mut Holder, items: Slice(*mut u32)) {
    *left = *source;
    *right = *source;
    *holder.target = *source;
    *meta.element(items.start, 1) = *source;
    bump(left);
};

const main := fn() {
    let mut first: u32 = 0;
    let mut second: u32 = 0;
    let mut third: u32 = 0;
    let mut holder: Holder = .{ target = &mut third };
    let mut values: u32[4] = .{ 1, 2, 3, 4 };
    let source: u32 = 7;
    both(&mut first, &mut second, &source, &mut holder, values[0..2]);
    io.println(f\"{first} {second} {third} {values[1]}\");
};
";
const ALIAS_SCOPES_FUNCTION: &str = "main.both";

/// What `both`'s LLVM parameters are, by position: the context, then `left`, `right`, `source` and `holder`, then the
/// slice.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Argument {
    Left,
    Right,
    Source,
    Holder,
    Items,
}

/// The first LLVM parameter of `both`'s slice.
const ITEMS_PARAMETER: usize = 5;
const HOLDER_PARAMETER: usize = 4;

fn argument_at(parameter: usize) -> Option<Argument> {
    match parameter {
        0 => None,
        1 => Some(Argument::Left),
        2 => Some(Argument::Right),
        3 => Some(Argument::Source),
        HOLDER_PARAMETER => Some(Argument::Holder),
        _ => Some(Argument::Items),
    }
}

/// A module's metadata nodes, each id to its operands, `distinct` dropped.
fn metadata_nodes(module: &DumpedModule) -> BTreeMap<&str, Vec<&str>> {
    let mut nodes = BTreeMap::new();
    for line in module.text.lines() {
        let Some((id, body)) = line.split_once(" = ") else { continue };
        if !id.starts_with('!') || id.contains(' ') {
            continue;
        }
        let body = body.trim_start_matches("distinct ").trim();
        let Some(inner) = body.strip_prefix("!{").and_then(|rest| rest.strip_suffix('}')) else { continue };
        nodes.insert(id, inner.split(", ").collect());
    }
    nodes
}

/// The node an instruction attaches under `kind`, `!alias.scope` or `!noalias`.
fn attached<'line>(line: &'line str, kind: &str) -> Option<&'line str> {
    let tokens: Vec<&str> = line_tokens(line).collect();
    tokens.windows(2).find(|pair| pair[0] == kind).map(|pair| pair[1])
}

/// Whether a line loads or stores a `u32`, the one element type `both` reads and writes.
fn is_element_access(line: &str) -> bool {
    let body = instruction(line);
    body.starts_with("load i32,") || body.starts_with("store i32 ")
}

/// The pointer a load or store accesses, its last operand.
fn accessed<'line>(function: &FunctionText<'_>, line: &'line str) -> Option<&'line str> {
    function.operands(instruction(line)).last().copied()
}

/// Whether `pointer` was loaded from the memory the parameter `parameter` points at, as `holder.target` is.
fn loaded_through(function: &FunctionText<'_>, pointer: &str, parameter: usize) -> bool {
    let Some(address) = function.definition(pointer).filter(|definition| definition.starts_with("load ")) else {
        return false;
    };
    let Some(address) = function.operands(address).last().copied() else { return false };
    let base = function.address_resolved(function.address_base(address));
    function.parameters.get(parameter) == Some(&base)
}

#[test]
fn r087_checked_mut_arguments_get_one_scope_each_in_one_domain_and_calls_none() {
    let cases = [
        ("debug", Checks::On, true),
        ("dev", Checks::On, true),
        ("release", Checks::On, true),
        ("debug", Checks::OffForExecutable, true),
        ("debug", Checks::OffForModule, true),
        ("release", Checks::OffForExecutable, false),
        ("release", Checks::OffForModule, false),
    ];
    for (mode, checks, scoped) in cases {
        let case = format!("{mode}, checks {checks:?}");
        let modules =
            modules_of_project(&format!("alias_scopes_{mode}_{checks:?}"), ALIAS_SCOPES_PROGRAM, mode, checks);
        let (module, parsed) = function_in(&modules, ALIAS_SCOPES_FUNCTION);
        let function = FunctionText::of(&parsed);
        let scope_free = |line: &str| attached(line, "!alias.scope").is_none() && attached(line, "!noalias").is_none();
        for line in function.lines().filter(|line| line.contains("call ")) {
            assert!(scope_free(line), "{case}: a call carries no scope: {line}");
        }
        let held: Vec<&str> = function
            .lines()
            .filter(|line| is_element_access(line))
            .filter(|line| {
                accessed(&function, line).is_some_and(|pointer| loaded_through(&function, pointer, HOLDER_PARAMETER))
            })
            .collect();
        assert!(!held.is_empty(), "{case}: `both` writes through `holder.target`");
        for line in &held {
            assert!(scope_free(line), "{case}: memory reached through an argument carries no scope: {line}");
        }
        if !scoped {
            for line in function.lines() {
                assert!(scope_free(line), "{case}: no check is compiled in, so no scope is stated: {line}");
            }
            continue;
        }
        let nodes = metadata_nodes(module);
        let list = |id: &str| -> Vec<&str> {
            let mut operands = nodes.get(id).unwrap_or_else(|| panic!("{case}: no node {id}")).clone();
            operands.sort_unstable();
            operands
        };
        let mut scopes: BTreeMap<Argument, (Vec<&str>, Vec<&str>)> = BTreeMap::new();
        for line in function.lines() {
            let Some(pointer) = accessed(&function, line) else { continue };
            let Some(argument) =
                function.pointer_origin(pointer, ITEMS_PARAMETER, DERIVATION_DEPTH_MAX).and_then(argument_at)
            else {
                continue;
            };
            let holder_field = argument == Argument::Holder && instruction(line).starts_with("load ptr,");
            if !(is_element_access(line) || holder_field) {
                continue;
            }
            if argument == Argument::Source {
                assert!(attached(line, "!alias.scope").is_none(), "{case}: a `*T` argument gets no scope: {line}");
                continue;
            }
            let scope = attached(line, "!alias.scope").unwrap_or_else(|| panic!("{case}: no scope: {line}"));
            let others = attached(line, "!noalias").unwrap_or_else(|| panic!("{case}: no noalias: {line}"));
            let pair = (list(scope), list(others));
            let first = scopes.entry(argument).or_insert_with(|| pair.clone());
            assert_eq!(*first, pair, "{case}: every access through `{argument:?}` carries one scope: {line}");
        }
        let writable = [Argument::Left, Argument::Right, Argument::Holder, Argument::Items];
        for argument in writable {
            let (scope, _) = scopes.get(&argument).unwrap_or_else(|| panic!("{case}: no access through {argument:?}"));
            assert_eq!(scope.len(), 1, "{case}: an access through {argument:?} carries its argument's one scope");
        }
        let scope_of = |argument: Argument| scopes[&argument].0[0];
        let distinct: BTreeSet<&str> = writable.iter().map(|argument| scope_of(*argument)).collect();
        assert_eq!(distinct.len(), writable.len(), "{case}: a scope per `*mut T` and `Slice(*mut T)` argument");
        for argument in writable {
            let mut expected: Vec<&str> =
                writable.iter().filter(|other| **other != argument).map(|other| scope_of(*other)).collect();
            expected.sort_unstable();
            assert_eq!(scopes[&argument].1, expected, "{case}: {argument:?}'s accesses name the others' scopes");
        }
        let domain = |scope: &str| -> String {
            let node = nodes.get(scope).unwrap_or_else(|| panic!("{case}: no node {scope}"));
            node.get(1).map(|domain| (*domain).to_owned()).unwrap_or_else(|| panic!("{case}: {scope} names no domain"))
        };
        let domains: BTreeSet<String> = writable.iter().map(|argument| domain(scope_of(*argument))).collect();
        assert_eq!(domains.len(), 1, "{case}: one alias domain per function: {domains:?}");
    }
}

#[test]
fn r087_no_module_puts_an_unaliased_pointer_attribute_on_a_nya_function() {
    let mut paths = example_paths();
    let platform = Platform::real();
    for checks in [Checks::On, Checks::OffForExecutable, Checks::OffForModule] {
        paths.push(checks_project_write(
            &platform,
            &format!("alias_attributes_{checks:?}"),
            ALIAS_SCOPES_PROGRAM,
            checks,
        ));
    }
    for path in &paths {
        for (mode, _) in MODE_LEVELS {
            for module in modules_handed(path, mode) {
                if let Some((token, line)) = forbidden_token(&module, UNALIASED_ATTRIBUTES) {
                    panic!("{path} {mode}: the module of `{}` carries `{token}`: {line}", module.file);
                }
            }
        }
    }
}

// ------------------------------------------------------------------------------- checks = .off, R-121

/// One trap kind's case: the kind, whether `checks = .off` removes it, declarations above `failing` and its body,
/// which traps on `count` = 5.
const TRAP_CASES: &[(&str, bool, &str, &str)] = &[
    ("assert", true, "", "    assert count < 3;\n"),
    ("predicate", true, "const bounded := fn(count: u32)\nrequires count < 3\n{\n};\n\n", "    bounded(count);\n"),
    (
        "alias",
        true,
        "const write_both := fn(left: *mut u32, right: *mut u32) {\n    *left = 1;\n    *right = 2;\n};\n\n",
        "    let mut value: u32 = count;\n    write_both(&mut value, &mut value);\n",
    ),
    (
        "limit",
        true,
        "const deep := fn(remaining: u32)
limit depth 1
{
    if remaining > 0 {
        deep(remaining - 1);
    }
};

",
        "    deep(count);\n",
    ),
    ("uninitialized", true, UNWRITTEN_DECLARATIONS, UNWRITTEN_BODY),
    ("predicate", false, "const Small := distinct u32 requires value < 3;\n\n", "    let small := Small.(count);\n"),
    ("tag", false, "@niche(0)\nconst Slot := distinct u32;\n\n", "    let slot := Slot.(count - 5);\n"),
    (
        "bounds",
        false,
        "",
        "    let values: u32[3] = .{ 1, 2, 3 };\n    let value := values[count];\n    io.println(f\"{value}\");\n",
    ),
    ("overflow", false, "", "    let product := count * 1000000000;\n    io.println(f\"{product}\");\n"),
    ("shift", false, "", "    let shifted := count << (count * 8);\n    io.println(f\"{shifted}\");\n"),
    ("division", false, "", "    let quotient := 10 / (count - 5);\n    io.println(f\"{quotient}\");\n"),
];

/// `unwritten` reads a slot `push_uninitialized` gave, R-328, before anything wrote it: `meta.storage`, R-277.
const UNWRITTEN_DECLARATIONS: &str = "const arena := scope \"std/arena\";

const unwritten := fn(count: u32) -> Result(u32, arena.OutOfMemory) {
    let mut memory := arena.Arena.create(.{ capacity_bytes = 4096 })!;
    defer memory.destroy();
    let slots := memory.push_uninitialized(u32, 4)!;
    return slots[count - 2];
};

";
/// Compares the read with a value, so the output does not hang on the fixed value a frozen read yields.
const UNWRITTEN_BODY: &str = "    if unwritten(count).or(0) == 4000000000 {\n        io.println(\"read\");\n    }\n";
const UNWRITTEN_FUNCTION: &str = "main.unwritten";
/// The arena function whose slots `unwritten` reads.
const UNINITIALIZED_PUSH: &str = "push_uninitialized";

fn trap_program(declarations: &str, body: &str) -> String {
    format!(
        "scope main;\n\nconst io := scope \"std/io\";\n\n{declarations}const failing := fn(count: u32) {{\n{body}}};\n\
         \nconst main := fn() {{\n    failing(5);\n    io.println(\"passed\");\n}};\n"
    )
}

#[test]
fn r121_checks_off_removes_only_its_listed_kinds_and_only_outside_debug() {
    let runs = [
        ("release", Checks::On),
        ("debug", Checks::OffForExecutable),
        ("debug", Checks::OffForModule),
        ("dev", Checks::OffForExecutable),
        ("dev", Checks::OffForModule),
        ("release", Checks::OffForExecutable),
        ("release", Checks::OffForModule),
    ];
    for (index, (kind, removable, declarations, body)) in TRAP_CASES.iter().enumerate() {
        let source = trap_program(declarations, body);
        for (mode, checks) in runs {
            let removed = *removable && checks.is_off() && mode != "debug";
            let name = format!("trap_{index}_{kind}_{mode}_{checks:?}");
            let ran = project_run(&name, &source, mode, checks);
            if removed {
                assert_eq!((ran.exit_code, ran.stdout.as_str(), ran.stderr.as_str()), (0, "passed\n", ""), "{name}");
            } else {
                assert_eq!(ran.exit_code, STATUS_TRAP, "{name}: {ran:?}");
                assert_eq!(ran.stdout, "", "{name}: the trap ends the run before `passed`");
                let line = ran.stderr_first_line();
                assert!(line.starts_with(&format!("trap: {kind} at ")), "{name}: {line}");
                assert!(line.contains("main.nl:"), "{name}: the trap names its site: {line}");
            }
        }
    }
}

/// A program meeting every check it holds: an `assert`, clauses, a distinct type's predicate, checked indexes,
/// arithmetic and calls with disjoint writable arguments.
const PASSING_PROGRAM: &str = "scope main;

const io := scope \"std/io\";

const Small := distinct u32 requires value < 100;

const scaled := fn(value: u32, factor: u32) -> u32
requires factor > 0 and factor < 10
{
    assert value < 1000;
    return value * factor;
};

const both := fn(left: *mut u32, right: *mut u32, source: *u32) {
    *left = *source + 1;
    *right = *source + 2;
};

const halves := fn(low: Slice(*mut u32), high: Slice(*mut u32)) {
    for value in low {
        *value += 10;
    }
    for value in high {
        *value += 20;
    }
};

const main := fn() {
    let mut values: u32[4] = .{ 1, 2, 3, 4 };
    halves(values[0..2], values[2..4]);
    let mut first: u32 = 0;
    let mut second: u32 = 0;
    let source: u32 = values[3];
    both(&mut first, &mut second, &source);
    let small := Small.(values[0]);
    io.println(f\"{values[0]} {values[1]} {values[2]} {values[3]}\");
    io.println(f\"{first} {second}\");
    io.println(f\"{scaled(values[1], 3)}\");
};
";
const PASSING_OUTPUT: &str = "11 12 23 24\n25 26\n36\n";

#[test]
fn r121_checks_on_and_off_give_equal_output_on_inputs_that_pass_every_check() {
    let runs = [
        ("debug", Checks::On),
        ("release", Checks::On),
        ("dev", Checks::OffForExecutable),
        ("release", Checks::OffForExecutable),
        ("release", Checks::OffForModule),
        ("profile", Checks::OffForExecutable),
    ];
    for (mode, checks) in runs {
        let name = format!("passing_{mode}_{checks:?}");
        let ran = project_run(&name, PASSING_PROGRAM, mode, checks);
        assert_eq!((ran.exit_code, ran.stdout.as_str(), ran.stderr.as_str()), (0, PASSING_OUTPUT, ""), "{name}");
    }
}

/// `checked_only` holds only checks `checks = .off` removes, and no arithmetic, so with them gone its body is
/// straight-line code.
const REMOVABLE_ONLY_PROGRAM: &str = "scope main;

const io := scope \"std/io\";

const checked_only := fn(value: u32, bound: u32)
requires value < bound
{
    assert value != bound;
};

const main := fn() {
    checked_only(1, 2);
    io.println(\"passed\");
};
";
const REMOVABLE_ONLY_FUNCTION: &str = "main.checked_only";

fn has_branch(function: &FunctionText<'_>) -> bool {
    function.lines().any(|line| line.starts_with("br i1 "))
}

/// Whether the read of `slots` in `unwritten` loads through a `freeze`, R-277: in `unwritten` itself, at an address
/// derived from what `push_uninitialized` gave, or in the function `unwritten` hands `slots` to for the read, at an
/// address derived from that parameter.
fn storage_read_frozen(modules: &[DumpedModule]) -> bool {
    let (_, parsed) = function_in(modules, UNWRITTEN_FUNCTION);
    let unwritten = FunctionText::of(&parsed);
    let from_slots = |value: &str| unwritten.derives_from_call(value, |callee| callee.contains(UNINITIALIZED_PUSH));
    if unwritten.frozen_load_addresses().into_iter().any(from_slots) {
        return true;
    }
    let parsed_modules: Vec<Vec<Function>> = modules.iter().map(module_functions).collect();
    unwritten.calls().filter(|(call, _)| !call.callee.contains(UNINITIALIZED_PUSH)).any(|(call, _)| {
        let handed: Vec<usize> = call
            .arguments
            .iter()
            .enumerate()
            .filter(|(_, argument)| names_in(argument).last().is_some_and(|value| from_slots(value)))
            .map(|(index, _)| index)
            .collect();
        parsed_modules.iter().flatten().filter(|callee| callee.name == call.callee).any(|callee| {
            let callee = FunctionText::of(callee);
            callee.frozen_load_addresses().into_iter().any(|address| {
                let sources = callee.sources(address);
                handed.iter().any(|index| callee.parameters.get(*index).is_some_and(|value| sources.contains(value)))
            })
        })
    })
}

#[test]
fn r121_a_removed_check_is_gone_never_an_assumption() {
    for (mode, checks) in [
        ("release", Checks::On),
        ("dev", Checks::On),
        ("debug", Checks::OffForExecutable),
        ("debug", Checks::OffForModule),
    ] {
        let modules = modules_of_project(&format!("removable_{mode}_{checks:?}"), REMOVABLE_ONLY_PROGRAM, mode, checks);
        let (_, parsed) = function_in(&modules, REMOVABLE_ONLY_FUNCTION);
        assert!(has_branch(&FunctionText::of(&parsed)), "{mode}, checks {checks:?}: the checks are compiled in");
    }
    for mode in ["dev", "release", "profile"] {
        for checks in CHECKS_OFF {
            let case = format!("{mode}, checks {checks:?}");
            let modules =
                modules_of_project(&format!("removable_{mode}_{checks:?}"), REMOVABLE_ONLY_PROGRAM, mode, checks);
            for module in &modules {
                if let Some((_, line)) = forbidden_token(module, &["llvm.assume"]) {
                    panic!("{case}: the module of `{}` assumes: {line}", module.file);
                }
            }
            let (_, parsed) = function_in(&modules, REMOVABLE_ONLY_FUNCTION);
            let function = FunctionText::of(&parsed);
            let lines: Vec<&str> = function.lines().collect();
            assert!(!has_branch(&function), "{case}: the removed checks leave no branch: {lines:?}");
            assert!(
                !lines.iter().any(|line| line.starts_with("unreachable")),
                "{case}: no `unreachable` stands for a removed check: {lines:?}"
            );
            let source = trap_program(UNWRITTEN_DECLARATIONS, UNWRITTEN_BODY);
            let modules = modules_of_project(&format!("unwritten_{mode}_{checks:?}"), &source, mode, checks);
            assert!(storage_read_frozen(&modules), "{case}: the read of `slots` in `unwritten` freezes, R-277");
        }
    }
}

/// LLVM reports an undefined label of the assembler to its context alone and returns an object that calls nothing, so
/// what it reported fails the module.
#[test]
fn an_error_llvm_reports_while_it_emits_fails_the_module() {
    let module = exit_module("label", |builder, symbols| {
        let callee = symbols.add(SymbolKind::CFunction, b".LC0");
        let address = builder.address(callee);
        builder.call_c(address, Type::class(Class::S32), &[])
    });
    let result = module_generate(&Arc::new(module), &CodegenOptions::host());
    match result {
        Err(CodegenError::Native { module, error }) => {
            assert_eq!(module, "label");
            assert!(error.message.contains("Undefined temporary symbol .LC0"), "{error}");
        }
        other => panic!("a call of `.LC0` gave {other:?}"),
    }
}
