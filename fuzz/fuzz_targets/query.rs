//! `fuzz::targets::query` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

use fuzz::targets::query;

libfuzzer_sys::fuzz_target!(init: fuzz::kept::target_start("query", query), |bytes: &[u8]| query(bytes));
