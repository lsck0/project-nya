//! `fuzz::targets::expand` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| fuzz::targets::expand(bytes));
