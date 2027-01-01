//! Vectors and matrices, R-045: what their literals, lanes and operators take, and what each refusal says.

use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};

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

/// The operand that never returns leaves the choice of the operator to the other, which no phase does yet.
#[test]
fn a_vector_beside_a_call_that_never_returns_waits() {
    let (code, diagnostics) = statement_run("let never := v + fail();");
    assert_eq!((code, diagnostics.len()), (2, 0), "{diagnostics:?}");
}
