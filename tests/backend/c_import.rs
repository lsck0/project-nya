//! `crates/backend/src/c_import.rs`: `@c_import` calls into the platform's C library under the C calling convention.

use std::fmt::Write;

use harness::sim::{Random, Seed};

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
