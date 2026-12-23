//! The forms of `codegen_llvm/wasm.rs` in whole modules: which target and level take them.

use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, Optimization, module_generate};
use backend::ir::opcode::Opcode;
use backend::ir::{Class, Module, Symbols, Type};

use super::{RowsModule, options_for};

/// A copy past the words written without a loop, and a checked multiplication of 64 bits.
fn copy_and_multiply_module() -> Module {
    const WORDS: u64 = 25;
    let pointer = Type::class(Class::Pointer);
    let u64_type = Type::class(Class::U64);
    let mut rows = RowsModule { symbols: Symbols::default(), functions: Vec::new() };
    rows.function("copy_and_multiply", &[pointer, pointer, u64_type], u64_type, |builder, _| {
        let words: Vec<(u64, Type)> = (0..WORDS).map(|word| (word * 8, u64_type)).collect();
        let layout = builder.layout_add(WORDS * 8, 8, &words);
        builder.copy(layout, builder.parameter(0), builder.parameter(1));
        let factor = builder.parameter(2);
        builder.binary(Opcode::Multiply, u64_type, factor, factor)
    });
    Module { name: "copy_and_multiply".to_owned(), symbols: rows.symbols, functions: rows.functions, entry: None }
}

#[test]
fn only_wasm64_writes_copies_and_checked_arithmetic_without_intrinsics() {
    const NONE: Optimization = Optimization::None;
    for (triple, optimization, copies_by_intrinsic, multiplies_by_intrinsic) in [
        ("wasm64-unknown-unknown", NONE, false, false),
        ("wasm64-unknown-unknown", Optimization::Default, true, false),
        ("x86_64-unknown-linux-gnu", NONE, true, true),
        ("aarch64-unknown-linux-gnu", NONE, true, true),
    ] {
        let options = CodegenOptions { optimization, ..options_for(triple) };
        let object = module_generate(&Arc::new(copy_and_multiply_module()), &options).expect("the module generates");
        let text = object.text.expect("text was asked");
        assert_eq!(text.contains("@llvm.memcpy."), copies_by_intrinsic, "{triple} {optimization:?}: {text}");
        assert_eq!(text.contains("@llvm.umul.with"), multiplies_by_intrinsic, "{triple} {optimization:?}: {text}");
    }
}
