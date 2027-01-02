//! `crates/frontend/src/check/folding.rs`: operators over untyped operands fold on exact numbers, R-261.

use frontend::diagnostic::Code;
use harness::sim::{Platform, Seed};

use crate::check::codes_and_lines;

use super::super::check::{assert_errors_at_marks, check_run, platform_with_std};
use super::constants::rest_run;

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

/// `source` with every `certain` edit of `diagnostic` applied, last span first.
fn certain_edits_applied(source: &str, diagnostic: &serde_json::Value) -> String {
    let edits = diagnostic["edits"].as_array().expect("a diagnostic carries its edits");
    let mut certain: Vec<(usize, usize, &str)> = edits
        .iter()
        .filter(|edit| edit["applicability"] == "certain")
        .map(|edit| {
            let start = edit["span"]["byte_start"].as_u64().expect("an edit has a start");
            let end = edit["span"]["byte_end"].as_u64().expect("an edit has an end");
            let text = edit["text"].as_str().expect("an edit has its text");
            (usize::try_from(start).expect("a start fits"), usize::try_from(end).expect("an end fits"), text)
        })
        .collect();
    certain.sort_by_key(|(start, _, _)| std::cmp::Reverse(*start));
    let mut edited = source.to_owned();
    for (start, end, text) in certain {
        edited.replace_range(start..end, text);
    }
    edited
}

const UNTYPED_FOLD_SOURCE: &str = r#"scope main;

const QUEUE_COUNT_MAX := 64;
const UNTYPED := 3 + 1;
const TYPED := u8.(3) + 1;

const fold := fn() {
    let small: u8 = QUEUE_COUNT_MAX;
    let wide: u64 = QUEUE_COUNT_MAX;
    let signed: s8 = UNTYPED;
    let crossed: s8 = TYPED; // error: a constant over a typed operand is a u8
    let shifted: u8 = (1 << 200) >> 198;
    let truncated: u8 = 7 / 2 - 3;
    let truncated_below: u8 = 7 / 2 - 4; // error: 7 / 2 is 3
    let toward_zero: u8 = -7 / 2 + 3;
    let toward_zero_below: u8 = -7 / 2 + 2; // error: -7 / 2 is -3
    let remainder: u8 = -7 % 2 + 1;
    let remainder_below: u8 = -7 % 2; // error: -7 % 2 is -1
    let complement: u8 = ~0 + 1;
    let complement_below: u8 = ~0; // error: ~0 is -1
    let masked: u8 = -1 & 255;
    let masked_above: u8 = -1 & 256; // error: -1 & 256 is 256
    let joined: u8 = (-256 | 255) + 1;
    let joined_below: u8 = -256 | 255; // error: -256 | 255 is -1
    let flipped: u8 = -1 ^ -2;
    let flipped_below: u8 = -1 ^ 1; // error: -1 ^ 1 is -2
    let ordered: b1 = 3 < 4;
    let logic: b1 = true and not false;
    let either: b1 = false or true;
};
"#;

const UNTYPED_FOLD_ERROR_SOURCE: &str = r#"scope main;

const fold := fn() {
    let quotient: u8 = 1 / 0; // error: division by zero
};
"#;

const UNTYPED_FLOAT_FOLD_SOURCE: &str = r#"scope main;

const fold := fn() {
    let rational: u8 = 7 / 2.0 * 2 - 7;
    let fraction: u8 = 7 / 2.0; // error: 7 / 2.0 is 3.5
};
"#;

const UNTYPED_FLOAT_FOLD_ERROR_SOURCE: &str = r#"scope main;

const fold := fn() {
    let remainder: f64 = 7.5 % 2; // error: % with a float operand
    let ratio: f64 = 1.0 / 0; // error: division by zero
};
"#;

/// The primary span of `diagnostic` as its byte range.
fn primary_byte_range(diagnostic: &serde_json::Value) -> (u64, u64) {
    let spans = diagnostic["spans"].as_array().expect("a diagnostic carries its spans");
    let span = spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span");
    let start = span["byte_start"].as_u64().expect("a span has a start");
    let end = span["byte_end"].as_u64().expect("a span has an end");
    (start, end)
}

/// The byte range of the one occurrence of `expression` in `source` and the offset of `operator` in it.
fn operator_at(source: &str, expression: &str, operator: &str) -> (u64, u64, u64) {
    assert_eq!(source.matches(expression).count(), 1, "{expression:?} stands once in the source");
    let start = source.find(expression).expect("the expression is in the source");
    let operator_offset = start + expression.find(operator).expect("the operator is in the expression");
    let widen = |offset: usize| u64::try_from(offset).expect("an offset fits");
    (widen(start), widen(start + expression.len()), widen(operator_offset))
}

/// Asserts `source` checks to the errors its marks state, each over the operator of its `(expression, operator)` in
/// `refused`, in source order, and inside that expression.
fn assert_errors_at_operators(platform: &Platform, source: &str, refused: &[(&str, &str)]) {
    assert_errors_at_marks(platform, source);
    let (_, _, diagnostics) = check_run(platform, source.as_bytes());
    let mut spans: Vec<(u64, u64)> = diagnostics.iter().map(primary_byte_range).collect();
    spans.sort_unstable();
    let operators: Vec<(u64, u64, u64)> =
        refused.iter().map(|(expression, operator)| operator_at(source, expression, operator)).collect();
    assert_eq!(spans.len(), operators.len(), "{diagnostics:?}");
    for ((start, end), (expression_start, expression_end, operator)) in spans.into_iter().zip(operators) {
        assert!(
            expression_start <= start && start <= operator && operator < end && end <= expression_end,
            "the error spans {start}..{end}, inside {expression_start}..{expression_end} and over the operator at \
             {operator}: {diagnostics:?}"
        );
    }
}

