//! `crates/backend/src/c_import.rs`: `@c_import` calls into the platform's C library under the C calling convention.

use std::fmt::Write;
use std::path::Path;
use std::sync::Arc;

use backend::c_import::{CSignatureTable, CSignatureView, ModuleSignatures};
use backend::codegen_llvm::{CodegenError, CodegenOptions, modules_generate};
use backend::ir::{Class, Field, FunctionBuilder, Module, SymbolKind, Symbols, Type};
use fuzz::differential::{clang_link, object_build, process_run};
use harness::jobs::ThreadExecutor;
use harness::sim::{Platform, Random, Seed};
use nya_native::NativeError;
use nya_native::c_abi::Passing;

use crate::program_run;

const C_CALLS_SEED: Seed = Seed(0x6361_6c6c_735f_6331);
const C_CALL_COUNT: u64 = 64;
const S32_MAGNITUDE_MAX: u64 = (1 << 31) - 1;
const S64_MAGNITUDE_MAX: u64 = (1 << 63) - 1;
const ASCII_COUNT: u64 = 128;
const TEXT_LENGTH_MAX: u64 = 24;

/// One call of a scalar C function the seed picks, written as a nya `b8` expression comparing the C result with the
/// value computed here.
fn c_call_check(random: &mut Random) -> String {
    match random.below(4) {
        0 => {
            let magnitude = random.below(S32_MAGNITUDE_MAX + 1);
            let operand = if random.below(2) == 0 { format!("zero_s32 - {magnitude}") } else { magnitude.to_string() };
            format!("abs({operand}) == {magnitude}")
        }
        1 => {
            let magnitude = random.below(S64_MAGNITUDE_MAX + 1);
            let operand = if random.below(2) == 0 { format!("zero_s64 - {magnitude}") } else { magnitude.to_string() };
            format!("absolute_long({operand}) == {magnitude}")
        }
        2 => {
            let character = u8::try_from(random.below(ASCII_COUNT)).expect("an ASCII code fits a byte");
            format!("toupper({character}) == {}", character.to_ascii_uppercase())
        }
        _ => {
            let length = random.below(TEXT_LENGTH_MAX + 1);
            let text: String = (0..length)
                .map(|_| char::from(b'a' + u8::try_from(random.below(26)).expect("a letter index fits a byte")))
                .collect();
            format!("strlen(\"{text}\") == {length}")
        }
    }
}

