//! `crates/frontend/src/exact.rs` through `nya check`, R-262: at each end of each integer type's range the literal is
//! taken in every form, and one past it is an error naming the range.

use frontend::lang::Scalar;
use harness::sim::Seed;

use super::check::{check_run, codes_and_lines, platform_with_std};

const INTEGERS: &[Scalar] =
    &[Scalar::U8, Scalar::U16, Scalar::U32, Scalar::U64, Scalar::S8, Scalar::S16, Scalar::S32, Scalar::S64];

/// A magnitude in decimal, hexadecimal, as a decimal float and as a hexadecimal float.
fn forms(magnitude: u128) -> [String; 4] {
    [format!("{magnitude}"), format!("0x{magnitude:X}"), format!("{magnitude}.0"), format!("0x{magnitude:X}p0")]
}

#[test]
fn each_form_reaches_both_ends_of_every_integer_type_and_not_one_past_them() {
    let platform = platform_with_std(Seed(0));
    let mut held = "scope main;\n\n".to_owned();
    let mut past = held.clone();
    let mut names = Vec::new();
    for &scalar in INTEGERS {
        let (minimum, maximum) = scalar.range();
        for (end, value) in [("LOW", minimum), ("HIGH", maximum)] {
            let sign = if value.negative || end == "LOW" { "-" } else { "" };
            for (index, form) in forms(value.magnitude).iter().enumerate() {
                held.push_str(&format!("const {end}_{scalar}_{index}: {scalar} = {sign}{form};\n"));
            }
            for (index, form) in forms(value.magnitude + 1).iter().enumerate() {
                past.push_str(&format!("const {end}_{scalar}_{index}: {scalar} = {sign}{form};\n"));
                names.push(format!("is out of the range of `{scalar}`, {minimum} to {maximum}"));
            }
        }
    }
    let (_, code, diagnostics) = check_run(&platform, held.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (0, vec![]));
    let (_, code, diagnostics) = check_run(&platform, past.as_bytes());
    let lines: Vec<(String, u64)> = (0..names.len()).map(|index| ("N0010".to_owned(), 3 + index as u64)).collect();
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, lines));
    for (diagnostic, name) in diagnostics.iter().zip(&names) {
        let message = diagnostic["message"].as_str().expect("a message");
        assert!(message.ends_with(name.as_str()), "{message}: {name}");
    }
}