#[test]
fn r261_untyped_operators_fold_exactly_and_stay_untyped() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_FOLD_SOURCE);
    assert_errors_at_operators(&platform, UNTYPED_FOLD_ERROR_SOURCE, &[("1 / 0", "/")]);
}

#[test]
fn r261_untyped_float_operators_fold_exactly_and_take_no_remainder() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_FLOAT_FOLD_SOURCE);
    assert_errors_at_operators(&platform, UNTYPED_FLOAT_FOLD_ERROR_SOURCE, &[("7.5 % 2", "%"), ("1.0 / 0", "/")]);
}

const UNTYPED_PLACE_SOURCE: &str = r#"scope main;

const NS: u64 = 1e9;

const scale := fn(value: u16) -> u16 {
    return value;
};

const place := fn(count: u8) {
    let sum := count + 250;
    let back: u8 = sum;
    let over := count + 300; // error: 300 takes u8 from the other operand
    let fits := scale(60000);
    let narrow: u16 = fits;
    let past := scale(70000); // error: 70000 takes u16 from the parameter
    let big: u8 = 256; // error: u8 cannot hold 256
    let negative: u32 = -1; // error: u32 cannot hold -1
    let half: u32 = 0.5; // error: u32 cannot hold 0.5
    let billion: u64 = 1e9;
    let integer_zero: u8 = -0;
};
"#;

const UNTYPED_FLOAT_PLACE_SOURCE: &str = r#"scope main;

const f32.(_ & _) := fn(left: f32, right: f32) -> f32 {
    return left;
};

const place := fn() {
    let masked := 0.5 & 0.25;
    let single: f32 = masked;
    let tenth: f32 = 0.1;
    let negative_zero: u8 = -0.0;
};
"#;

const UNTYPED_NO_OVERLOAD_SOURCE: &str = r#"scope main;

const place := fn() {
    let masked := 0.5 & 0.25; // error: no & over floats is attached
};
"#;

#[test]
fn r261_untyped_literal_takes_the_type_its_place_operand_or_parameter_gives() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_PLACE_SOURCE);
}

#[test]
fn r261_untyped_float_takes_the_type_its_place_or_only_overload_gives() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_FLOAT_PLACE_SOURCE);
    assert_errors_at_marks(&platform, UNTYPED_NO_OVERLOAD_SOURCE);
}

const UNTYPED_DEFAULT_SOURCE: &str = r#"scope main;

const pick := fn(value: u8) -> u8 {
    return value;
};

const pick := fn(value: s32) -> s32 {
    return value;
};

const root := fn(value: f32) -> f32 {
    return value;
};

const root := fn(value: f64) -> f64 {
    return value;
};

const f32.(_ & _) := fn(left: f32, right: f32) -> f32 {
    return left;
};

const f64.(_ & _) := fn(left: f64, right: f64) -> f64 {
    return left;
};

const defaults := fn() {
    let offset := -1;
    let offset_wide: s64 = offset;
    let offset_unsigned: u32 = offset; // error: -1 alone is an s32
    let total := 1 + 2;
    let total_small: u8 = total; // error: 1 + 2 alone is an s32
    let ratio := 1.5;
    let ratio_precise: f64 = ratio;
    let ratio_single: f32 = ratio; // error: 1.5 alone is an f64
    let large := 3000000000; // error: s32 cannot hold 3000000000
    let picked := pick(1);
    let picked_signed: s32 = picked;
    let picked_small: u8 = picked; // error: pick(1) defaults to the s32 overload
    let rooted := root(2.0);
    let rooted_precise: f64 = rooted;
    let rooted_single: f32 = rooted; // error: root(2.0) defaults to the f64 overload
    let masked := 0.5 & 0.25;
    let masked_precise: f64 = masked;
    let masked_single: f32 = masked; // error: 0.5 & 0.25 defaults to the f64 overload
    let mut frames := 0; // error: a let mut from untyped literals states its type
    let mut ticks: u64 = 0;
};
"#;

#[test]
fn r261_untyped_literal_defaults_to_s32_and_f64_where_nothing_decides() {
    let platform = platform_with_std(Seed(0));
    assert_errors_at_marks(&platform, UNTYPED_DEFAULT_SOURCE);
}

const UNTYPED_RANGE_SOURCE: &str = r#"scope main;

const walk := fn() {
    for index in 0..4 {
        let wide: u32 = index;
        let narrow: u8 = index;
    }
};
"#;

const UNTYPED_RANGE_FIXED_SOURCE: &str = r#"scope main;

const walk := fn() {
    for index in u8.(0)..4 {
        let wide: u32 = index;
        let narrow: u8 = index;
    }
};
"#;

#[test]
fn r261_range_of_untyped_literals_takes_its_first_use_and_the_help_types_it() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, UNTYPED_RANGE_SOURCE.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "a loop variable first used as a u32 is no u8: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"].as_str(), Some("error"));
    assert_eq!(
        certain_edits_applied(UNTYPED_RANGE_SOURCE, &diagnostics[0]),
        UNTYPED_RANGE_FIXED_SOURCE,
        "the certain help types the range"
    );
    assert_errors_at_marks(&platform, UNTYPED_RANGE_FIXED_SOURCE);
}
