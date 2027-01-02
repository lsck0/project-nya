//! The shifts, R-116, R-045: what gives one its type, what counts it, and what each refusal says.

use harness::sim::Seed;

use super::super::check::{
    MAIN, assert_one_edit, assert_project_clean, assert_project_one_error, check_error_text, check_run,
    codes_and_lines, no_diagnostic, one_error_at, platform_with_std, r116_probe,
};

/// The exit code and diagnostics of a function holding `statement` on its line 5, over integers and vectors.
fn statement_run(statement: &str) -> (u8, Vec<serde_json::Value>) {
    let source = format!(
        "scope main;\n\nconst f := fn(byte: u8, word: u32, long: u64, signed: s32, ratio: f32, \
         flag: b8, reached: *u32, words: u32x4, bytes: u8x4, halves: u32x2, signs: s32x4) {{\n    \
         let mut total: u32 = word;\n    \
         {statement}\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

fn assert_clean(statements: &[&str]) {
    for statement in statements {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (0, 0), "{statement}: {diagnostics:?}");
    }
}

/// Each statement is one error whose message holds the text beside it.
fn assert_refused(statements: &[(&str, &str)]) {
    for (statement, message) in statements {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (1, 1), "{statement}: {diagnostics:?}");
        let text = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(text.contains(message), "{statement}: {text}");
        assert_eq!(codes_and_lines(&diagnostics)[0].1, 5, "{statement}");
    }
}

#[test]
fn a_shift_has_the_type_of_the_value_it_shifts() {
    assert_clean(&[
        "let shifted: u32 = word << long;",
        "let shifted: u8 = byte >> long;",
        "let shifted: u64 = long << byte;",
        "let shifted: u32 = word << 3 >> byte;",
        "let shifted: u32 = reached << byte;",
        "let shifted: u32 = word << reached;",
        "let widened: u64 = word << byte;",
        "total <<= long;",
        "total >>= 1;",
    ]);
    assert_refused(&[
        ("let shifted: u8 = word << byte;", "expected `u8`, found `u32`"),
        ("let shifted := word << signed;", "a count is of any unsigned type"),
        ("let shifted := word << ratio;", "a count is of any unsigned type"),
        ("let shifted := word << flag;", "a count is of any unsigned type"),
        ("let shifted := signed << byte;", "`math.shift_right_arithmetic(x, n)`"),
        ("let shifted := signed >> 1;", "`math.bits(x)`"),
        ("let shifted := ratio << byte;", "no operator `<<` takes `f32` and `u8`"),
        ("let shifted := 1.5 << byte;", "no operator `<<` takes `f64` and `u8`"),
        ("let shifted := word << -1;", "-1"),
        ("total <<= signed;", "a count is of any unsigned type"),
    ]);
}

#[test]
fn a_shift_of_an_untyped_number_takes_the_type_of_its_place() {
    assert_clean(&[
        "let mask: u64 = 1 << byte;",
        "let mask: u8 = 1 << long;",
        "let mask: ?u8 = 1 << long;",
        "let mask: u64 = 1 << byte << word;",
        "let mask: u64 = (1 << byte) | (1 << word) | 4;",
        "let mask: u64 = (1 << byte) - 1;",
        "let set := word | (1 << byte);",
        "let sum := word + (1 << byte);",
        "let set := (1 << byte) | word;",
        "let is_set := (word & (1 << byte)) != 0;",
        "let same := word == 1 << byte;",
        "let shifted := word << (1 << byte);",
        "let lanes := words | (1 << byte);",
        "total = 1 << byte;",
        "total |= 1 << byte;",
        "total |= (1 << byte);",
    ]);
    assert_refused(&[
        ("let mask := 1 << byte;", "nothing here gives this `<<` a type"),
        ("let mask := (1 << byte) | 1;", "nothing here gives this `<<` a type"),
        ("let same := 1 << byte == 8;", "nothing here gives this `<<` a type"),
        ("let same := 8 == 1 << byte;", "nothing here gives this `<<` a type"),
        ("let same := 1 << byte == 1 << word;", "nothing here gives this `<<` a type"),
        ("let mask: s32 = 1 << byte;", "no operator `<<` takes `s32` and `u8`"),
        ("let mask: u8 = 300 << byte;", "300"),
        ("let mask: u64 = 1 << signed;", "a count is of any unsigned type"),
        ("let mask: u64 = 1 << absent;", "absent"),
    ]);
    for (statement, number, typed) in [
        ("let mask := 1 << byte;", "1", "u64.(1)"),
        ("let mask := (1 + 2) << byte;", "(1 + 2)", "u64.((1 + 2))"),
        ("let mask := 2 | (1 << byte);", "1", "u64.(1)"),
    ] {
        let (_, diagnostics) = statement_run(statement);
        assert_eq!(assert_one_edit(&diagnostics[0], number, typed), "certain", "{statement}");
    }
}

