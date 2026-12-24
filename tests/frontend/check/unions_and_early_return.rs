//! Values that become a union, R-120, R-253, and the early return of a postfix `!` or `?`, R-036.

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};
use super::places::structs_nested;

const DECLARED: &str = "scope main;

const Failure := union { empty; too_long: u64; };
const Wide := union { @implicit small: u16; @implicit large: u32; };
const Outer := union { @implicit inner: Wide; };
const Plain := struct { count: u32; };
const failing := fn(count: u32) -> Result(u32, union { empty; }) { return count; };
const both := fn(count: u32) -> Result(u32, union { empty; full: u8; }) { return count; };
const always := fn(count: u32) -> Result(u32, noreturn) { return count; };
const small := fn(count: u32) -> Result(u32, u8) { return count; };
const half := fn(count: u32) -> ?u32 { return count / 2; };
";

/// The code and message of each diagnostic of `source` after `DECLARED`.
fn found(source: &str) -> Vec<(String, String)> {
    let source = format!("{DECLARED}\n{source}\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code == 0, diagnostics.is_empty(), "{source}: {diagnostics:?}");
    let codes = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code);
    codes.zip(diagnostics.iter().map(|found| found["message"].as_str().unwrap_or_default().to_owned())).collect()
}

fn checks(source: &str) {
    assert_eq!(found(source), [], "{source}");
}

/// `source` has one error of `code` whose message holds `part`.
fn refuses(source: &str, code: &str, part: &str) {
    let found = found(source);
    assert!(matches!(&found[..], [(given, message)] if given == code && message.contains(part)), "{source}: {found:?}");
}

#[test]
fn a_value_wraps_into_the_implicit_variant_that_carries_it() {
    for source in [
        "const f := fn(x: u32) -> ?u32 { return x; };",
        "const f := fn(x: u8) -> ?u32 { return x; };",
        "const f := fn(x: u16) -> Outer { return x; };",
        "const f := fn() -> ?s32 { return -5; };",
        "const f := fn() -> ?b8 { return true; };",
        "const f := fn() -> ?String { return \"a\"; };",
        "const f := fn() -> ?Plain { return .{ count = 3 }; };",
        "const f := fn() -> Result(?u32, Failure) { return 3; };",
        "const f := fn() -> Result(?u32, Failure) { return .none; };",
        "const f := fn(x: ?u8) -> ?u32 { return x; };",
        "const f := fn(x: Result(u8, noreturn)) -> Result(u32, noreturn) { return x; };",
        "const g := fn(x: ?u32) {};
         const f := fn(x: u32) { g(x); g(3); let y: ?u32 = x; let mut z: ?u32 = .none; z = x; };",
        "const g := fn(x: ?$T, y: T) -> T { return y; };\nconst f := fn(x: u32) -> u32 { return g(x, x); };",
    ] {
        checks(source);
    }
}

#[test]
fn a_value_two_implicit_variants_would_take_is_one_error_naming_both() {
    for source in [
        "const f := fn(x: u8) -> Wide { return x; };",
        "const f := fn(x: u8) -> Outer { return x; };",
        "const f := fn() -> Wide { return 5; };",
    ] {
        refuses(source, "N0018", "becomes `.small`, a `u16`, or `.large`, a `u32`");
    }
}

#[test]
fn an_optional_of_an_optional_takes_its_payload_exactly_and_no_conversion_of_two_values() {
    checks("const f := fn(x: ?u32) -> ??u32 { return x; };");
    refuses(
        "const f := fn(x: ?u8) -> ??u32 { return x; };",
        "N0018",
        "two ways, which keep `.none` or put it in `.some`",
    );
}

#[test]
fn a_parameter_two_implicit_variants_would_bind_is_one_error_naming_both() {
    let generic = "const Choice := union(T: type) { @implicit first: T; @implicit second: *T; };\n\
                   const taken := fn(value: Choice($T)) {};\n";
    checks(&format!("{generic}const f := fn(x: u32) {{ taken(x); }};"));
    refuses(
        &format!("{generic}const f := fn(x: *u32) {{ taken(x); }};"),
        "N0018",
        "through `.first` and through `.second`",
    );
}

#[test]
fn a_union_in_place_is_one_type_in_any_order_and_widens_by_its_variants() {
    checks("const f := fn(x: *union { b; a; }) -> *union { a; b; } { return x; };");
    checks("const f := fn(x: union { a; b; }) -> union { c; b; a; } { return x; };");
    checks("const f := fn(x: Failure) -> union { empty; more; too_long: u64; } { return x; };");
    checks("const f := fn(x: Result(u8, union { a; })) -> Result(u32, union { a; b; }) { return x; };");
    refuses("const f := fn(x: *union { a; }) -> *union { a; b; } { return x; };", "N0009", "found `*union { a; }`");
    refuses("const f := fn(x: union { a: u8; }) -> union { a: u32; b; } { return x; };", "N0009", "a: u32; b;");
    refuses(
        "const Other := union { empty; too_long: u64; };\nconst f := fn(x: Failure) -> Other { return x; };",
        "N0009",
        "`Other`",
    );
    refuses("const f := fn(x: union { a; a; }) {};", "N0030", "already has a `a`");
}

