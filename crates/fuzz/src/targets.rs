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

/// What `implicit_relations` found over the types and values one input generates: how many (from, to) pairs it related,
/// how many of them `types.subtype` holds for, and each pair breaking a law, written `from -> to`.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ImplicitLaws {
    pub pairs: u32,
    pub subtype_pairs: u32,
    pub subtype_without_converts: Vec<String>,
    pub widen_twice_differs: Vec<String>,
}

/// The native mirrors of R-401's `widen`, `types.converts` and `types.subtype` over the pairs of types and the values
/// `bytes` generate, at least one pair for every input: R-279's laws are that `types.subtype` holding implies
/// `types.converts` holds, and that `widen` applied twice equals `widen` applied once. Their differential against the
/// `std` bodies runs through the interpreter, P5.
pub fn implicit_relations(_bytes: &[u8]) -> ImplicitLaws {
    not_supported("P2")
}

/// What one resolver gives for a generated expression: one solution, the candidate chosen at each node in node
/// order, or an error, R-282.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Resolution {
    Solution { choice: Vec<u32> },
    Error,
}

/// One `overload` case: both resolvers' outcomes and what the generated case holds, so a run can show it generated
/// every shape the brute force must cover.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct OverloadVerdict {
    pub brute_force: Resolution,
    pub two_pass: Resolution,
    /// The expression's nodes, 1 to 8.
    pub nodes: u32,
    /// An operator joins two known operand types by widening, R-031.
    pub widening: bool,
    /// An untyped literal's class decides a node, R-261, R-282.
    pub literal_class: bool,
    /// A node fits only in the second tier, the conversions of R-279.
    pub conversion_tier: bool,
}

/// A generated overload set and an expression over it of up to 8 nodes: the brute-force resolver, which enumerates
/// every assignment of candidates to the expression's nodes, widening, literal classes and the conversion tier
/// included, and the two-pass resolver of R-282 must agree on one solution and its choice, or on an error, R-346.
/// Panics naming both when they disagree; returns the case's verdict.
pub fn overload(bytes: &[u8]) -> OverloadVerdict {
    match overload_compare(bytes, |resolution| resolution) {
        Ok(verdict) => verdict,
        Err(disagreement) => panic!("{disagreement}"),
    }
}

/// `overload`'s comparison with the two-pass resolver's result passed through `two_pass_hook` first, so a test plants
/// a disagreement: the case's verdict, both resolvers agreeing, or the disagreement naming both results.
pub fn overload_compare(
    _bytes: &[u8],
    _two_pass_hook: fn(Resolution) -> Resolution,
) -> Result<OverloadVerdict, String> {
    not_supported("P2")
}
