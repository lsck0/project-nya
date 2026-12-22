//! Every fuzz target's body, one per row of COMPILER_SPEC, Fuzzing: a function over bytes that panics when its
//! property breaks. `fuzz/fuzz_targets/<name>.rs` wraps the same function for `cargo fuzz`.

use harness::not_supported;

/// No panic; the tokens' texts give the input, and `Eof` is the last token and the only one.
pub fn lex(bytes: &[u8]) {
    let tokens = frontend::syntax::lex(bytes);
    let texts: Vec<u8> = tokens.items(bytes).flat_map(|item| item.text.iter().copied()).collect();
    assert_eq!(texts, bytes, "the tokens' texts concatenate to the input");
    let eof_count = tokens.kinds.iter().filter(|&&kind| kind == frontend::syntax::TokenKind::Eof).count();
    assert_eq!(eof_count, 1, "one `Eof` token");
    assert_eq!(tokens.kinds.last(), Some(&frontend::syntax::TokenKind::Eof), "`Eof` is the last token");
}

/// Each native mirror of a language item equals its hand-written oracle, R-401.
pub fn language_item(_bytes: &[u8]) {
    not_supported("P0")
}
