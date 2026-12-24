//! `crates/frontend/src/check/folding.rs`: operators over untyped operands fold on exact numbers, R-261.

use frontend::diagnostic::Code;

use super::constants::rest_run;
use crate::check::codes_and_lines;

/// An operator over untyped operands gives a constant without a type an untyped value, R-261, which each use types.
#[test]
fn a_constant_of_untyped_operators_is_untyped() {
    let (code, diagnostics) = rest_run(
        "const KILO := 1024;\nconst MEGA := KILO * KILO;\nconst THIRD := 1.0 / 3.0;\nconst NEGATIVE := -(KILO + 1);\n\
         const BITS: u64 = MEGA / 8;\nconst HOURS: u64 = 24;\nconst SECONDS: u64 = HOURS * (60 * 60);\n\
         const IS_LARGE := MEGA > 1000;\nconst BYTES: u8[KILO * 2] = .{};\n\
         const DAY := struct { hours: u8[HOURS]; seconds: u8[SECONDS]; both: u8[SECONDS / HOURS - 1];\n    \
         untyped: u8[HOURS * (1 - 2 + 3)]; float: u8[HOURS / 2.0 + HOURS % 5.0]; };\n\
         const BIT: b1 = MEGA > 1000;\nconst CLEAR: b1 = false;\n\
         const f := fn() -> f32 {\n    let small: u16 = KILO;\n    let large: u64 = MEGA + HOURS;\n    \
         let least: s16 = NEGATIVE;\n    let double: f64 = THIRD * 3;\n    return THIRD;\n};\n",
    );
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    for (rest, code, line, what) in [
        ("const NONE := 1 / 0;", Code::LiteralInvalid, 19, "by zero"),
        ("const WIDE: u8 = 2 * 128;", Code::LiteralInvalid, 19, "`256` is out of the range of `u8`"),
        (
            "const N: u64 = 2;\nconst S := struct { a: u8[N - 3]; };",
            Code::LiteralInvalid,
            20,
            "`-1` is out of the range",
        ),
        ("const S := struct { a: u8[1 < 2]; };", Code::TypeMismatch, 19, "expected `u64`, found a boolean"),
        (
            "const N: u64 = 2;\nconst S := struct { a: u8[N * -1]; };",
            Code::LiteralInvalid,
            20,
            "`-1` is out of the range",
        ),
        (
            "const N: u64 = 2;\nconst S := struct { a: u8[N * 1.5]; };",
            Code::LiteralInvalid,
            20,
            "`1.5` is no value of `u64`",
        ),
        ("const N: u64 = 2;\nconst S := struct { a: u8[N / 0]; };", Code::LiteralInvalid, 20, "`/` by zero"),
        ("const A := B + 1;\nconst B := A * 2;", Code::NeedsItself, 19, "`A` needs `B`, `B` needs `A`"),
    ] {
        let (exit, diagnostics) = rest_run(rest);
        assert_eq!(
            (exit, codes_and_lines(&diagnostics)),
            (1, vec![(code.to_string(), line)]),
            "{rest}: {diagnostics:?}"
        );
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(what), "{rest}: {message}");
    }
}
