//! `fuzz::targets::check` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

libfuzzer_sys::fuzz_target!(init: fuzz::kept::target_start("check"), |bytes: &[u8]| fuzz::targets::check(bytes));
