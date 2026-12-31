//! Values that become a union, R-120, and unions written in place, R-253.

use harness::sim::Seed;

use super::super::check::{SOURCE_PATH, check_events, check_run, codes_and_lines, platform_with_std};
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

pub(super) fn checks(source: &str) {
    assert_eq!(found(source), [], "{source}");
}

/// `source` has one error of `code` whose message holds `part`.
pub(super) fn refuses(source: &str, code: &str, part: &str) {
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
    refuses(
        "const f := fn(x: union { a; b; }) { switch x { case .a: {}; case _: {}; } };",
        "N0037",
        "names every variant",
    );
    refuses(
        "const f := fn(x: *union { a; b; }) { switch x { case .a: {}; case _: {}; } };",
        "N0037",
        "names every variant",
    );
    checks("const f := fn(x: union { a; b; }) { if let .a := x {} };");
    checks("const f := fn(x: *union { a; b; }) { if let .a := x {} };");
}

/// `Propagating` as `std/error` writes it, but for the call's site.
const PROPAGATING: &str = "const meta := scope \"std/meta\";
const Propagating := struct {};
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
        let message = format!("requires `E: Propagating`; `{error}` does not meet `Propagating`: missing `propagated`");
        refuses(&source, "N0012", &message);
    }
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
fn a_type_before_a_literal_takes_what_it_takes_as_the_declared_type() {
    let named = "const S := struct { a: u8; };\nconst Maybe := ?S;\n\
                 const A := union { @implicit s: S; @implicit list: u32[2]; none; };\n\
                 const G := union(T: type) { @implicit held: T; none; };\n";
    for literal in [
        "Option(S).{ a = 3 }",
        "Maybe.{ a = 3 }",
        "Local.{ a = 3 }",
        "Result(S, String).{ a = 3 }",
        "Result(u32[2], String).{ 1, 2 }",
        "Option(Slice(*u32)).{ start = &one, count = 1 }",
        "Option(u32[2]).{ 1, 2 }",
        "Option(Option(S)).{ a = 3 }",
        "A.{ a = 3 }",
        "A.{ 1, 2 }",
        "G(S).{ a = 3 }",
    ] {
        checks(&format!("{named}const f := fn() {{ const Local := ?S; let one: u32 = 1; let x := {literal}; }};"));
    }
    refuses(&format!("{named}const f := fn() {{ let x := Maybe.{{ b = 3 }}; }};"), "N0020", "`S` has no field `b`");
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
fn an_overload_takes_its_argument_by_a_wrap_where_none_fits_exactly() {
    for argument in ["s", "3"] {
        let source = format!(
            "scope main;\n\n\
             const f := fn(x: ?u32) -> u8 {{ return 1; }};\n\
             const f := fn(x: String) -> u8 {{ return 2; }};\n\
             const g := fn(s: u32) -> u8 {{ return f({argument}); }};\n"
        );
        checks(&source["scope main;\n\n".len()..]);
    }
}

/// R-120's wraps in the value of a constant, which its own body checks and the interpreter evaluates, R-070; a string's
/// wrap, R-106, and a constant's over another constant among them.
#[test]
fn a_constants_value_wraps_into_the_type_it_declares() {
    for constant in [
        "const X: ?u32 = 3;",
        "const X: ?s32 = -5;",
        "const X: ?String = \"a\";",
        "const X: ?b8 = true;",
        "const X: Result(String, union { a; }) = \"a\";",
        "const Y: u32 = 3;\nconst X: ?u32 = Y;",
        "const Y := 3;\nconst X: ?u32 = Y;",
    ] {
        checks(constant);
    }
    refuses("const X: Failure = 3;", "N0009", "expected `Failure`");
    refuses("const X: ?u32 = \"a\";", "N0009", "found `String`");
    refuses("const X: ?u8 = 300;", "N0010", "`300`");
}

#[test]
fn a_variant_of_a_union_in_place_is_built_and_passed_by_its_name() {
    checks(
        "const f := fn(count: u32) -> union { empty; full: u32; } { if count == 0 { return .empty; } return .full(count); };",
    );
    checks("const f := fn() -> Result(u64, union { empty; }) { return .error(.empty); };");
    let taking = "const S := struct { n: u8; };\nconst S.put := fn(s: *S, x: union { a; b: u8; }) {};\n\
                  const put := fn(x: union { a; b: u8; }) {};\n";
    checks(&format!("{taking}const f := fn(s: *S) {{ s.put(.a); s.put(.b(3)); put(.a); put(.b(3)); }};"));
    refuses(&format!("{taking}const f := fn() {{ put(.c); }};"), "N0020", "has no variant `c`");
}

/// The outermost of 200 structs in a union written in place checks clean, and of 20,000 is the one error that a struct
/// of them is, `NEEDS_MAX`.
#[test]
fn a_union_in_place_over_too_many_nested_structs_is_the_one_error_of_the_structs() {
    for (count, expected) in [(200, 0), (20_000, 1)] {
        let used = format!(
            "\nconst f := fn(value: *union {{ a: T{count}; }}) -> union {{ a: T{count}; }} {{\n    return *value;\n}};\n"
        );
        let source = format!("{}{used}", structs_nested(count, "u64"));
        let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(diagnostics.len(), expected, "{count}: {diagnostics:?}");
    }
}

#[test]
fn an_optional_pointer_is_one_pointer_and_every_other_optional_has_a_tag() {
    let source = "scope main;\n\nconst Sizes := struct { value: u32; };\n\
                  const A := struct { it: ?*u32; };\nconst B := struct { it: ?*mut ?*u32; };\n\
                  const C := struct { it: ?fn() -> u32; };\nconst D := struct { it: ??*u32; };\n\
                  const List := struct { value: u32; next: ?*List; };\n";
    let platform = platform_with_std(Seed(0));
    let (_, code, events) = check_events(&platform, source.as_bytes(), &["-compiler_dump", "check"]);
    assert_eq!(code, 0, "{events:?}");
    let size = |name: &str| {
        let event = events.iter().find(|event| event["path"] == SOURCE_PATH && event["name"] == name);
        event.unwrap_or_else(|| panic!("`{name}` has its event"))["layout"]["size"].clone()
    };
    assert_eq!([size("A"), size("B"), size("C"), size("D"), size("List")], [8, 8, 24, 16, 16]);
}

#[test]
fn an_optional_pointer_is_tested_by_pattern_and_never_read_as_a_pointer() {
    checks("const f := fn(p: *mut u32) -> ?*u32 { return p; };");
    checks("const f := fn(p: ?*mut u32) -> ?*u32 { return p; };");
    checks("const meta := scope \"std/meta\";\nconst f := fn() -> u64 { return meta.size_of(?*mut u32); };");
    refuses("const f := fn(p: ?*u32) -> *u32 { return p; };", "N0009", "expected `*u32`");
    refuses("const f := fn() -> *u32 { return .none; };", "N0009", "found the variant `.none`");
    refuses("const f := fn(p: ?*u32) -> u32 { return *p; };", "N0015", "is none");
}

#[test]
fn an_optional_pointer_beside_none_has_no_operator_on_either_side() {
    let same = "takes `Option(*u32)` and `Option(*u32)`";
    refuses("const f := fn(p: ?*u32) -> b8 { return p == .none; };", "N0015", same);
    refuses("const f := fn(p: ?*u32) -> b8 { return .none != p; };", "N0015", same);
    refuses("const f := fn(p: ?*u32) -> b8 { return p == (.none); };", "N0015", same);
    let source = "scope main;\n\nconst f := fn(p: ?*u32) -> b8 { return p == .none; };\n";
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let help = &diagnostics[0]["notes"][0];
    assert_eq!(help["kind"], "help");
    assert!(help["text"].as_str().is_some_and(|text| text.contains("`case .none`")), "{help}");
}
