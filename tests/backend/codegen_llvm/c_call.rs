//! The scalar C calls of `codegen_llvm/c_call.rs` as instructions, beside the pinned clang's for the same calls in C.
//! `tests/c_abi/c_call.rs` holds the aggregates and both directions.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use backend::ir::opcode::Opcode;
use backend::ir::{Class, FunctionBuilder, Module, SymbolKind, Symbols, Type, Value};
use fuzz::differential::clang_version_check;
use harness::sim::{Platform, ProcessCommand};

use super::{fastisel_fallbacks, target_object};
use crate::{BUILD_DIRECTORY, arguments, module_run};

/// A triple of each target row of R-012.
const C_TRIPLES: [&str; 9] = [
    "x86_64-unknown-linux-gnu",
    "aarch64-unknown-linux-gnu",
    "riscv64-unknown-linux-gnu",
    "x86_64-linux-android",
    "aarch64-linux-android",
    "riscv64-linux-android",
    "x86_64-pc-windows-gnu",
    "aarch64-pc-windows-gnu",
    "wasm64-unknown-unknown",
];

/// Whether C takes `class` by the address of a copy on `triple`. Where in the frame the copies lie is each compiler's
/// own, so the instructions differ in their offsets alone, and `tests/c_abi/c_call.rs` compares these calls instead.
fn c_copy_is_passed(class: Class, triple: &str) -> bool {
    class.bits() == 128 && triple == "x86_64-pc-windows-gnu"
}

fn c_type_name(class: Class) -> &'static str {
    match class {
        Class::B8 => "_Bool",
        Class::U8 => "unsigned char",
        Class::S8 => "signed char",
        Class::U16 => "unsigned short",
        Class::S16 => "short",
        Class::U32 => "unsigned",
        Class::S32 => "int",
        Class::U64 => "unsigned long long",
        Class::S64 => "long long",
        Class::U128 => "unsigned __int128",
        Class::S128 => "__int128",
        Class::Pointer => "void *",
        Class::F32 => "float",
        Class::F64 => "double",
        Class::Void | Class::B1 | Class::F16 => panic!("no C parameter has the class {}", class.name()),
    }
}

/// C calls in nya IR and the same calls in C, one function per class in `classes`: a C function taking the class past
/// the registers and returning it, then one taking that result in a register and on the stack among 64-bit words; and
/// one function taking every class in turn. An integer argument has every bit set, so its upper bits show who
/// widens it.
fn c_calls_module(classes: &[Class]) -> (Module, String) {
    const WORDS: usize = 9;
    let mut symbols = Symbols::default();
    let mut functions = Vec::new();
    let mut source = String::new();
    let argument = |builder: &mut FunctionBuilder, class: Class| match class {
        Class::Pointer => (builder.parameter(0), "pointer".to_owned()),
        Class::B8 => (builder.integer(class, 1), "1".to_owned()),
        Class::F32 => (builder.integer(class, u128::from(1.5f32.to_bits())), "1.5f".to_owned()),
        Class::F64 => (builder.integer(class, u128::from(1.5f64.to_bits())), "1.5".to_owned()),
        _ => (builder.integer(class, u128::MAX >> (128 - class.bits())), format!("({})-1", c_type_name(class))),
    };
    let mut caller = |name: &str, first: &[Class], result: Class, word_count: usize| {
        let symbol = symbols.add(SymbolKind::Function, format!("unit.{name}").as_bytes());
        let give = symbols.add(SymbolKind::CFunction, format!("give_{name}").as_bytes());
        let take = symbols.add(SymbolKind::CFunction, format!("take_{name}").as_bytes());
        let mut builder = FunctionBuilder::new(symbol, &[Type::class(Class::Pointer)], Type::VOID);
        let (values, texts): (Vec<Value>, Vec<String>) =
            first.iter().map(|class| argument(&mut builder, *class)).unzip();
        let address = builder.address(give);
        let given = builder.call_c(address, Type::class(result), &values);
        let word = builder.integer(Class::U64, 7);
        // clang keeps a `_Bool` as an `i1`, which it masks out of the byte a call returned; nya keeps the byte.
        let passed = if result == Class::B8 { builder.integer(result, 1) } else { given };
        let mut taken = vec![word; word_count + 2];
        taken[0] = passed;
        taken[word_count + 1] = passed;
        let address = builder.address(take);
        builder.call_c(address, Type::VOID, &taken);
        builder.return_value(None);
        functions.push(builder.finish());
        let passed = if result == Class::B8 { "1" } else { "given" };
        let (result, words) = (c_type_name(result), "unsigned long long, ".repeat(word_count));
        let types: Vec<&str> = first.iter().map(|class| c_type_name(*class)).collect();
        writeln!(source, "{result} give_{name}({});", types.join(", ")).expect("a String writes");
        writeln!(source, "void take_{name}({result}, {words}{result});").expect("a String writes");
        writeln!(source, "void {name}(void *context, void *pointer) {{").expect("a String writes");
        writeln!(source, "    {result} given = give_{name}({});", texts.join(", ")).expect("a String writes");
        writeln!(source, "    take_{name}({passed}, {}{passed});\n}}", "7, ".repeat(word_count))
            .expect("a String writes");
    };
    for class in classes {
        caller(&format!("each_{}", class.name()), &[*class; 10], *class, WORDS);
    }
    caller("mixed", &[classes, classes].concat(), Class::U64, WORDS);
    (Module { name: "unit".to_owned(), symbols, functions, entry: None }, source)
}

