//! Vectors and matrices, R-045: what their literals, lanes and operators take, and what each refusal says.

use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, no_diagnostic, one_error_at, platform_with_std};

/// The code, exit code and diagnostics of a function holding `statement` over vectors, a matrix and scalars.
fn statement_run(statement: &str) -> (u8, Vec<serde_json::Value>) {
    let source = format!(
        "scope main;\n\nconst f := fn(v: f32x4, pair: f32x2, s: s32x4, m: f32x3x3, k: f32, wide: f64, at: u8) {{\n    \
         let mut moved := v;\n    {statement}\n}};\n\nconst fail := fn() -> noreturn {{\n    loop {{}}\n}};\n"
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    (code, diagnostics)
}

#[test]
fn lanes_are_built_read_written_and_combined() {
    for statement in [
        "let built: f32x4 = .{ pair, k, 1 };",
        "let built: f32x4 = .{ k, pair.yx, 0.5 };",
        "let built := f32x2.{ k + 1, -k };",
        "let columns: f32x2x2 = .{ pair, .{ 1, k } };",
        "let elements: f32x2x2 = .{ 1, 2, 3, k };",
        "moved.zw = pair;",
        "moved.wzyx.xy = pair;",
        "moved[at] += v[3];",
        "let sum := 2 * v + v * k - k * v;",
        "let scaled := (m * 2 + m) * v.xyz;",
        "let same := v == .{ 1, 2, 3, 4 } and .{ 1, 2 } == pair;",
        "let negated := -v;",
        "let lane := v[2];",
        "let lane := v[1 + 1];",
    ] {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (0, 0), "{statement}: {diagnostics:?}");
    }
}

#[test]
fn what_a_vector_refuses_is_one_error_that_says_why() {
    for (statement, code, what) in [
        ("let built: f32x4 = .{ pair, k };", "N0012", "`f32x4` holds 4 lanes, given 3"),
        ("let list: f32[8] = .{ pair, 1 };", "N0012", "holds 8 values, given 3"),
        ("let list: f32[3] = .{ v, 1 };", "N0012", "holds 3 values, given 5"),
        ("let list: f32[5] = .{ s, 1 };", "N0009", "expected `f32`, found `s32x4`"),
        ("let list: f32[4] = .{ 1 + 2, 1 };", "N0012", "holds 4 values, given 2"),
        ("let built: f32x2 = .{ v };", "N0012", "`f32x2` holds 2 lanes, given 4"),
        ("let built: f32x2x2 = .{ pair, 1, 2 };", "N0012", "its columns or its elements, never some of each"),
        ("let built: f32x3x3 = .{ v.xyz, pair, v.xyz };", "N0009", "expected `f32x3`, found `f32x2`"),
        ("let built: f32x2 = .{ k, wide };", "N0009", "expected `f32`, found `f64`"),
        ("let built: f32x4 = .{ f64x2.{ 1, 2 }, 1, 2 };", "N0009", "expected `f32`, found `f64x2`"),
        ("let same := missing == .{ 1, 2 };", "N0008", "missing"),
        ("let built: f32x2 = .{ x = k, y = k };", "N0020", "takes its lanes in order, without names"),
        ("let lane := pair.z;", "N0020", "`f32x2` has no lanes `z`; a swizzle names one to four of `xy`"),
        ("let lane := v.xyzwx;", "N0020", "one to four of `xyzw`"),
        ("let lane := m.x;", "N0020", "its column `i` is `m[i]`"),
        ("let lane := v[k];", "N0009", "an index is an integer, found `f32`"),
        ("let sum := v + pair;", "N0015", "no operator `+` takes `f32x4` and `f32x2`"),
        ("let sum := v + wide;", "N0015", "no operator `+` takes `f32x4` and `f64`"),
        ("let sum := m + k;", "N0015", "no operator `+` takes `f32x3x3` and `f32`"),
        ("let half := s / s;", "N0015", "`math.div_truncate`"),
        ("let less := v < v;", "N0015", "`math.lanes_less(a, b)`"),
        ("v.x = k;", "N0034", "`v` must be"),
        ("moved.xx = pair;", "N0034", "names a lane twice"),
        ("let pointer := &moved.x;", "N0034", "have no address"),
        ("let pointer := &m[1];", "N0034", "have no address"),
        ("let missing: f32x5 = v;", "N0008", "`f32x5`"),
    ] {
        let (exit, diagnostics) = statement_run(statement);
        assert_eq!((exit, diagnostics.len()), (1, 1), "{statement}: {diagnostics:?}");
        let (found, line) = &codes_and_lines(&diagnostics)[0];
        assert_eq!(*line, 5, "{statement}");
        assert_eq!(found, code, "{statement}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(what), "{statement}: {message}");
    }
    // `math.lanes_less` takes two vectors of one type, so nothing else names it.
    for statement in ["let less := v < v.xyz;", "let less := m < m;"] {
        let (_, diagnostics) = statement_run(statement);
        assert!(diagnostics[0]["message"].as_str().is_some_and(|message| !message.contains(';')), "{diagnostics:?}");
    }
}

/// An operator over untyped operands folds exactly, R-261: none is computed in the default type where another is wanted
/// or where a float would round.
#[test]
fn an_untyped_operator_folds_into_the_type_its_place_wants() {
    for statement in [
        "let sum: f64 = 0.1 + 0.2;",
        "let sum := 0.1 + 0.2;",
        "let third: f32 = 1.0 / 3.0;",
        "let half: f64 = 7 / 2.0;",
        "let large: s64 = 100000 * 100000;",
        "let scaled := k * (1 + 2);",
        "let scaled := v * (1 + 2);",
        "let built: f32x2 = .{ 1 + 1, 2 };",
        "let negative: f32 = -(-1.5);",
        "let converted := s64.(1 + 2);",
        "let sum := 1 + 2 * 3;",
        "let sum: s32 = (1 + 2) * 3;",
        "let kept := s32.(1 + 2);",
        "let truth := 1 + 1 == 2;",
        "let truth: b8 = 0.1 + 0.2 == 0.3;",
        "let both := (1 < 2) == (3 < 4);",
        "let whole: u64 = 1.5 * 2;",
    ] {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (0, 0), "{statement}: {diagnostics:?}");
    }
    for (statement, message) in [
        ("let byte: u8 = 255 + 1;", "`256` is out of the range of `u8`"),
        ("let none := 1 / 0;", "`/` by zero"),
        ("let none := 1 % 0;", "`%` by zero"),
        ("let rest := 1.5 % 2;", "`%` over untyped numbers takes integers"),
        ("let half: u32 = 7 / 2.0;", "`7/2` is no value of `u32`, whose nearest values are 3 and 4"),
        ("let truth: u32 = 1 < 2;", "expected `u32`, found `b8`"),
    ] {
        let (code, diagnostics) = statement_run(statement);
        assert_eq!((code, diagnostics.len()), (1, 1), "{statement}: {diagnostics:?}");
        let found = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(found.contains(message), "{statement}: {found}");
    }
}