#[test]
fn a_switch_over_an_error_union_takes_no_written_wildcard() {
    refuses("const f := fn(x: union { a; b; }) { switch x { case .a {} case _ {} } };", "N0037", "names every variant");
    checks("const f := fn(x: union { a; b; }) { if let .a := x {} };");
}

#[test]
fn a_postfix_operator_goes_on_with_the_value_or_returns_its_residual() {
    for source in [
        "const f := fn() -> Result(u32, union { full: u8; other; empty; }) { return both(3)! + 1; };",
        "const f := fn() -> Result(u32, Failure) { return failing(3)!; };",
        "const f := fn() -> ?u32 { return failing(3)?; };",
        "const f := fn() -> ?u32 { return half(half(8)?)? + 1; };",
        "const f := fn() -> u32 { return always(3)! * 2; };",
        "const f := fn() { let x := always(3)!; };",
        "const f := fn() -> Result(void, Failure) { if true { failing(3)!; } };",
        "const Own := struct { count: u32; };\n\
         const Own.(_!) := fn(own: Own) -> Branch(u32, String) { return .stop(\"no\"); };\n\
         const Own.from_residual := fn(reason: String) -> Own { return .{ count = 0 }; };\n\
         const f := fn(own: Own) -> Own { let n := own!; return .{ count = n }; };",
    ] {
        checks(source);
    }
}

#[test]
fn a_postfix_operator_its_function_cannot_return_from_is_one_error() {
    for (source, code, part) in [
        ("const f := fn(x: u32) -> ?u32 { return x!; };", "N0015", "`u32` has no postfix operator `(_!)`"),
        ("const f := fn() -> Result(u32, u8) { return small(3)! * 2; };", "N0012", "which `u8` does not meet"),
        ("const f := fn() -> ?u32 { return failing(3)!; };", "N0016", "`Option(u32)` does not accept"),
        ("const f := fn() { let x := failing(3)!; };", "N0016", "`void` does not accept"),
        ("const f := fn() -> Result(u32, union { empty; }) { return both(3)!; };", "N0016", "does not list: `full`"),
        ("const f := fn() -> Result(u32, Failure) { return half(3)?; };", "N0016", "with `void`"),
        ("const f := fn() -> Result(void, Failure) { defer { failing(1)!; } };", "N0038", "deferred statement"),
    ] {
        refuses(source, code, part);
    }
}

/// `Propagating` as `std/error` writes it, but for the call's site.
const PROPAGATING: &str = "const Propagating := struct {};
const Propagating.propagated: fn(failure: *mut Self);
const Propagating.induced := fn(failure: *mut $U) requires meta.kind(U) is .union {};
const Report := struct { code: u8; };
const Report.propagated := fn(failure: *mut Report) {};
const Silent := struct { code: u8; };
const Silent.propagated := fn(failure: *mut Silent, code: u8) {};
const taken := fn(failure: *mut $E) requires E: Propagating {};
";

#[test]
fn a_shape_induced_over_unions_takes_each_union_and_the_types_that_attach_its_function() {
    for error in ["union { empty; }", "union { full: u8; }", "Failure", "noreturn", "Report"] {
        checks(&format!("{PROPAGATING}const f := fn(failure: *mut {error}) {{ taken(failure); }};"));
    }
    for error in ["u8", "Plain", "Silent"] {
        let source = format!("{PROPAGATING}const f := fn(failure: *mut {error}) {{ taken(failure); }};");
        refuses(&source, "N0012", &format!("requires `E: Propagating`, which `{error}` does not meet"));
    }
}

#[test]
fn a_function_ends_in_success_only_where_its_value_is_void() {
    checks("const f := fn() -> Result(void, Failure) {};");
    refuses("const f := fn() -> Result(u32, Failure) {};", "N0016", "ends without `return`");
}