#[test]
fn r057_c_import_symbol_names_another_and_scalar_calls_match_c() {
    let mut random = Random::from_seed(C_CALLS_SEED);
    let mut checks = String::new();
    for _ in 0..C_CALL_COUNT {
        writeln!(checks, "    flag_put({});", c_call_check(&mut random)).expect("a String takes the text");
    }
    let source = format!(
        "scope main;

@c_import(.{{ library = \"c\", symbol = \"labs\" }})
const absolute_long: fn(value: s64) -> s64;
@c_import(.{{ library = \"c\" }}) const abs: fn(value: s32) -> s32;
@c_import const toupper: fn(character: s32) -> s32;
@c_import(.{{ library = \"c\" }}) const strlen: fn(bytes: *u8) -> u64;

const flag_put := fn(passed: b8) {{
    switch passed {{
        case true {{ byte_put(49); }}
        case false {{ byte_put(48); }}
    }}
}};

const main := fn() {{
    let zero_s32: s32 = 0;
    let zero_s64: s64 = 0;
{checks}    byte_put(10);
}};
"
    );
    let (code, output) = program_run("r057_c_calls", &source);
    assert_eq!(code, 0, "the program builds and runs, seed {C_CALLS_SEED:?}: {output:?}");
    let expected = format!("{}\n", "1".repeat(C_CALL_COUNT as usize));
    assert_eq!(output, expected, "every C result equals the one computed here, seed {C_CALLS_SEED:?}");
}

/// Narrow scalars either side of zero reach clang-built C as they are, the last of twelve on the stack, and
/// each result comes back at its width and passes on into C, R-057, R-315.
#[test]
fn scalars_reach_clang_built_c_and_its_results_come_back() {
    let source = b"scope main;

@c_import const mixed: fn(a: s8, b: u8, c: s16, d: u16, e: s32, f: u32, g: s64, h: u64, i: s8, j: u8, k: s16, l: b8) -> s8;
@c_import const low: fn() -> s8;
@c_import const wide: fn() -> u16;
@c_import const flag: fn(value: s8) -> b8;
@c_import const show: fn(a: s8, b: u16, c: b8) -> void;

const main := fn() {
    let small := low();
    let returned := mixed(small, 255, 32767, 65535, 2147483647, 4294967295, 5, 6, small, 254, 7, small == low());
    show(returned, wide(), flag(small));
};
";
    let callee = b"#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
int8_t low(void) { return -128; }
uint16_t wide(void) { return 65535; }
bool flag(int8_t value) { return value < 0; }
int8_t mixed(int8_t a, uint8_t b, int16_t c, uint16_t d, int32_t e, uint32_t f, int64_t g, uint64_t h, int8_t i,
             uint8_t j, int16_t k, bool l) {
    printf(\"%d %d %d %d %d %u %lld %llu %d %d %d %d\\n\", a, b, c, d, e, f, (long long)g, (unsigned long long)h, i, j, k, l);
    return -3;
}
void show(int8_t a, uint16_t b, bool c) { printf(\"%d %d %d\\n\", a, b, c); }
";
    let platform = Platform::real();
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_import").join("scalars");
    let path = |name: &str| directory.join(name);
    platform.files.write(&path("main.nl"), source).expect("the source writes");
    platform.files.write(&path("callee.c"), callee).expect("the callee writes");
    object_build(&platform, &path("main.nl"), None, &path("main.o")).expect("the program builds to an object");
    clang_link(&platform, &[&path("callee.c"), &path("main.o")], &path("caller"), &directory)
        .expect("the objects link");
    let output = process_run(&platform, &path("caller"), &[], &directory).expect("the caller runs");
    let printed = output.succeeded(&path("caller")).expect("the caller exits 0");
    let expected = "-128 255 32767 65535 2147483647 4294967295 5 6 -128 254 7 1\n-3 65535 1\n";
    assert_eq!(String::from_utf8_lossy(&printed), expected);
}

/// A function calling a C function with the value at an address, of the type `argument` adds, `fixed` parameters of a
/// variadic one before it.
fn call_module(argument: impl FnOnce(&mut FunctionBuilder) -> Type, fixed: Option<u32>) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.call");
    let pointer = Type::class(Class::Pointer);
    let mut builder = FunctionBuilder::new(symbol, &[pointer], Type::VOID);
    let argument = argument(&mut builder);
    let address = builder.address(symbols.add(SymbolKind::CFunction, b"c_function"));
    let value = builder.load(argument, builder.parameter(0));
    match fixed {
        Some(fixed) => builder.call_c_variadic(address, Type::VOID, fixed, &[builder.parameter(0), value]),
        None => builder.call_c(address, Type::VOID, &[value]),
    };
    builder.return_value(None);
    Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

/// A function that C calls, which hands its one value of the type `exchanged` adds to a C function and returns what
/// that gives back.
fn exchange_module(exchanged: impl FnOnce(&mut FunctionBuilder) -> Type) -> Module {
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.exchange");
    let aggregate = Type::layout(0);
    let mut builder = FunctionBuilder::new(symbol, &[aggregate], aggregate);
    assert_eq!(exchanged(&mut builder), aggregate);
    builder.c_symbol_set(symbols.add(SymbolKind::CFunction, b"exchange"));
    let address = builder.address(symbols.add(SymbolKind::CFunction, b"c_function"));
    let returned = builder.call_c(address, aggregate, &[builder.parameter(0)]);
    builder.return_value(Some(returned));
    Module { name: "unit".to_owned(), symbols, functions: vec![builder.finish()], entry: None }
}

fn pair_add(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(16, 8, &[(0, Type::class(Class::U64)), (8, Type::class(Class::F64))])
}

fn vector_and_word_add(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(32, 16, &[(0, Type::vector(Class::F32, 4)), (16, Type::class(Class::U64))])
}

/// A record aligned so far that no C call takes it by value.
fn wide_add(builder: &mut FunctionBuilder) -> Type {
    builder.layout_add(32, 32, &[(0, Type::class(Class::U64))])
}

fn classify(module: &Module, triple: &str) -> Result<CSignatureTable, NativeError> {
    CSignatureTable::classify_module(ModuleSignatures::describe(module)?, triple)
}

fn refusal(module: &Module, triple: &str) -> String {
    match classify(module, triple) {
        Ok(_) => panic!("the call is refused on {triple}"),
        Err(error) => error.to_string(),
    }
}

/// What C cannot declare, and what clang or LLVM does not lower, is an error and never another call, R-303.
#[test]
fn a_c_call_no_c_declaration_matches_is_refused() {
    let linux = "x86_64-unknown-linux-gnu";
    let word = Type::class(Class::U64);
    let refused = |argument: &dyn Fn(&mut FunctionBuilder) -> Type| refusal(&call_module(argument, None), linux);
    let wide = refused(&|builder| builder.layout_add(32, 32, &[(0, word), (8, word)]));
    assert!(wide.contains("aligned over 16 bytes"), "{wide}");
    let bytes_alone = refused(&|builder| builder.layout_add(16, 8, &[]));
    assert!(bytes_alone.contains("another size"), "{bytes_alone}");
    let overlapping = refused(&|builder| builder.layout_add(8, 8, &[(0, word), (0, word)]));
    assert!(overlapping.contains("another size") || overlapping.contains("elsewhere"), "{overlapping}");
    let union = |builder: &mut FunctionBuilder| {
        let field = Field { offset: 0, field_type: word, align: 0 };
        builder.layout_add_c(8, 8, true, &[field, field])
    };
    assert!(classify(&call_module(union, None), linux).is_ok(), "the same bytes as a union");

    let half = |_: &mut FunctionBuilder| Type::class(Class::F16);
    let missing = refusal(&call_module(half, None), "wasm64-unknown-unknown");
    assert!(missing.contains("no C type"), "{missing}");
    let variadic = refusal(&call_module(half, Some(1)), "aarch64-pc-windows-gnu");
    assert!(variadic.contains("variadic"), "{variadic}");
    for (fixed, triple) in [(None, "aarch64-pc-windows-gnu"), (Some(1), "aarch64-unknown-linux-gnu")] {
        assert!(classify(&call_module(half, fixed), triple).is_ok(), "{fixed:?} on {triple}");
    }
}

/// Equal signatures of one module are one row of clang's tables, whichever layouts of which functions state them, and
/// a module without C asks clang nothing.
#[test]
fn equal_signatures_share_one_classification() {
    let pair = |builder: &mut FunctionBuilder| {
        builder.layout_add(4, 4, &[(0, Type::class(Class::U32))]);
        builder.layout_add(16, 8, &[(0, Type::class(Class::U64)), (8, Type::class(Class::F64))])
    };
    let mut module = call_module(pair, None);
    let mut second = module.functions[0].clone();
    second.symbol = module.symbols.add(SymbolKind::Function, b"unit.second");
    module.functions.push(second);
    let instruction = module.functions[0].instructions.iter().position(|found| found.opcode.name() == "call_c");
    let instruction = instruction.expect("the call") as u32;
    let table = classify(&module, "x86_64-unknown-linux-gnu").expect("a classification");
    let [first, second] = [0, 1].map(|function| table.call(function, instruction).expect("a signature"));
    assert!(std::ptr::eq(first.prototype, second.prototype));
    assert_eq!(first.prototype.parameters.len(), 2, "an integer and a float register");
    assert!(table.wrapper(0).is_none() && table.call(0, 0).is_none());

    module.functions.clear();
    assert!(classify(&module, "no target").is_ok(), "clang is not asked");
}

/// Asserts that two views state one classification: the prototype, the result's passing and each parameter's.
fn assert_same_passing(shared: &CSignatureView<'_>, alone: &CSignatureView<'_>) {
    assert_eq!(shared.prototype, alone.prototype);
    let assert_same = |left: Passing, right: Passing| {
        assert_eq!(left.kind, right.kind);
        assert_eq!(shared.parts(left), alone.parts(right));
    };
    assert_same(shared.result, alone.result);
    assert_eq!(shared.parameters.len(), alone.parameters.len());
    for (left, right) in shared.parameters.iter().zip(alone.parameters) {
        assert_same(*left, *right);
    }
}

/// A build asks clang once: the modules share what they have in common, each keeps its own answers, those of its calls,
/// their results and its wrappers, and a module whose signature is refused is the only one with an error.
#[test]
fn a_builds_modules_share_one_classification() {
    let triple = "x86_64-unknown-linux-gnu";
    let word = |_: &mut FunctionBuilder| Type::class(Class::U32);
    let modules = [
        call_module(word, None),
        Module { name: "empty".to_owned(), symbols: Symbols::default(), functions: Vec::new(), entry: None },
        call_module(pair_add, None),
        exchange_module(vector_and_word_add),
        call_module(vector_and_word_add, None),
        exchange_module(pair_add),
        call_module(pair_add, None),
        call_module(word, Some(1)),
    ];
    let call_of = |module: &Module| {
        let mut instructions = module.functions.first()?.instructions.iter();
        instructions.position(|found| found.opcode.name().starts_with("call_c")).map(|index| index as u32)
    };
    let build_classify = |modules: &[Module]| {
        let described = modules.iter().map(|module| ModuleSignatures::describe(module).expect("described")).collect();
        CSignatureTable::classify_build(described, triple)
    };
    let tables: Vec<CSignatureTable> =
        build_classify(&modules).into_iter().map(|table| table.expect("a classification")).collect();
    assert_eq!(tables.len(), modules.len());
    let mut wrapper_count = 0;
    for (table, module) in tables.iter().zip(&modules) {
        let alone = classify(module, triple).expect("a classification");
        let Some(call) = call_of(module) else {
            assert!(table.is_without_calls());
            continue;
        };
        assert_same_passing(&table.call(0, call).expect("a call"), &alone.call(0, call).expect("a call"));
        assert_eq!(table.wrapper(0).is_some(), alone.wrapper(0).is_some());
        if let (Some(shared), Some(alone)) = (table.wrapper(0), alone.wrapper(0)) {
            assert_same_passing(&shared, &alone);
            wrapper_count += 1;
        }
    }
    assert_eq!(wrapper_count, 2);
    let prototype = |index: usize| {
        let call = call_of(&modules[index]).expect("a call");
        std::ptr::from_ref(tables[index].call(0, call).expect("a call").prototype)
    };
    assert_eq!(prototype(2), prototype(6), "one row for equal signatures of two modules");

    let results = build_classify(&[call_module(word, None), call_module(wide_add, None), call_module(pair_add, None)]);
    let refused: Vec<bool> = results.iter().map(Result::is_err).collect();
    assert_eq!(refused, [false, true, false]);
}

/// A module that the verifier or clang refuses takes no other module's signatures: the ones around it, which pass
/// different values to C, generate what each generates by itself.
#[test]
fn a_refused_module_leaves_the_others_their_signatures() {
    let generate = |modules: Vec<Module>| {
        let modules = modules.into_iter().map(Arc::new).collect();
        modules_generate(&ThreadExecutor::new(2), modules, &CodegenOptions::host())
    };
    let alone = |module: Module| {
        let object = generate(vec![module]).pop().expect("a result").expect("the module generates");
        object.bytes
    };
    let mut unterminated = exchange_module(pair_add);
    unterminated.functions[0].instructions.pop();
    unterminated.functions[0].blocks[0].instruction_count -= 1;
    let before = alone(exchange_module(pair_add));
    let after = alone(exchange_module(vector_and_word_add));
    assert_ne!(before, after);
    for (refused, is_invalid) in [(unterminated, true), (exchange_module(wide_add), false)] {
        let results = generate(vec![exchange_module(pair_add), refused, exchange_module(vector_and_word_add)]);
        let [first, middle, last] = results.try_into().expect("one result per module");
        assert!(first.expect("the first generates").bytes == before, "the module before the refused one");
        assert!(last.expect("the last generates").bytes == after, "the module after the refused one");
        let error = middle.expect_err("the module is refused");
        assert_eq!(matches!(error, CodegenError::Invalid(_)), is_invalid, "{error}");
    }
}