/// R-261, R-116: a prefix operator leaves its operand's type open as `|` does.
#[test]
fn a_prefix_operator_over_a_shift_of_an_untyped_number_takes_the_type_of_its_place() {
    assert_clean(&[
        "let kept := word & ~(1 << byte);",
        "let kept := ~(1 << byte) & word;",
        "let kept := word & ~((1 << byte) - 1);",
        "let kept := reached & ~(1 << byte);",
        "let kept := words & ~(1 << byte);",
        "let kept: u8 = ~(1 << long);",
        "let kept: u64 = ~(~(1 << byte));",
        "total &= ~(1 << byte);",
    ]);
    assert_refused(&[
        ("let mask := ~(1 << byte);", "nothing here gives this `<<` a type"),
        // R-261: an operator over an untyped number folds first, so `~1` is -2.
        ("let mask := word & ~1;", "`-2` is out of the range of `u32`"),
        ("let mask := word & -(1 << byte);", "no operator `-` takes `u32`"),
        ("let mask := signed +% ~(1 << byte);", "no operator `<<` takes `s32` and `u8`"),
    ]);
}

/// R-116: an operator that a number is left without says what to write.
#[test]
fn an_operator_that_a_number_lacks_names_what_to_write() {
    assert_refused(&[
        ("let half := signed / signed;", "`math.div_truncate`, `math.div_floor` or `math.div_euclid`"),
        ("let rest := signed % 2;", "`math.rem_truncate`, `math.rem_floor` or `math.rem_euclid`"),
        ("let half := signs / signs;", "`math.div_truncate`"),
        ("let bits := signed & signed;", "`math.bits(x)`"),
        ("let bits := ~signed;", "`math.bits(x)`"),
        ("let bits := ~signs;", "`math.bits(x)`"),
        ("let less := -word;", "`0 -% x` wraps"),
        ("let less := -words;", "`0 -% x` wraps"),
        ("let rest := ratio % ratio;", "no operator `%` takes `f32` and `f32`"),
        ("let bits := ~ratio;", "no operator `~` takes `f32`"),
        ("let less := -reached;", "`0 -% x` wraps"),
        ("let sum: f32 = 1 +% 2;", "no operator `+%` takes `f32` and `f32`"),
        ("let sum := 1.5 +% 2.5;", "no operator `+%` takes `f64` and `f64`"),
        ("let sum: u8 = 1 +% 300;", "`300` is out of the range of `u8`"),
        ("let sum := ratio +% ratio;", "no operator `+%` takes `f32` and `f32`"),
        ("let sum := word +% signed;", "no operator `+%` takes `u32` and `s32`"),
        ("total +%= 1;", "`+%=`"),
    ]);
}

#[test]
fn a_vector_shifts_by_a_count_for_each_lane_or_one_for_all() {
    assert_clean(&[
        "let shifted: u32x4 = words << words;",
        "let shifted: u32x4 = words >> bytes;",
        "let shifted: u8x4 = bytes << long;",
        "let shifted: u32x4 = words << 3;",
        "let mut moved := words;\n    moved <<= byte;",
    ]);
    assert_refused(&[
        ("let shifted := words << halves;", "takes `u32x4` and `u32x2`"),
        ("let shifted := words << signs;", "takes `u32x4` and `s32x4`"),
        ("let shifted := signs << words;", "takes `s32x4` and `u32x4`"),
        ("let shifted := word << words;", "takes `u32` and `u32x4`"),
    ]);
}

/// R-116: a count is an unsigned integer. A struct with the operators of the shape `Unsigned` meets the shape and is
/// none, alone, behind a pointer and beside a vector.
#[test]
fn a_struct_with_the_operators_of_an_unsigned_type_counts_no_shift() {
    let operators: String = ["/", "%", "&", "|", "^"]
        .iter()
        .map(|symbol| {
            format!("const Mask.(_ {symbol} _) := fn(left: Mask, right: Mask) -> Mask {{\n    return left;\n}};\n\n")
        })
        .chain(["const Mask.(~_) := fn(mask: Mask) -> Mask {\n    return mask;\n};\n\n".to_owned()])
        .collect();
    for (value, count, shift) in [
        ("u32", "Mask", "word << mask"),
        ("u32", "Mask", "word >> mask"),
        ("u32", "*Mask", "word << mask"),
        ("u32x4", "Mask", "word << mask"),
    ] {
        let source = format!(
            "scope main;\n\nconst Mask := struct {{\n    bits: u32;\n}};\n\n{operators}\
             const f := fn(word: {value}, mask: {count}) -> {value} {{\n    return {shift};\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{shift} of {value} by {count}: {diagnostics:?}");
        let text = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(text.contains("a count is of any unsigned type"), "{shift} of {value} by {count}: {text}");
    }
}