#[test]
fn a_type_that_holds_itself_through_a_union_in_place_or_an_optional_is_one_error() {
    for held in ["union { again: Held; none; }", "?Held", "??Held", "Held[2]"] {
        refuses(&format!("const Held := struct {{ part: {held}; }};"), "N0041", "`Held` needs itself");
    }
    for held in [
        "const Held := struct { part: Option(Held); };",
        "const Held := struct { part: Result(u8, union { again: Held; }); };",
        "const Held := union { part: Result(Held, union { e; }); none; };",
        "const Held := union { @implicit part: ?Held; none; };",
        "const Held := union { @implicit part: Held; none; };",
        "const Box := struct(T: type) { value: T; };
         const Held := struct { part: union { full: Box(Held); none; }; };",
        "const Held := struct(T: type) { part: union { full: Held(T); none; }; };",
    ] {
        refuses(held, "N0041", "`Held` needs itself");
    }
    for free in [
        "const Held := struct { part: union { again: *Held; none; }; };",
        "const Link := struct(T: type) { to: *T; };\nconst Held := struct { part: Link(Held); };",
    ] {
        checks(free);
    }
}

#[test]
fn a_value_of_one_payload_exactly_takes_that_variant_past_a_nested_one() {
    checks(
        "const In := union { @implicit s: u16; r; };
         const A := union { @implicit p: In; @implicit q: u16; };
         const f := fn(x: u16) -> A { return x; };",
    );
    checks("const A := union { @implicit p: *u8; @implicit q: ?*u8; };\nconst f := fn(x: *u8) -> A { return x; };");
    let method = "const S := struct { n: u8; };\nconst S.put := fn(s: *S, v: ?u32) -> u8 { return 1; };\n\
                  const S.put := fn(s: *S, v: u32) -> u32 { return v; };\n";
    checks(&format!("{method}const f := fn(s: *S, x: u32) -> u32 {{ return s.put(x); }};"));
}

#[test]
fn an_untyped_number_takes_the_implicit_variant_that_holds_it() {
    for (payloads, value) in [
        (["s32", "f64"], "1.5"),
        (["u8", "f64"], "1.5"),
        (["s32", "s64"], "5000000000"),
        (["u32", "s64"], "-5"),
        (["u8", "u32"], "300"),
        (["s32", "s64"], "5"),
    ] {
        let [first, second] = payloads;
        let union = format!("const A := union {{ @implicit a: {first}; @implicit b: {second}; }};");
        checks(&format!("{union}\nconst f := fn() -> A {{ return {value}; }};"));
    }
    refuses("const f := fn() -> ?u8 { return 300; };", "N0010", "`300`");
}

#[test]
fn a_struct_literal_takes_the_implicit_variant_whose_fields_it_names() {
    let named = "const P := struct { a: u8; };\nconst Q := struct { b: u8; };\n\
                 const A := union { @implicit p: P; @implicit q: Q; };\n";
    checks(&format!("{named}const f := fn() -> A {{ return .{{ b = 3 }}; }};"));
    checks("const f := fn() -> Result(void, Failure) { return .{}; };");
    let list = "const P := struct { x: u8; };\nconst N := union { @implicit p: P; @implicit q: u32[2]; };\n";
    checks(&format!("{list}const f := fn(a: u32, b: u32) -> N {{ return .{{ a, b }}; }};"));
    checks(&format!("{list}const f := fn() -> N {{ return .{{ 1, 2 }}; }};"));
    checks(&format!("{list}const f := fn() -> N {{ return .{{ x = 1 }}; }};"));
    checks(&format!("{list}const f := fn(x: u8) -> N {{ return .{{ x }}; }};"));
    let lacking = "const P := struct { a: u8; };\nconst Q := struct { a: u8; b: u8; };\n\
                   const A := union { @implicit p: P; @implicit q: Q; };\n";
    checks(&format!("{lacking}const f := fn() -> A {{ return .{{ a = 3 }}; }};"));
    let defaulted = lacking.replace("b: u8;", "b: u8 = 1;");
    refuses(&format!("{defaulted}const f := fn() -> A {{ return .{{ a = 3 }}; }};"), "N0018", "`.p`, a `P`, or `.q`");
}

#[test]
fn an_error_a_const_names_widens_by_its_variants_and_a_value_of_it_does_not() {
    let named = "const A := union { x; y: u8; };
                 const B := union { y: u8; x; z; };
                 const C := union { y: u64; x; };
                 const a := fn() -> Result(u8, A) { return 1; };\n";
    checks(&format!("{named}const b := fn() -> Result(u8, B) {{ return a()!; }};"));
    checks(&format!("{named}const b := fn() -> Result(u32, B) {{ return a(); }};"));
    refuses(&format!("{named}const b := fn(x: A) -> B {{ return x; }};"), "N0009", "expected `B`");
    let other = format!("{named}const b := fn() -> Result(u8, C) {{ return a()!; }};");
    refuses(&other, "N0016", "`y` with a `u8`, listed with a `u64`");
}

#[test]
fn an_infix_bang_between_types_is_one_error_that_names_result() {
    refuses("const f := fn() -> u8 ! u8 { return 3; };", "N0015", "infix operator `!`");
}