/// `line` without the function's number in the label of a constant it reads, `.LCPI11_0`, which counts the functions
/// before it in its file.
fn pool_label_strip(line: &str) -> String {
    let Some((before, rest)) = line.split_once("LCPI") else { return line.to_owned() };
    let label = rest.trim_start_matches(|character: char| character.is_ascii_digit());
    format!("{before}LCPI{}", pool_label_strip(label))
}

/// The instructions of each function clang writes for `input`, a C or an IR file, at `-O2` on `triple`, directives,
/// labels and comments left out.
fn clang_instructions(platform: &Platform, triple: &str, input: &Path) -> BTreeMap<String, Vec<String>> {
    let output = input.with_extension(format!("{}.s", input.extension().unwrap_or_default().to_string_lossy()));
    let mut words = arguments(&["-S", "-O2", "-ffreestanding", "-fno-builtin", "-fno-optimize-sibling-calls"]);
    words.extend(arguments(&["-fno-asynchronous-unwind-tables", "-fno-omit-frame-pointer", "-Wno-override-module"]));
    // nya's declarations promise no `nounwind`, which orders the instructions of a prologue.
    words.push("-fexceptions".to_owned());
    words.extend([format!("--target={triple}"), "-o".to_owned(), output.to_string_lossy().into_owned()]);
    words.push(input.to_string_lossy().into_owned());
    // Nix's compiler wrapper otherwise adds the host's hardening to every target.
    let environment = vec![("NIX_HARDENING_ENABLE".to_owned(), String::new())];
    let command = ProcessCommand {
        program: PathBuf::from(fuzz::differential::CLANG),
        arguments: words,
        directory: None,
        environment,
    };
    let ran = platform.processes.run(&command).expect("clang runs");
    assert_eq!(ran.code, Some(0), "clang on {triple}: {}", String::from_utf8_lossy(&ran.stderr));
    let text = String::from_utf8(platform.files.read(&output).expect("the assembly reads")).expect("UTF-8");
    // `#` starts an immediate on `aarch64`.
    let comment = if triple.starts_with("aarch64") { "//" } else { "#" };
    let mut functions: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name = String::new();
    for line in text.lines() {
        let code = line.split(comment).next().unwrap_or_default();
        let line = code.split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(label) = line.strip_suffix(':') {
            let label = label.trim_matches('"').trim_start_matches("unit.");
            if label.starts_with("each_") || label == "mixed" {
                name = label.to_owned();
                functions.insert(name.clone(), Vec::new());
            }
        } else if !line.is_empty() && !line.starts_with('.') && !name.is_empty() {
            functions.get_mut(&name).expect("inserted at its label").push(pool_label_strip(&line));
        }
    }
    functions
}