/// The shifts of a constant with a type are its type's, R-116, which a count of an array folds where nothing is lost.
#[test]
fn a_constant_shifts() {
    let source = b"scope main;\n\nconst PLACE: u8 = 3;\nconst FLAG: u32 = 1 << PLACE;\nconst SIZE: u64 = 4;\n\
        const f := fn(row: u32[SIZE << 1]) -> u32[8] {\n    return row;\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// A constant's shift that drops bits or traps is the interpreter's, R-116, whatever size the count has: no bound of the
/// untyped numbers is reported for it.
#[test]
fn a_constant_shift_past_the_width_is_left_to_the_interpreter() {
    for count in ["ONE << 64", "ONE << 70000", "3 * ONE << 63"] {
        let source = format!(
            "scope main;\n\nconst ONE: u64 = 1;\nconst f := fn(row: u8[{count}]) -> u8 {{\n    return 1;\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{count}");
    }
}

const R116_SHIFTS: &str = r"scope main;

const shift := fn(small: u8, count: u32, wide: u64) -> u32 {
    let shifted: u32 = count << wide;
    let by_literal := count >> 3;
    let mut total: u32 = shifted + by_literal;
    total <<= small;
    total >>= 1;
    let mask: u64 = 1 << wide;
    return total;
};
";

#[test]
fn r116_shift_takes_any_unsigned_amount_and_has_its_left_operand_type() {
    assert_project_clean(
        &[(MAIN, R116_SHIFTS)],
        "a shift by any unsigned, a literal amount, `<<=`, `>>=` and a literal left operand the expected type picks",
    );
    let cases: &[(&str, &str, &str)] = &[
        ("    let shifted := count << -1;", "count << -1", "a negative literal shift amount"),
        ("    let narrow: u8 = count << small;", "count << small", "a shift has its left operand's type"),
    ];
    for &(body, needle, why) in cases {
        let source = r116_probe(body);
        assert_project_one_error(&[(MAIN, source.as_str())], MAIN, needle, why);
    }
    let unplaced = r116_probe("    let mask := 1 << wide;");
    let files = [(MAIN, unplaced.as_str())];
    let error = assert_project_one_error(&files, MAIN, "1 << wide", "an untyped left operand, nothing expected");
    assert_eq!(assert_one_edit(&error, "1", "u64.(1)"), "certain", "the help is certain: {error:?}");
}

/// Vector shifts, which land with the shifts at P5, R-116, R-045: an unsigned vector shifts by an unsigned vector of
/// its lane count or by any unsigned scalar, and keeps its own type.
const VECTOR_SHIFTS_VALID: &str = "scope main;

const shifted := fn(a: u32x4, b: u32x4, count: u8) -> u32x4 {
    let by_lanes := a << b;
    return by_lanes >> count;
};
";

/// Each source shifts a vector where R-045 leaves it without one: a signed lane type, a float lane type and a count of
/// another lane count.
const VECTOR_SHIFTS_INVALID: &[(&str, &str)] = &[
    (
        "scope main;\n\nconst shifted := fn(a: s32x4, counts: u32x4) -> s32x4 {\n    return a << counts;\n};\n",
        "return a << counts;",
    ),
    (
        "scope main;\n\nconst shifted := fn(f: f32x4, counts: u32x4) -> f32x4 {\n    return f << counts;\n};\n",
        "return f << counts;",
    ),
    (
        "scope main;\n\nconst shifted := fn(a: u32x4, counts: u32x2) -> u32x4 {\n    return a << counts;\n};\n",
        "return a << counts;",
    ),
];

#[test]
fn r045_vector_shifts_follow_the_lane_type() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, VECTOR_SHIFTS_VALID, "an unsigned vector shifts by a vector or a scalar count");
    for (source, marker) in VECTOR_SHIFTS_INVALID {
        one_error_at(&platform, source, marker);
    }
}
