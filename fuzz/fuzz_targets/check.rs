//! `fuzz::targets::check` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

use fuzz::targets::check;

libfuzzer_sys::fuzz_target!(init: fuzz::kept::target_start("check", check), |bytes: &[u8]| check(bytes));