/// A C call compiles to the instructions the pinned clang gives the same call in C, for every scalar class, in the
/// registers and past them, taken and returned, on every target row: which side widens a narrow scalar, where a
/// 128-bit one lies and how a stack argument is written, R-303, R-057.
#[test]
fn c_calls_compile_to_clangs_instructions_on_every_target() {
    let platform = Platform::real();
    clang_version_check(&platform).expect("the pinned clang");
    let classes = Class::ALL.iter().copied().filter(|class| !matches!(class, Class::Void | Class::B1 | Class::F16));
    let classes: Vec<Class> = classes.collect();
    for triple in C_TRIPLES {
        let taken: Vec<Class> = classes.iter().copied().filter(|class| !c_copy_is_passed(*class, triple)).collect();
        let (module, source) = c_calls_module(&taken);
        let text = target_object(triple, module).expect("the calls generate").text.expect("text was asked");
        let base = Path::new(BUILD_DIRECTORY).join("c_calls").join(triple);
        let (nya, c) = (base.with_extension("ll"), base.with_extension("c"));
        platform.files.write(&nya, text.as_bytes()).expect("the IR writes");
        platform.files.write(&c, source.as_bytes()).expect("the C source writes");
        let (given, expected) =
            (clang_instructions(&platform, triple, &nya), clang_instructions(&platform, triple, &c));
        assert_eq!(expected.len(), taken.len() + 1, "clang compiles every function on {triple}");
        for (name, instructions) in &expected {
            assert!(!instructions.is_empty(), "`{name}` has instructions on {triple}");
            assert_eq!(given.get(name), Some(instructions), "`{name}` on {triple}, nya left and clang right");
        }
    }
}

// -------------------------------------------------------------------------------------------- what FastISel selects

/// A layout each architecture passes in another way.
struct Shape {
    name: &'static str,
    size: u64,
    fields: &'static [(u64, Class)],
}

const SHAPES: [Shape; 6] = [
    Shape { name: "word", size: 8, fields: &[(0, Class::U64)] },
    Shape { name: "words", size: 16, fields: &[(0, Class::U64), (8, Class::U64)] },
    Shape { name: "floats", size: 8, fields: &[(0, Class::F32), (4, Class::F32)] },
    Shape { name: "mixed", size: 16, fields: &[(0, Class::U64), (8, Class::F64)] },
    Shape { name: "large", size: 24, fields: &[(0, Class::U64), (8, Class::U64), (16, Class::U64)] },
    Shape {
        name: "huge",
        size: 40,
        fields: &[(0, Class::U64), (8, Class::U64), (16, Class::U64), (24, Class::U64), (32, Class::U64)],
    },
];

fn shape_type(builder: &mut FunctionBuilder, shape: &Shape) -> Type {
    let fields: Vec<(u64, Type)> = shape.fields.iter().map(|(offset, class)| (*offset, Type::class(*class))).collect();
    builder.layout_add(shape.size, 8, &fields)
}

