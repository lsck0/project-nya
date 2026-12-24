//! `fuzz::targets::expand` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

use fuzz::targets::expand;

libfuzzer_sys::fuzz_target!(init: fuzz::kept::target_start("expand", expand), |bytes: &[u8]| expand(bytes));
