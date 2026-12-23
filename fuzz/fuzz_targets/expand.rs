//! `fuzz::targets::expand` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

libfuzzer_sys::fuzz_target!(init: fuzz::kept::target_start("expand"), |bytes: &[u8]| fuzz::targets::expand(bytes));