/// Of each shape a function that passes it to C, one that takes it from C and one that C calls with it and that gives
/// it back; beside them a variadic call.
fn shapes_module() -> Module {
    let pointer = Type::class(Class::Pointer);
    let mut symbols = Symbols::default();
    let mut functions = Vec::new();
    for shape in &SHAPES {
        let name = shape.name;
        let symbol = symbols.add(SymbolKind::Function, format!("unit.argument_{name}").as_bytes());
        let take = symbols.add(SymbolKind::CFunction, format!("take_{name}").as_bytes());
        let mut builder = FunctionBuilder::new(symbol, &[pointer], Type::VOID);
        let aggregate = shape_type(&mut builder, shape);
        let value = builder.load(aggregate, builder.parameter(0));
        let take = builder.address(take);
        builder.call_c(take, Type::VOID, &[value]);
        builder.return_value(None);
        functions.push(builder.finish());

        let symbol = symbols.add(SymbolKind::Function, format!("unit.result_{name}").as_bytes());
        let give = symbols.add(SymbolKind::CFunction, format!("give_{name}").as_bytes());
        let mut builder = FunctionBuilder::new(symbol, &[pointer], Type::VOID);
        let aggregate = shape_type(&mut builder, shape);
        let give = builder.address(give);
        let value = builder.call_c(give, aggregate, &[]);
        builder.copy(aggregate, builder.parameter(0), value);
        builder.return_value(None);
        functions.push(builder.finish());

        let symbol = symbols.add(SymbolKind::Function, format!("unit.wrapped_{name}").as_bytes());
        let mut builder = FunctionBuilder::new(symbol, &[Type::layout(0)], Type::layout(0));
        shape_type(&mut builder, shape);
        builder.c_symbol_set(symbols.add(SymbolKind::CFunction, format!("wrapper_{name}").as_bytes()));
        builder.return_value(Some(builder.parameter(0)));
        functions.push(builder.finish());
    }
    let symbol = symbols.add(SymbolKind::Function, b"unit.variadic");
    let print = symbols.add(SymbolKind::CFunction, b"printf");
    let mut builder = FunctionBuilder::new(symbol, &[pointer], Type::VOID);
    let print = builder.address(print);
    let number = builder.integer(Class::S32, 1);
    builder.call_c_variadic(print, Type::class(Class::S32), 1, &[builder.parameter(0), number]);
    builder.return_value(None);
    functions.push(builder.finish());
    Module { name: "unit".to_owned(), symbols, functions, entry: None }
}

/// The C calls and wrappers that leave FastISel, COMPILER_SPEC, Backends, linking and targets, are these and no other.
#[test]
fn c_values_fall_back_only_where_the_spec_says() {
    let platform = Platform::real();
    let expected: [(&str, &[&str]); 3] = [
        (
            "x86_64-unknown-linux-gnu",
            &[
                "argument_floats",
                "argument_huge",
                "result_floats",
                "wrapper_floats",
                "wrapper_huge",
                "wrapper_large",
                "wrapper_mixed",
                "wrapper_words",
            ],
        ),
        (
            "aarch64-unknown-linux-gnu",
            &[
                "argument_floats",
                "argument_mixed",
                "argument_words",
                "result_huge",
                "result_large",
                "variadic",
                "wrapper_floats",
                "wrapper_huge",
                "wrapper_large",
                "wrapper_mixed",
                "wrapper_words",
            ],
        ),
        (
            "wasm64-unknown-unknown",
            &[
                "argument_floats",
                "argument_huge",
                "argument_large",
                "argument_mixed",
                "argument_words",
                "variadic",
                "wrapper_floats",
                "wrapper_huge",
                "wrapper_large",
                "wrapper_mixed",
                "wrapper_words",
            ],
        ),
    ];
    for (triple, expected) in expected {
        let mut found = BTreeSet::new();
        for (_, definition) in fastisel_fallbacks(&platform, triple, shapes_module()) {
            let name = definition.split_once('@').and_then(|(_, rest)| rest.split('(').next());
            found.insert(name.unwrap_or_default().trim_start_matches("unit.").to_owned());
        }
        let expected: BTreeSet<String> = expected.iter().map(|name| (*name).to_owned()).collect();
        assert_eq!(found, expected, "on {triple}");
    }
}

