//! `fuzz::targets::query` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

libfuzzer_sys::fuzz_target!(init: fuzz::kept::target_start("query"), |bytes: &[u8]| fuzz::targets::query(bytes));
