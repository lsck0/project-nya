//! `fuzz::targets::interpret_body` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

libfuzzer_sys::fuzz_target!(|bytes: &[u8]| fuzz::targets::interpret_body(bytes));
