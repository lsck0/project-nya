//! `fuzz::targets::memory` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

use fuzz::targets::memory;

libfuzzer_sys::fuzz_target!(init: fuzz::kept::target_start("memory", memory), |bytes: &[u8]| memory(bytes));
