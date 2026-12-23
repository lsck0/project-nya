//! `crates/backend/src/c_import.rs`: `@c_import` calls into the platform's C library under the C calling convention.

use std::fmt::Write;
use std::path::Path;

use fuzz::differential::{clang_link, object_build, process_run};
use harness::sim::{Platform, Random, Seed};

use crate::program_run;

const C_CALLS_SEED: Seed = Seed(0x6361_6c6c_735f_6331);
const C_CALL_COUNT: u64 = 64;
const S32_MAGNITUDE_MAX: u64 = (1 << 31) - 1;
const S64_MAGNITUDE_MAX: u64 = (1 << 63) - 1;
const ASCII_COUNT: u64 = 128;
const TEXT_LENGTH_MAX: u64 = 24;

/// One call of a scalar C function the seed picks, written as a nya `b8` expression comparing the C result with the
/// value computed here.
fn c_call_check(random: &mut Random) -> String {
    match random.below(4) {
        0 => {
            let magnitude = random.below(S32_MAGNITUDE_MAX + 1);
            let operand = if random.below(2) == 0 { format!("zero_s32 - {magnitude}") } else { magnitude.to_string() };
            format!("abs({operand}) == {magnitude}")
        }
        1 => {
            let magnitude = random.below(S64_MAGNITUDE_MAX + 1);
            let operand = if random.below(2) == 0 { format!("zero_s64 - {magnitude}") } else { magnitude.to_string() };
            format!("absolute_long({operand}) == {magnitude}")
        }
        2 => {
            let character = u8::try_from(random.below(ASCII_COUNT)).expect("an ASCII code fits a byte");
            format!("toupper({character}) == {}", character.to_ascii_uppercase())
        }
        _ => {
            let length = random.below(TEXT_LENGTH_MAX + 1);
            let text: String = (0..length)
                .map(|_| char::from(b'a' + u8::try_from(random.below(26)).expect("a letter index fits a byte")))
                .collect();
            format!("strlen(\"{text}\") == {length}")
        }
    }
}

#[test]
fn r057_c_import_symbol_names_another_and_scalar_calls_match_c() {
    let mut random = Random::from_seed(C_CALLS_SEED);
    let mut checks = String::new();
    for _ in 0..C_CALL_COUNT {
        writeln!(checks, "    flag_put({});", c_call_check(&mut random)).expect("a String takes the text");
    }
    let source = format!(
        "scope main;

@c_import(.{{ library = \"c\", symbol = \"labs\" }})
const absolute_long: fn(value: s64) -> s64;
@c_import(.{{ library = \"c\" }}) const abs: fn(value: s32) -> s32;
@c_import const toupper: fn(character: s32) -> s32;
@c_import(.{{ library = \"c\" }}) const strlen: fn(bytes: *u8) -> u64;

const flag_put := fn(passed: b8) {{
    switch passed {{
        case true {{ byte_put(49); }}
        case false {{ byte_put(48); }}
    }}
}};

const main := fn() {{
    let zero_s32: s32 = 0;
    let zero_s64: s64 = 0;
{checks}    byte_put(10);
}};
"
    );
    let (code, output) = program_run("r057_c_calls", &source);
    assert_eq!(code, 0, "the program builds and runs, seed {C_CALLS_SEED:?}: {output:?}");
    let expected = format!("{}\n", "1".repeat(C_CALL_COUNT as usize));
    assert_eq!(output, expected, "every C result equals the one computed here, seed {C_CALLS_SEED:?}");
}

/// Narrow scalars either side of zero reach clang-built C as they are, the last of twelve on the stack, and
/// each result comes back at its width and passes on into C, R-057, R-315.
#[test]
fn scalars_reach_clang_built_c_and_its_results_come_back() {
    let source = b"scope main;

@c_import const mixed: fn(a: s8, b: u8, c: s16, d: u16, e: s32, f: u32, g: s64, h: u64, i: s8, j: u8, k: s16, l: b8) -> s8;
@c_import const low: fn() -> s8;
@c_import const wide: fn() -> u16;
@c_import const flag: fn(value: s8) -> b8;
@c_import const show: fn(a: s8, b: u16, c: b8) -> void;

const main := fn() {
    let small := low();
    let returned := mixed(small, 255, 32767, 65535, 2147483647, 4294967295, 5, 6, small, 254, 7, small == low());
    show(returned, wide(), flag(small));
};
";
    let callee = b"#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
int8_t low(void) { return -128; }
uint16_t wide(void) { return 65535; }
bool flag(int8_t value) { return value < 0; }
int8_t mixed(int8_t a, uint8_t b, int16_t c, uint16_t d, int32_t e, uint32_t f, int64_t g, uint64_t h, int8_t i,
             uint8_t j, int16_t k, bool l) {
    printf(\"%d %d %d %d %d %u %lld %llu %d %d %d %d\\n\", a, b, c, d, e, f, (long long)g, (unsigned long long)h, i, j, k, l);
    return -3;
}
void show(int8_t a, uint16_t b, bool c) { printf(\"%d %d %d\\n\", a, b, c); }
";
    let platform = Platform::real();
    let directory = Path::new(env!("CARGO_TARGET_TMPDIR")).join("c_import").join("scalars");
    let path = |name: &str| directory.join(name);
    platform.files.write(&path("main.nl"), source).expect("the source writes");
    platform.files.write(&path("callee.c"), callee).expect("the callee writes");
    object_build(&platform, &path("main.nl"), None, &path("main.o")).expect("the program builds to an object");
    clang_link(&platform, &[&path("callee.c"), &path("main.o")], &path("caller"), &directory)
        .expect("the objects link");
    let output = process_run(&platform, &path("caller"), &[], &directory).expect("the caller runs");
    let printed = output.succeeded(&path("caller")).expect("the caller exits 0");
    let expected = "-128 255 32767 65535 2147483647 4294967295 5 6 -128 254 7 1\n-3 65535 1\n";
    assert_eq!(String::from_utf8_lossy(&printed), expected);
}