/// The operand that never returns may be a lane or a vector, so the sum is `noreturn`, R-061.
#[test]
fn a_vector_beside_a_call_that_never_returns_is_noreturn() {
    let (code, diagnostics) = statement_run("let never: u8 = v + fail();");
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

const VECTORS_VALID: &str = "scope main;

const math := scope \"std/math\";

const unsigned_lanes := fn(a: u32x4, b: u32x4) -> u32x4 {
    let quotient := a / b;
    let remainder := a % b;
    let mixed := (a & b) | (a ^ ~b);
    let wrapped := a +% b -% b *% b;
    return quotient + remainder + mixed + wrapped + 2 * a + a * 2;
};

const signed_lanes := fn(a: s32x4, b: s32x4, wide: f64x8, bytes: u8x64, words: s16x32, floats: f32x16) -> b8 {
    let sum := a * b - a + -b;
    let quotient := math.div_truncate(a, b);
    let halves := wide / wide * 0.5;
    return sum == quotient and halves == wide and bytes == bytes and words != words and floats == floats;
};

const swizzled := fn(position: f32x4, target: f32x2) -> f32x4 {
    let mut moved := position;
    moved.xy = target;
    moved.w += 1;
    moved[2] = position.x;
    let byte_index: u8 = 1;
    let signed_index: s32 = 2;
    moved[byte_index] += moved[signed_index];
    let reversed: f32x4 = moved.wzyx;
    let spread: f32x3 = position.xxx;
    return .{ reversed.xy + spread.yz, target };
};

const matrices := fn(m: f32x4x4, n: f32x4x4, v: f32x4, k: f32) -> f32x4 {
    let product := m * n + m - n;
    let scaled := product * k;
    let column: f32x4 = scaled[1];
    let entry: f32 = scaled[1][2];
    let row := v * m;
    return m * v + row + column * entry;
};

const compared := fn(m: f64x3x3, n: f64x3x3) -> b8 {
    let built: f32x2x2 = .{ .{ 1, 2 }, .{ 3, 4 } };
    let flat: f32x2x2 = .{ 1, 2, 3, 4 };
    return (m == n or m != n) and built == flat;
};
";

/// Each source does one thing R-045 leaves a vector or matrix without.
const VECTORS_INVALID: &[(&str, &str)] = &[
    ("scope main;\n\nconst divided := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a / b;\n};\n", "return a / b;"),
    ("scope main;\n\nconst remainder := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a % b;\n};\n", "return a % b;"),
    ("scope main;\n\nconst masked := fn(f: f32x4) -> f32x4 {\n    return f & f;\n};\n", "return f & f;"),
    ("scope main;\n\nconst masked := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a & b;\n};\n", "return a & b;"),
    ("scope main;\n\nconst merged := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a | b;\n};\n", "return a | b;"),
    ("scope main;\n\nconst toggled := fn(a: s32x4, b: s32x4) -> s32x4 {\n    return a ^ b;\n};\n", "return a ^ b;"),
    ("scope main;\n\nconst inverted := fn(a: s32x4) -> s32x4 {\n    return ~a;\n};\n", "return ~a;"),
    ("scope main;\n\nconst remainder := fn(f: f32x4) -> f32x4 {\n    return f % f;\n};\n", "return f % f;"),
    (
        "scope main;\n\nconst widened := fn(narrow: u16x4, wide: u32x4) -> u32x4 {\n    return narrow + wide;\n};\n",
        "return narrow + wide;",
    ),
    (
        "scope main;\n\nconst counted := fn(pair: f32x2, triple: f32x3) -> f32x3 {\n    return pair * triple;\n};\n",
        "return pair * triple;",
    ),
    (
        "scope main;\n\nconst repeated := fn(position: f32x4, target: f32x2) -> f32x4 {\n    let mut moved := position;\n    moved.xx = target;\n    return moved;\n};\n",
        "moved.xx = target;",
    ),
    (
        "scope main;\n\nconst addressed := fn(position: f32x4) -> b8 {\n    let pointer := &position.x;\n    return position.x == position.y;\n};\n",
        "let pointer := &position.x;",
    ),
    (
        "scope main;\n\nconst indexed := fn(position: f32x4) -> b8 {\n    let pointer := &position[1];\n    return position.x == position.y;\n};\n",
        "let pointer := &position[1];",
    ),
    (
        "scope main;\n\nconst columned := fn(m: f32x2x2) -> b8 {\n    let pointer := &m[1];\n    return m == m;\n};\n",
        "let pointer := &m[1];",
    ),
    (
        "scope main;\n\nconst colored := fn(position: f32x4) -> f32x3 {\n    let color: f32x3 = position.rgb;\n    return color;\n};\n",
        "let color: f32x3 = position.rgb;",
    ),
    (
        "scope main;\n\nconst textured := fn(position: f32x4) -> f32x2 {\n    let texture: f32x2 = position.st;\n    return texture;\n};\n",
        "let texture: f32x2 = position.st;",
    ),
    (
        "scope main;\n\nconst five := fn(position: f32x4) -> f32x4 {\n    let spread := position.xyzwx;\n    return spread;\n};\n",
        "let spread := position.xyzwx;",
    ),
    (
        "scope main;\n\nconst too_wide := fn(lanes: u8x128) -> b8 {\n    return lanes == lanes;\n};\n",
        "const too_wide := fn(lanes: u8x128) -> b8 {",
    ),
    (
        "scope main;\n\nconst single := fn(lane: u32x1) -> b8 {\n    return lane == lane;\n};\n",
        "const single := fn(lane: u32x1) -> b8 {",
    ),
    (
        "scope main;\n\nconst integral := fn(m: u32x4x4) -> b8 {\n    return m == m;\n};\n",
        "const integral := fn(m: u32x4x4) -> b8 {",
    ),
    (
        "scope main;\n\nconst oblong := fn(m: f32x2x3) -> b8 {\n    return m == m;\n};\n",
        "const oblong := fn(m: f32x2x3) -> b8 {",
    ),
    (
        "scope main;\n\nconst divided := fn(m: f32x4x4, n: f32x4x4) -> f32x4x4 {\n    return m / n;\n};\n",
        "return m / n;",
    ),
    ("scope main;\n\nconst ordered := fn(m: f32x4x4, n: f32x4x4) -> b8 {\n    return m < n;\n};\n", "return m < n;"),
];

#[test]
fn r045_vector_and_matrix_operators_follow_the_lane_type() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, VECTORS_VALID, "R-045's operators, swizzles, lane places, literals and matrices check");
    let message = one_error_at(&platform, VECTORS_INVALID[0].0, VECTORS_INVALID[0].1);
    assert!(message.contains("math.div_truncate"), "a signed vector `/` names math.div_truncate: {message}");
    for (source, marker) in &VECTORS_INVALID[1..] {
        one_error_at(&platform, source, marker);
    }
}

