//! Vectors and matrices, R-045: what their literals, lanes and operators take, and what each refusal says.

use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};

/// The code, exit code and diagnostics of a function holding `statement` over vectors, a matrix and scalars.
fn statement_run(statement: &str) -> (u8, Vec<serde_json::Value>) {
    let source = format!(
        "scope main;\n\nconst fail := fn() -> noreturn {{\n    loop {{}}\n}};\n\nconst f := fn(v: f32x4, pair: f32x2, s: s32x4, m: f32x3x3, k: f32, wide: f64, at: u8) {{\n    \
         let mut moved := v;\n    {statement}\n}};\n"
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
        assert_eq!(*line, 9, "{statement}");
        assert_eq!(found, code, "{statement}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains(what), "{statement}: {message}");
    }
}