/// WebAssembly types a function, so calls of a function the module defines for C have to agree with its definition.
#[test]
fn a_call_unlike_the_modules_own_c_function_is_refused_on_wasm64() {
    let module = |argument: Class| {
        let mut symbols = Symbols::default();
        let exported = symbols.add(SymbolKind::CFunction, b"exported");
        let symbol = symbols.add(SymbolKind::Function, b"unit.exported");
        let mut callee = FunctionBuilder::new(symbol, &[Type::class(Class::U32)], Type::VOID);
        callee.c_symbol_set(exported);
        callee.return_value(None);
        let symbol = symbols.add(SymbolKind::Function, b"unit.caller");
        let mut caller = FunctionBuilder::new(symbol, &[], Type::VOID);
        let address = caller.address(exported);
        let value = caller.integer(argument, 1);
        caller.call_c(address, Type::VOID, &[value]);
        caller.return_value(None);
        let functions = vec![callee.finish(), caller.finish()];
        Module { name: "unit".to_owned(), symbols, functions, entry: None }
    };
    target_object("wasm64-unknown-unknown", module(Class::U32)).expect("the call and the definition agree");
    let refused = target_object("wasm64-unknown-unknown", module(Class::U64)).expect_err("they differ");
    assert!(refused.to_string().contains("`exported`"), "{refused}");
}

/// A function that C calls raises the number its context starts with, 5, and gives it. The program's thread calls it
/// twice, another thread once, and the program's once more.
#[test]
fn a_function_c_calls_gets_the_context_of_its_thread_and_on_a_foreign_thread_one_of_its_own() {
    let [pointer, number] = [Class::Pointer, Class::U64].map(Type::class);
    let mut symbols = Symbols::default();
    let start = symbols.data_record(8, &5u64.to_le_bytes(), &[]);
    symbols.context = Some(symbols.add(SymbolKind::Data, &start));
    let exported = symbols.add(SymbolKind::CFunction, b"exported");
    let symbol = symbols.add(SymbolKind::Function, b"unit.exported");
    let mut callee = FunctionBuilder::new(symbol, &[pointer], pointer);
    callee.c_symbol_set(exported);
    let context = callee.context();
    let held = callee.load(number, context);
    let one = callee.integer(Class::U64, 1);
    let raised = callee.binary(Opcode::AddWrap, number, held, one);
    callee.store(number, context, raised);
    callee.store(number, callee.parameter(0), raised);
    callee.return_value(Some(callee.parameter(0)));

    let symbol = symbols.add(SymbolKind::Function, b"unit.main");
    let mut caller = FunctionBuilder::new(symbol, &[], Type::VOID);
    let mut c_function = |caller: &mut FunctionBuilder, name: &str| {
        let symbol = symbols.add(SymbolKind::CFunction, name.as_bytes());
        caller.address(symbol)
    };
    let [called, create, join] =
        ["exported", "pthread_create", "pthread_join"].map(|name| c_function(&mut caller, name));
    let slots = [(); 4].map(|()| caller.local(number));
    for slot in &slots[..2] {
        caller.call_c(called, pointer, &[*slot]);
    }
    let thread = caller.local(number);
    let zero = caller.integer(Class::U64, 0);
    let none = caller.unary(Opcode::Bitcast, pointer, zero);
    caller.call_c(create, Type::class(Class::S32), &[thread, none, called, slots[2]]);
    let thread = caller.load(number, thread);
    caller.call_c(join, Type::class(Class::S32), &[thread, none]);
    caller.call_c(called, pointer, &[slots[3]]);
    let print = c_function(&mut caller, "printf");
    let text = symbols.add(SymbolKind::Text, b"%lu %lu %lu %lu");
    let mut printed = vec![caller.address(text)];
    printed.extend(slots.map(|slot| caller.load(number, slot)));
    caller.call_c_variadic(print, Type::class(Class::S32), 1, &printed);
    caller.return_value(None);
    let functions = vec![caller.finish(), callee.finish()];
    let output = module_run(Module { name: "c_caller_context".to_owned(), symbols, functions, entry: Some(0) });
    assert_eq!((output.code, String::from_utf8_lossy(&output.stdout).as_ref()), (Some(0), "6 7 6 8"));
}