#[test]
fn types_nested_deep_convert_in_a_time_that_does_not_double_with_each_level() {
    const FEW: &str = "Result(u8, union { a; })";
    const MORE: &str = "Result(u8, union { a; b; })";
    let nested = |payload: &str| (0..40).fold(payload.to_owned(), |inner, _| format!("Result({inner}, Failure)"));
    checks(&format!("const f := fn(x: {}) -> {} {{ return x; }};", nested(FEW), nested(MORE)));
    let optional = |payload: &str| format!("{}{payload}", "?".repeat(40));
    checks(&format!("const f := fn(x: {}) -> {} {{ return x; }};", optional(FEW), optional(MORE)));
    let twice = "const A := union { @implicit x: A; @implicit y: A; };\nconst f := fn() { let a: A = 3; };";
    refuses(twice, "N0041", "`A` needs itself");
    refuses(
        "const A := union { @implicit x: A; @implicit y: u8; };
         const S := struct { n: u8; };
         const S.put := fn(s: *S, a: A) {};
         const S.put := fn(s: *S, a: String) {};
         const f := fn(s: *S) { s.put(\"a\"); };",
        "N0041",
        "`A` needs itself",
    );
    refuses(
        "const A := union { @implicit x: A; @implicit y: u8; };
         const S := struct { n: u8; };
         const S.put := fn(s: *S, a: A) {};
         const f := fn(s: *S) { s.put(\"a\"); };",
        "N0041",
        "`A` needs itself",
    );
    refuses(
        "const A := union { @implicit x: A; @implicit y: u8; };\nconst f := fn(x: u8) -> A { return x; };",
        "N0041",
        "`A` needs itself",
    );
}

#[test]
fn an_overload_that_takes_its_argument_by_a_wrap_waits_for_the_parameter_choice() {
    for argument in ["s", "3"] {
        let source = format!(
            "scope main;\n\n\
             const f := fn(x: ?u32) -> u8 {{ return 1; }};\n\
             const f := fn(x: String) -> u8 {{ return 2; }};\n\
             const g := fn(s: u32) -> u8 {{ return f({argument}); }};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P2\n"), "{argument}");
    }
}

#[test]
fn a_constant_whose_value_wraps_waits_for_the_signature_that_holds_it() {
    for constant in [
        "const X: ?u32 = 3;",
        "const X: ?String = \"a\";",
        "const X: ?b8 = true;",
        "const X: Result(String, union { a; }) = \"a\";",
        "const Y: u32 = 3;\nconst X: ?u32 = Y;",
        "const Y := 3;\nconst X: ?u32 = Y;",
    ] {
        let source = format!("scope main;\n\n{constant}\n");
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P3\n"), "{constant}");
    }
    refuses("const X: Failure = 3;", "N0009", "expected `Failure`");
}

#[test]
fn a_variant_of_a_union_in_place_is_built_and_passed_by_its_name() {
    checks("const f := fn(count: u32) -> union { empty; full: u32; } { if count == 0 { return .empty; } return .full(count); };");
    checks("const f := fn() -> Result(u64, union { empty; }) { return .error(.empty); };");
    let taking = "const S := struct { n: u8; };\nconst S.put := fn(s: *S, x: union { a; b: u8; }) {};\n\
                  const put := fn(x: union { a; b: u8; }) {};\n";
    checks(&format!("{taking}const f := fn(s: *S) {{ s.put(.a); s.put(.b(3)); put(.a); put(.b(3)); }};"));
    refuses(&format!("{taking}const f := fn() {{ put(.c); }};"), "N0020", "has no variant `c`");
}

#[test]
fn a_failure_in_a_fields_default_is_one_error_since_no_function_returns_it() {
    refuses("const S := struct { a: u32 = failing(3)!; };", "N0016", "a field's default stands in none");
}

#[test]
fn two_successes_at_a_functions_end_are_one_error_where_its_body_ends() {
    let source = "scope main;\n\nconst A := union { @implicit a: void; @implicit b: void; };\n\n\
                  const f := fn() -> A {\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0018".to_owned(), 6)]), "{diagnostics:?}");
}

/// The outermost of 200 structs in a union written in place takes no stack of their number, and of 20,000 is the one
/// error that a struct of them is.
#[test]
fn a_union_in_place_over_deeply_nested_structs_needs_no_stack_of_their_number() {
    for (count, expected) in [(200, 0), (20_000, 1)] {
        let used = format!("\nconst f := fn(value: *union {{ a: T{count}; }}) -> union {{ a: T{count}; }} {{\n    return *value;\n}};\n");
        let source = format!("{}{used}", structs_nested(count, "u64"));
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(diagnostics.len(), expected, "{count}: {diagnostics:?}");
    }
}
