//! `fuzz::targets::canonical_encoding` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| fuzz::targets::canonical_encoding(bytes));