const PLAIN_VALID: &str = "scope main;

const meta := scope \"std/meta\";

const Holder := struct {
    lanes: f32x3;
};

const viewed := fn(holder: Holder, matrix: f32x3x3, wide: f64x3x3) -> u64 {
    let held := holder;
    let columns := matrix;
    let wide_columns := wide;
    let held_bytes := meta.bytes(&held);
    let column_bytes := meta.bytes(&columns);
    let wide_bytes := meta.bytes(&wide_columns);
    return held_bytes.count + column_bytes.count + wide_bytes.count;
};
";

/// A struct with a `b8` field beside its vector is not `Plain`, R-331, so its bytes cannot be viewed.
const PLAIN_INVALID: &str = "scope main;

const meta := scope \"std/meta\";

const Flagged := struct {
    lanes: f32x3;
    flag: b8;
};

const viewed := fn(flagged: Flagged) -> u64 {
    let held := flagged;
    let bytes := meta.bytes(&held);
    return bytes.count;
};
";

#[test]
fn r045_a_struct_holding_a_three_lane_vector_and_a_matrix_are_plain() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, PLAIN_VALID, "a struct holding an f32x3, an f32x3x3 and an f64x3x3 are Plain");
    one_error_at(&platform, PLAIN_INVALID, "let bytes := meta.bytes(&held);");
}
