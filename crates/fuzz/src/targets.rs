//! Every fuzz target's body, one per row of COMPILER_SPEC, Fuzzing: a function over bytes that panics when its
//! property breaks. `fuzz/fuzz_targets/<name>.rs` wraps the same function for `cargo fuzz`.

use harness::not_supported;

/// No panic; the tokens' texts give the input.
pub fn lex(_bytes: &[u8]) {
    not_supported("P0")
}

/// Each native mirror of a language item equals its hand-written oracle, R-401.
pub fn language_item(_bytes: &[u8]) {
    not_supported("P0")
}
