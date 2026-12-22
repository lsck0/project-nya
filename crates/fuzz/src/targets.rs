//! Every fuzz target's body, one per row of COMPILER_SPEC, Fuzzing: a function over bytes that panics when its
//! property breaks. `fuzz/fuzz_targets/<name>.rs` wraps the same function for `cargo fuzz`.

#[cfg(feature = "backend")]
use std::sync::Arc;

#[cfg(feature = "backend")]
use backend::codegen_llvm::{CodegenOptions, modules_generate};
#[cfg(feature = "backend")]
use harness::jobs::ThreadExecutor;
use harness::not_supported;
#[cfg(feature = "backend")]
use harness::sim::{Random, Seed};

#[cfg(feature = "backend")]
use crate::generate_ir::module_random;

/// The most functions one `codegen` input's module holds.
#[cfg(feature = "backend")]
const CODEGEN_FUNCTIONS_MAX: u8 = 8;

/// No panic; the tokens' texts give the input, and `Eof` is the last token and the only one.
pub fn lex(bytes: &[u8]) {
    let tokens = frontend::syntax::lex(bytes);
    let texts: Vec<u8> = tokens.items(bytes).flat_map(|item| item.text.iter().copied()).collect();
    assert_eq!(texts, bytes, "the tokens' texts concatenate to the input");
    let eof_count = tokens.kinds.iter().filter(|&&kind| kind == frontend::syntax::TokenKind::Eof).count();
    assert_eq!(eof_count, 1, "one `Eof` token");
    assert_eq!(tokens.kinds.last(), Some(&frontend::syntax::TokenKind::Eof), "`Eof` is the last token");
}

/// No panic; the hand parser and the tree-sitter grammar of R-007 accept alike: a tree without an error node from one
/// is one from the other, COMPILER_SPEC, Pipeline and data structures.
pub fn parse_differential(_bytes: &[u8]) {
    not_supported("P1a")
}

/// Each native mirror of a language item equals its hand-written oracle, R-401.
pub fn language_item(_bytes: &[u8]) {
    not_supported("P0")
}

/// No panic; the module the input's seed generates verifies, and LLVM's verifier and code generation accept it, giving
/// one object. The input's first 8 bytes are the generator's seed, little endian and zero padded, the ninth its
/// function count.
#[cfg(feature = "backend")]
pub fn codegen(bytes: &[u8]) {
    let mut seed = [0u8; 8];
    for (slot, byte) in seed.iter_mut().zip(bytes) {
        *slot = *byte;
    }
    let function_count = u64::from(bytes.get(8).copied().unwrap_or(0) % CODEGEN_FUNCTIONS_MAX + 1);
    let module = module_random(&mut Random::from_seed(Seed(u64::from_le_bytes(seed))), "generated", function_count);
    let options = CodegenOptions { verify: true, ..CodegenOptions::host() };
    let results = modules_generate(&ThreadExecutor::new(1), vec![Arc::new(module)], &options);
    assert_eq!(results.len(), 1, "one object for the module");
    for result in results {
        if let Err(error) = result {
            panic!("code generation failed on generated IR: {error}");
        }
    }
}