/// `aarch64` aligns no vector over 16 bytes and nya an `f64x4` to 32. So what C passes by address is copied before nya
/// reads it, and the slot nya gives C for a result is read as it lies, the one slot the frame counts.
#[test]
fn a_vector_c_aligns_less_is_copied_only_out_of_cs_memory() {
    let vector = Type::vector(Class::F64, 4);
    let mut symbols = Symbols::default();
    let symbol = symbols.add(SymbolKind::Function, b"unit.wrapped");
    let mut wrapped = FunctionBuilder::new(symbol, &[vector], vector);
    wrapped.c_symbol_set(symbols.add(SymbolKind::CFunction, b"wrapper"));
    wrapped.return_value(Some(wrapped.parameter(0)));
    let symbol = symbols.add(SymbolKind::Function, b"unit.caller");
    let mut caller = FunctionBuilder::new(symbol, &[Type::class(Class::Pointer)], Type::VOID);
    let give = caller.address(symbols.add(SymbolKind::CFunction, b"give"));
    let value = caller.call_c(give, vector, &[]);
    caller.store(vector, caller.parameter(0), value);
    caller.return_value(None);
    let functions = vec![wrapped.finish(), caller.finish()];
    assert_eq!(functions[1].frame_bytes(), 32);
    let module = Module { name: "unit".to_owned(), symbols, functions, entry: None };
    let text = target_object("aarch64-unknown-linux-gnu", module).expect("it generates").text.expect("text was asked");
    let definition = |name: &str| {
        let start = text.find(&format!("@{name}(")).expect("the function is defined");
        &text[start..start + text[start..].find("\n}").expect("the function ends")]
    };
    let wrapper = definition("wrapper");
    // C's memory is `%0`, the result's, and `%1`, the argument's; the slots follow.
    assert!(wrapper.contains("(ptr sret([32 x i8]) align 16 %0, ptr %1)"), "{wrapper}");
    let accesses: Vec<&str> =
        wrapper.lines().skip(1).filter(|line| line.contains(" %0,") || line.contains(" %1,")).collect();
    assert_eq!(accesses.len(), 2, "one copy out of C's memory and one into it: {wrapper}");
    for access in accesses {
        assert!(access.contains("@llvm.memcpy") && !access.contains("align 32"), "{access}");
    }
    let caller = definition("unit.caller");
    assert_eq!(caller.matches(" = alloca ").count(), 1, "{caller}");
    assert!(!caller.contains("@llvm.memcpy"), "{caller}");
}

/// C lays a record that holds such a vector out otherwise, so it is an error, never a wrong read.
#[test]
fn a_record_of_a_vector_c_aligns_less_is_refused() {
    let module = || {
        let mut symbols = Symbols::default();
        let symbol = symbols.add(SymbolKind::Function, b"unit.caller");
        let mut caller = FunctionBuilder::new(symbol, &[Type::layout(0)], Type::VOID);
        caller.layout_add(32, 32, &[(0, Type::vector(Class::F64, 4))]);
        let take = caller.address(symbols.add(SymbolKind::CFunction, b"take"));
        caller.call_c(take, Type::VOID, &[caller.parameter(0)]);
        caller.return_value(None);
        Module { name: "unit".to_owned(), symbols, functions: vec![caller.finish()], entry: None }
    };
    for triple in ["aarch64-unknown-linux-gnu", "aarch64-pc-windows-gnu"] {
        let refused = target_object(triple, module()).expect_err("clang gives the record another alignment");
        assert!(refused.to_string().contains("clang"), "{refused}");
    }
}
