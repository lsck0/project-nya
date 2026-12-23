//! `fuzz::targets::language_server` under libFuzzer, COMPILER_SPEC, Fuzzing.
#![no_main]

libfuzzer_sys::fuzz_target!(init: fuzz::targets::not_supported_unwinds(), |bytes: &[u8]| {
    fuzz::targets::language_server(bytes)
});
