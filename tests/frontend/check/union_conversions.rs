//! Values that become a union, R-120, and unions written in place, R-253.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{
    SOURCE_PATH, algebraic_checks_clean, algebraic_one_error, algebraic_reports, check_events, check_run,
    codes_and_lines, platform_with_std, program_run,
};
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

/// A pointer is read where a union that carries what it points to is wanted, R-283, unless a variant carries the pointer.
#[test]
fn a_pointer_is_read_into_the_implicit_variant_that_carries_its_value() {
    for source in [
        "const f := fn(x: *u32) -> ?u32 { return x; };",
        "const f := fn(x: *mut u8) -> Result(?u32, Failure) { return x; };",
        "const f := fn(x: *?u8) -> ?u32 { return x; };",
        "const f := fn(x: *u32) -> ?*u32 { return x; };",
        "const Either := union { @implicit at: *u32; @implicit value: u32; };
         const f := fn(x: *u32) -> Either { return x; };",
    ] {
        checks(source);
    }
    refuses(
        "const Either := union { @implicit at: ?*u32; @implicit value: ?u32; };
         const f := fn(x: *u32) -> Either { return x; };",
        "N0018",
        "becomes `.at`, a `Option(*u32)`, or `.value`, a `Option(u32)`,",
    );
    refuses("const f := fn(x: *?u8) -> ??u32 { return x; };", "N0018", "two ways");
    refuses("const f := fn(x: *u64) -> ?u32 { return x; };", "N0009", "expected `Option(u32)`, found `*u64`");
    refuses("const f := fn(x: **u32) -> ?u32 { return x; };", "N0009", "expected `Option(u32)`, found `**u32`");
    refuses("const f := fn(x: **mut u32) -> *u32 { return x; };", "N0009", "expected `*u32`, found `**mut u32`");
    // Each of the two takes one conversion, so none is the better one, R-186.
    let two = "const g := fn(x: ?u32) {};\nconst g := fn(x: ?*u32) {};\n";
    refuses(&format!("{two}const f := fn(p: *u32) {{ g(p); }};"), "N0018", "2 overloads take this call");
    let source = "scope main;
const io := scope \"std/io\";
const E := enum { bad; };
const some := fn(v: ?u32) -> u32 { return switch v { case .some(x): x; case .none: 0; }; };
const some8 := fn(p: *u8) -> ?u32 { return p; };
const res := fn(p: *mut u32) -> Result(u32, E) { return p; };
const deep := fn(p: *u32) -> Result(?u32, E) { return p; };
const uni := fn(p: *?u8) -> ?u32 { return p; };
const ptr := fn(p: *u32) -> *u32 { return p; };
const same := fn(a: $T, b: ?T) -> ?T { return b; };
const main := fn() {
    let v: u32 = 7;
    let b: u8 = 9;
    let mut m: u32 = 11;
    let o: ?u8 = 13;
    if some(&v) == 7 { io.println(\"argument\"); }
    if some(some8(&b)) == 9 { io.println(\"widened\"); }
    switch res(&mut m) { case .value(11): io.println(\"result\"); case _: {}; }
    switch deep(&v) { case .value(.some(7)): io.println(\"deep\"); case _: {}; }
    if some(uni(&o)) == 13 { io.println(\"rebuilt\"); }
    if some(ptr(&v)) == 7 { io.println(\"call\"); }
    if some(same(v, &v)) == 7 { io.println(\"bound\"); }
    let mut l: ?u32 = .none;
    l = &v;
    m = 3;
    if some(l) == 7 { io.println(\"assigned\"); }
};
";
    let run = program_run("pointer_read_into_union", source);
    let expected = "argument\nwidened\nresult\ndeep\nrebuilt\ncall\nbound\nassigned\n";
    assert_eq!((run.code, run.stdout.as_str()), (0, expected), "{}", run.stderr);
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

#[test]
fn r213_anonymous_union_is_structural_and_holds_a_trace_handle() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Exhausted := union {
    out_of_memory;
};

const flip := fn(up: b8) -> union { beta; alpha; } {
    if up {
        return .alpha;
    }
    return .beta;
};

const reserve := fn(count: u32) -> Result(u32, union { full; out_of_memory; }) {
    if count > 8 {
        let failure: Exhausted = .out_of_memory;
        return .error(failure);
    }
    return .value(count);
};

const main := fn() {
    let turned: union { alpha; beta; } = flip(true);
    report(turned is .alpha, "two anonymous unions with the same variants are one type");
    report(reserve(9) is .error(.out_of_memory), "a const-bound union converts by variant name");
    report(reserve(3) is .value(3), "the value passes");
    report(meta.is_structural(union { full; }), "an anonymous union is structural");
    report(not meta.is_structural(Exhausted), "a const-bound union is nominal");
};
"#;
    algebraic_reports(
        "r213_anonymous_unions",
        source,
        &[
            "two anonymous unions with the same variants are one type",
            "a const-bound union converts by variant name",
            "the value passes",
            "an anonymous union is structural",
            "a const-bound union is nominal",
        ],
    );
    let structural = "scope main;

const meta := scope \"std/meta\";
const error := scope \"std/error\";

const trace_of := fn(failure: *union { full; }) -> error.Trace {
    return meta.trace(failure);
};

const trace_moved := fn(failure: *mut union { full; }, trace: error.Trace) {
    meta.trace_set(failure, trace);
};
";
    algebraic_checks_clean(structural, "meta.trace and meta.trace_set over an anonymous union");
    let nominal = "scope main;

const meta := scope \"std/meta\";
const error := scope \"std/error\";

const Exhausted := union {
    out_of_memory;
};

const trace_of := fn(failure: *Exhausted) -> error.Trace {
    return meta.trace(failure);
};
";
    algebraic_one_error(
        nominal,
        Some("meta.trace(failure)"),
        &[],
        "meta.trace over a const-bound union errs at the call",
    );
}

#[test]
fn r214_type_holds_itself_through_a_pointer_or_a_slice() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Expr := union {
    number: s64;
    negate: *Expr;
    add: struct { left: *Expr; right: *Expr; };
};

const evaluate := fn(expression: *Expr) -> s64 {
    return switch *expression {
        case .number(value): { value };
        case .negate(inner): { -evaluate(inner) };
        case .add(.{ left, right }): { evaluate(left) + evaluate(right) };
    };
};

const Tree := struct {
    weight: u32;
    children: Slice(*Tree);
};

const total := fn(tree: *Tree) -> u32 {
    let mut sum: u32 = tree.weight;
    for child in tree.children {
        sum += total(child);
    }
    return sum;
};

const main := fn() {
    let two: Expr = .number(2);
    let five: Expr = .number(5);
    let negated: Expr = .negate(&five);
    let sum: Expr = .add(.{ left = &two, right = &negated });
    report(evaluate(&sum) == -3, "a union holds itself through pointers");
    let leaves: Tree[2] = .{ .{ weight = 2, children = .{} }, .{ weight = 3, children = .{} } };
    let root: Tree = .{ weight = 1, children = leaves[0..2] };
    report(total(&root) == 6, "a struct holds itself through a slice");
};
"#;
    algebraic_reports(
        "r214_recursive_types",
        source,
        &["a union holds itself through pointers", "a struct holds itself through a slice"],
    );
}

#[test]
fn r214_type_holding_itself_by_value_is_an_error_naming_the_cycle() {
    let pointer = "scope main;

const Node := struct {
    value: u32;
    next: ?*Node;
};
";
    algebraic_checks_clean(pointer, "a struct holds itself through an optional pointer");
    let direct = "scope main;

const Node := struct {
    value: u32;
    next: Node;
};
";
    algebraic_one_error(direct, None, &["Node"], "a struct holding itself by value");
    let optional = "scope main;

const Chain := struct {
    value: u32;
    next: ?Chain;
};
";
    algebraic_one_error(optional, None, &["Chain"], "an optional holds its payload by value");
    let mutual = "scope main;

const Branch := struct {
    leaf: Leaf;
};

const Leaf := union {
    end;
    again: Branch;
};
";
    algebraic_one_error(mutual, None, &["Branch", "Leaf"], "a cycle through two types is one error naming both");
}

#[test]
fn r215_generic_and_empty_unions() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

const describe := fn(value: Either(u32, String)) -> String {
    return switch value {
        case .left(_): { "left" };
        case .right(text): { text };
    };
};

const Outcome := union {
    done: u32;
    never: noreturn;
    nothing: union {};
};

const finished := fn(outcome: Outcome) -> u32 {
    return switch outcome {
        case .done(count): { count };
    };
};

const always := fn(count: u32) -> Result(u32, noreturn) {
    return .value(count);
};

const read := fn(result: Result(u32, noreturn)) -> u32 {
    return switch result {
        case .value(count): { count };
    };
};

const doubled := fn(count: u32) -> u32 {
    return always(count)! * 2;
};

const announce := fn(count: u32) {
    let checked := always(count)!;
    report(checked == count, "a void function takes a noreturn residual");
};

const main := fn() {
    report(describe(.left(3)) == "left", "a generic union's first instance variant");
    report(describe(.right("named")) == "named", "a generic union's second instance variant");
    report(finished(.done(4)) == 4, "a noreturn payload and a union {} payload need no arm");
    report(read(always(5)) == 5, "Result(T, noreturn) needs no error arm");
    report(doubled(6) == 12, "! on Result(T, noreturn) is the value whatever the function returns");
    announce(7);
};
"#;
    algebraic_reports(
        "r215_generic_and_empty_unions",
        source,
        &[
            "a generic union's first instance variant",
            "a generic union's second instance variant",
            "a noreturn payload and a union {} payload need no arm",
            "Result(T, noreturn) needs no error arm",
            "! on Result(T, noreturn) is the value whatever the function returns",
            "a void function takes a noreturn residual",
        ],
    );
    let missing = "scope main;

const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

const left_only := fn(value: Either(u32, u8)) -> u32 {
    return switch value {
        case .left(count): { count };
    };
};
";
    algebraic_one_error(missing, Some("switch value"), &["right"], "a generic union's arms cover its variants");
    let empty_payloads = "scope main;

const Outcome := union {
    done: u32;
    never: noreturn;
    nothing: union {};
};

const stop := fn() -> noreturn {
    loop {}
};
";
    algebraic_checks_clean(empty_payloads, "a union with empty payloads declares");
    let never = format!("{empty_payloads}\nconst built := fn() -> Outcome {{\n    return .never(stop());\n}};\n");
    algebraic_one_error(&never, Some(".never(stop())"), &["never"], "a noreturn payload cannot be built");
    let nothing = format!("{empty_payloads}\nconst built := fn() -> Outcome {{\n    return .nothing(stop());\n}};\n");
    algebraic_one_error(&nothing, Some(".nothing(stop())"), &["nothing"], "a union {} payload cannot be built");
}

#[test]
fn r120_implicit_variant_wraps_at_every_site() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Settings := struct {
    port: ?u16;
};

const limit_of := fn(given: b8) -> ?u32 {
    if given {
        return 3;
    }
    return .none;
};

const count_or_zero := fn(bound: ?u32) -> u32 {
    return switch bound {
        case .some(count): { count };
        case .none: { 0 };
    };
};

const halved := fn(count: u32) -> Result(u32, union { odd; }) {
    if count % 2 == 1 {
        return .error(.odd);
    }
    return count / 2;
};

const halved_again := fn(count: u32) -> Result(u32, union { odd; }) {
    return halved(count);
};

const checked := fn(count: u32) -> Result(void, union { zero; }) {
    if count == 0 {
        return .error(.zero);
    }
};

const negative := fn() -> ?s64 {
    return -2;
};

const main := fn() {
    let bound: ?u32 = 3;
    report(bound is .some(3), "an initializer wraps");
    report(count_or_zero(4) == 4, "an argument wraps");
    report(limit_of(true) is .some(3), "a return wraps");
    report(limit_of(false) is .none, "none is written out");
    let mut changed: ?u32 = .none;
    changed = 5;
    report(changed is .some(5), "an assignment wraps");
    let settings: Settings = .{ port = 8080 };
    report(settings.port is .some(8080), "a field of a literal wraps");
    report(bound == 3, "an operand wraps");
    let flag := count_or_zero(bound) == 3;
    let chosen: ?u32 = if flag { 7 } else { .none };
    report(chosen is .some(7), "the expected type reaches the arms of an if");
    let picked: ?u32 = switch flag {
        case true: { 7 };
        case false: { .none };
    };
    report(picked is .some(7), "the expected type reaches the arms of a switch");
    let count: u32 = 9;
    let found := if flag { count } else { .none };
    report(found is .some(9), "a bare none arm takes ?T from the other arms");
    report(halved(8) is .value(4), "return x returns .value(x)");
    report(halved(3) is .error(.odd), "an error is built by name");
    report(halved_again(3) is .error(.odd), "a returned Result passes through unchanged");
    report(checked(1) is .value(_), "the end of a Result(void, E) function returns success");
    report(checked(0) is .error(.zero), "the error still returns");
    report(negative() is .some(-2), "a generic result binds from the payload, then wraps");
};
"#;
    algebraic_reports(
        "r120_wrap_sites",
        source,
        &[
            "an initializer wraps",
            "an argument wraps",
            "a return wraps",
            "none is written out",
            "an assignment wraps",
            "a field of a literal wraps",
            "an operand wraps",
            "the expected type reaches the arms of an if",
            "the expected type reaches the arms of a switch",
            "a bare none arm takes ?T from the other arms",
            "return x returns .value(x)",
            "an error is built by name",
            "a returned Result passes through unchanged",
            "the end of a Result(void, E) function returns success",
            "the error still returns",
            "a generic result binds from the payload, then wraps",
        ],
    );
}

#[test]
fn r120_union_is_built_by_name_except_through_an_implicit_variant() {
    let named = "scope main;

const Shape := union {
    circle: u32;
    point;
};

const made := fn(radius: u32) -> Shape {
    return .circle(radius);
};
";
    algebraic_checks_clean(named, "a union built by its variant");
    let bare = "scope main;

const Shape := union {
    circle: u32;
    point;
};

const made := fn(radius: u32) -> Shape {
    return radius;
};
";
    algebraic_one_error(bare, Some("return radius"), &[], "a variant without @implicit builds only by name");
    let error_bare = "scope main;

const parsed := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .empty;
    }
    return count;
};
";
    algebraic_one_error(error_bare, Some("return .empty"), &[], "an error is always built by name, .error(...)");
    let missing_default = "scope main;

const Settings := struct {
    port: ?u16;
};

const settings := fn() -> Settings {
    return .{};
};
";
    algebraic_one_error(
        missing_default,
        Some("return .{}"),
        &["port"],
        "no optional field defaults to .none unwritten",
    );
    let written_default = "scope main;

const Settings := struct {
    port: ?u16 = .none;
};

const settings := fn() -> Settings {
    return .{};
};
";
    algebraic_checks_clean(written_default, "a field defaults to .none written out");
}

#[test]
fn r120_ambiguous_wrap_is_an_error_at_the_use_naming_both() {
    let declarations = "scope main;

const Measure := union {
    @implicit small: u16;
    @implicit wide: u32;
};

const Outer := union {
    @implicit inner: Measure;
};

const exact := fn(count: u16) -> Measure {
    return count;
};

const nested := fn(count: u32) -> Outer {
    return count;
};
";
    algebraic_checks_clean(declarations, "two implicit variants are no error at the declaration");
    let converted = format!("{declarations}\nconst widened := fn(count: u8) -> Measure {{\n    return count;\n}};\n");
    algebraic_one_error(&converted, Some("return count"), &["small", "wide"], "a u8 converts into both payloads");
    let inner = format!("{declarations}\nconst inner := fn(count: u8) -> Outer {{\n    return count;\n}};\n");
    algebraic_one_error(
        &inner,
        Some("return count"),
        &["small", "wide"],
        "an ambiguous inner wrap names the inner pair",
    );
    let two_ways = "scope main;

const doubled := fn(inner: ?u8) -> ??u32 {
    return inner;
};
";
    algebraic_one_error(
        two_ways,
        Some("return inner"),
        &["none", "some"],
        "?u8 into ??u32 converts two ways with two values, the error naming both",
    );
}

#[test]
fn r120_wrap_chains_outer_first_and_type_parameters_bind_through_the_payload() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Mode := enum u8 {
    none;
    fast;
};

const first_even := fn(count: u32) -> Result(?u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    if count % 2 == 0 {
        return count;
    }
    return .none;
};

const or_default := fn(value: ?$T, fallback: T) -> T {
    return switch value {
        case .some(item): { item };
        case .none: { fallback };
    };
};

const payload_size := fn(given: Result(?$T, union { empty; })) -> u64 {
    return meta.size_of(T);
};

const wrapped_none := fn(given: Result(?$T, union { empty; })) -> b8 {
    return given is .value(.none);
};

const main := fn() {
    report(first_even(4) is .value(.some(4)), "the wrap chains outer first");
    report(first_even(3) is .value(.none), "an inferred literal resolves against the payload when the union has none");
    report(first_even(0) is .error(.empty), "the error is built by name");
    let kept: ?u32 = 6;
    let passed: Result(?u32, union { empty; }) = kept;
    report(passed is .value(.some(6)), "a value of the payload's type wraps once");
    let again: ?u32 = kept;
    report(again is .some(6), "a value of the expected type passes through");
    let present: ?u32 = 5;
    report(or_default(present, 1) == 5, "?$T given a ?u32 binds T = u32 and passes it through");
    let bare: u32 = 6;
    report(or_default(bare, 1) == 6, "?$T given a u32 binds T = u32 and wraps");
    let unset: ?Mode = .none;
    report(unset is .none and not (unset is .some(_)), "none is always the optional's");
    let quick: ?Mode = .fast;
    report(quick is .some(.fast), "a literal the union lacks resolves against the payload");
    report(payload_size(present) == meta.size_of(u32), "Result(?$T, E) given a ?u32 binds T = u32 at the outer payload");
    let absent: ?u32 = .none;
    report(wrapped_none(absent), "the ?u32 wraps once into .value, never as T = ?u32 into .value(.some(...))");
};
"#;
    algebraic_reports(
        "r120_wrap_chain_and_binding",
        source,
        &[
            "the wrap chains outer first",
            "an inferred literal resolves against the payload when the union has none",
            "the error is built by name",
            "a value of the payload's type wraps once",
            "a value of the expected type passes through",
            "?$T given a ?u32 binds T = u32 and passes it through",
            "?$T given a u32 binds T = u32 and wraps",
            "none is always the optional's",
            "a literal the union lacks resolves against the payload",
            "Result(?$T, E) given a ?u32 binds T = u32 at the outer payload",
            "the ?u32 wraps once into .value, never as T = ?u32 into .value(.some(...))",
        ],
    );
}

#[test]
fn r120_type_parameter_binds_by_equality_never_by_conversion() {
    let pick = "scope main;

const pick := fn(first: $T, second: $T) -> T {
    return first;
};

const same := fn(left: u32, right: u32) -> u32 {
    return pick(left, right);
};
";
    algebraic_checks_clean(pick, "two arguments of one type bind $T");
    let mixed =
        format!("{pick}\nconst chosen := fn(small: u8, wide: u32) -> u32 {{\n    return pick(small, wide);\n}};\n");
    algebraic_one_error(&mixed, Some("pick(small, wide)"), &[], "a u8 and a u32 for one $T called by name");
    let constructor = "scope main;

const meta := scope \"std/meta\";

const payload_size := fn(value: $M($A)) -> u64 {
    return meta.size_of(A);
};

const plain := fn(count: u32) -> u64 {
    return payload_size(count);
};
";
    algebraic_one_error(
        constructor,
        Some("payload_size(count)"),
        &["count"],
        "an argument that is no generic instance",
    );
    let written = "scope main;

const tagged := fn(value: $M(u32)) -> b8 {
    return true;
};

const narrow := fn(count: ?u16) -> b8 {
    return tagged(count);
};
";
    algebraic_one_error(
        written,
        Some("tagged(count)"),
        &[],
        "$M(u32) given a ?u16: an argument written out must be equal",
    );
}

#[test]
fn r120_one_of_builds_a_union_of_implicit_variants_named_by_type() {
    let source = r#"scope main;

const io := scope "std/io";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const token_size := fn(token: OneOf(String, s64)) -> u64 {
    return switch token {
        case .String(text): { text.count };
        case .s64(_): { 8 };
    };
};

const main := fn() {
    let word: String = "four";
    let number: s64 = -3;
    report(token_size(word) == 4, "a String wraps into .String");
    report(token_size(number) == 8, "an s64 wraps into .s64");
    let nested: OneOf(s64, OneOf(String, s64)) = number;
    let flat: OneOf(String, s64) = nested;
    report(flat is .s64(-3), "nested OneOfs flatten, repeats and order ignored");
    let named: OneOf(.{ bytes = Slice(*u8), count = u64 }) = word.count;
    report(named is .count(4), "a payload without a plain name takes one in the named form");
};
"#;
    algebraic_reports(
        "r120_one_of",
        source,
        &[
            "a String wraps into .String",
            "an s64 wraps into .s64",
            "nested OneOfs flatten, repeats and order ignored",
            "a payload without a plain name takes one in the named form",
        ],
    );
    let converting = "scope main;

const wide := fn(value: OneOf(u32, u64)) -> b8 {
    return value is .u32(_);
};
";
    algebraic_one_error(converting, Some("OneOf(u32, u64)"), &[], "a payload that converts into another");
    let asserted = "scope main;

const text_of := fn(token: OneOf(String, s64)) -> String {
    return token as String;
};
";
    algebraic_one_error(asserted, Some("token as String"), &[], "a OneOf is narrowed by patterns, never by as");
    let generic = "scope main;

const either := fn(value: OneOf($T, String)) -> b8 {
    return value is .String(_);
};
";
    algebraic_one_error(generic, Some("OneOf($T, String)"), &[], "a $T inside a OneOf parameter");
    let shared = "scope main;

const counted := fn(value: OneOf(u32, OneOf(.{ u32 = String }))) -> b8 {
    return value is .u32(_);
};
";
    algebraic_one_error(
        shared,
        Some("OneOf(u32, OneOf("),
        &["u32"],
        "two payloads sharing a name once the nested OneOf flattens",
    );
}

#[test]
fn r214_tree_in_an_arena_clones_deep_into_another_arena() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";
const arena := scope "std/arena";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Expr := struct {
    value: s64 = 0;
    operands: Slice(*mut Expr) = .{};
};

const total := fn(tree: *Expr) -> s64 {
    let mut sum: s64 = tree.value;
    for operand in tree.operands {
        sum += total(operand);
    }
    return sum;
};

const tree_build := fn(memory: *mut arena.Arena) -> Result(Expr, arena.OutOfMemory) {
    let leaves := memory.push_slice(Expr, 2)!;
    leaves[0].value = 2;
    leaves[1].value = 5;
    return .{ value = 1, operands = leaves };
};

const Copies := struct {
    copied: s64;
    original: s64;
    separate: b8;
};

const copies_made := fn() -> Result(Copies, arena.OutOfMemory) {
    let mut first := arena.Arena.create(.{ capacity_bytes = 65536 })!;
    let mut second := arena.Arena.create(.{ capacity_bytes = 65536 })!;
    let tree := tree_build(&mut first)!;
    let copied := meta.clone_deep(tree, &mut second)!;
    tree.operands[0].value = 100;
    tree.operands[1].value = 100;
    let separate := not meta.same(&copied.operands[0], &tree.operands[0])
        and not meta.same(&copied.operands[1], &tree.operands[1]);
    let original := total(&tree);
    first.destroy();
    let sum := total(&copied);
    second.destroy();
    return .{ copied = sum, original = original, separate = separate };
};

const main := fn() {
    if let .value(copies) := copies_made() {
        report(copies.original == 201, "the original tree takes the new values");
        report(copies.copied == 8, "the copy keeps the values it was made with and outlives the first arena");
        report(copies.separate, "the copy's nodes are new nodes, not the original's");
    } else {
        report(false, "the arenas reserve");
    }
};
"#;
    algebraic_reports(
        "r214_clone_deep",
        source,
        &[
            "the original tree takes the new values",
            "the copy keeps the values it was made with and outlives the first arena",
            "the copy's nodes are new nodes, not the original's",
        ],
    );
}

#[test]
fn r120_mismatch_names_the_binding_an_earlier_argument_made() {
    let source = "scope main;

const apply := fn(value: $A, transform: fn(item: A) -> A) -> A {
    return transform(value);
};

const halve := fn(item: u16) -> u16 {
    return item / 2;
};

const used := fn(count: u32) -> u32 {
    return apply(count, halve);
};
";
    algebraic_one_error(
        source,
        Some("apply(count, halve)"),
        &["A", "u32", "value", "transform"],
        "`A` is `u32` from `value`, so `transform` must take a `u32`",
    );
}

#[test]
fn r120_type_parameters_bind_pointees_constructors_and_operand_joins() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const Either := union(L: type, R: type) {
    left: L;
    right: R;
};

const Triple := union(A: type, B: type, C: type) {
    first: A;
    second: B;
    third: C;
};

const read := fn(value: $T) -> T {
    return value;
};

const through := fn(pointer: *$T) -> T {
    return *pointer;
};

const pair_size := fn(value: $M($A, $B)) -> u64 {
    return meta.size_of(A) * 100 + meta.size_of(B);
};

const rest_fixed := fn(value: $M($A, $B)) -> u64 {
    return meta.size_of(M(u8, u8));
};

const rebuilt_size := fn(value: $M($A)) -> u64 {
    return meta.size_of(M(u64));
};

const payload_size := fn(value: $M($A)) -> u64 {
    return meta.size_of(A);
};

const main := fn() {
    let mut count: u32 = 7;
    report(read(&count) == 7, "a bare $T given a *u32 binds T = u32 and reads");
    report(through(&mut count) == 7, "*$T given a *mut u32 binds T = u32");
    let pair: Either(u8, u32) = .left(1);
    report(pair_size(pair) == 104, "$M($A, $B) binds the first two type parameters in order");
    let triple: Triple(u8, u8, u64) = .first(1);
    report(rest_fixed(triple) == meta.size_of(Triple(u8, u8, u64)), "M fixes the rest");
    let maybe: ?u16 = 2;
    report(payload_size(maybe) == 2, "$M($A) binds Option and its payload");
    let result: Result(u64, union { empty; }) = 3;
    report(payload_size(result) == 8, "$M($A) binds the first type parameter of a Result");
    let fixed: u32[4] = .{ 1, 2, 3, 4 };
    report(payload_size(fixed) == 4, "$M($A) binds Array(u32, 4) as A = u32");
    report(rebuilt_size(maybe) == meta.size_of(?u64), "a bound M applies as M(u64)");
    let small: u8 = 200;
    let wide: u32 = 100;
    report(small + wide == 300, "(_ + _) over $T given a u8 and a u32 binds T = u32");
};
"#;
    algebraic_reports(
        "r120_binding_forms",
        source,
        &[
            "a bare $T given a *u32 binds T = u32 and reads",
            "*$T given a *mut u32 binds T = u32",
            "$M($A, $B) binds the first two type parameters in order",
            "M fixes the rest",
            "$M($A) binds Option and its payload",
            "$M($A) binds the first type parameter of a Result",
            "$M($A) binds Array(u32, 4) as A = u32",
            "a bound M applies as M(u64)",
            "(_ + _) over $T given a u8 and a u32 binds T = u32",
        ],
    );
}

#[test]
fn r120_binding_fails_through_two_implicit_variants_or_too_few_type_parameters() {
    let single = "scope main;

const Single := union(T: type) {
    @implicit only: T;
    empty;
};

const held := fn(value: Single($T)) -> b8 {
    return value is .only(_);
};

const used := fn(count: u32) -> b8 {
    return held(count);
};
";
    algebraic_checks_clean(single, "$T binds through one implicit variant's payload");
    let choice = "scope main;

const Choice := union(T: type) {
    @implicit first: T;
    @implicit second: T;
};

const chosen := fn(value: Choice($T)) -> b8 {
    return value is .first(_);
};

const used := fn(count: u32) -> b8 {
    return chosen(count);
};
";
    algebraic_one_error(
        choice,
        Some("chosen(count)"),
        &["first", "second"],
        "two implicit variants of one union binding $T",
    );
    let fewer = "scope main;

const meta := scope \"std/meta\";

const pair_size := fn(value: $M($A, $B)) -> u64 {
    return meta.size_of(A) + meta.size_of(B);
};

const single := fn(maybe: ?u16) -> u64 {
    return pair_size(maybe);
};
";
    algebraic_one_error(
        fewer,
        Some("pair_size(maybe)"),
        &["maybe"],
        "$M($A, $B) given an instance with one type parameter fails to bind",
    );
}

#[test]
fn r120_declared_conversion_never_chains() {
    let declarations = "scope main;

const Feet := struct {
    value: u32;
};

const Meters := struct {
    value: u32;
};

const Yards := struct {
    value: u32;
};

@implicit
const meters_of := fn(feet: Feet) -> Meters {
    return .{ value = feet.value };
};

@implicit
const yards_of := fn(meters: Meters) -> Yards {
    return .{ value = meters.value };
};

const as_meters := fn(feet: Feet) -> Meters {
    return feet;
};
";
    algebraic_checks_clean(declarations, "one declared conversion applies at a return");
    let chained = format!("{declarations}\nconst as_yards := fn(feet: Feet) -> Yards {{\n    return feet;\n}};\n");
    algebraic_one_error(&chained, Some("return feet"), &[], "two declared conversions never chain");
}

#[test]
fn r120_none_is_built_only_by_name_and_zero_only_for_a_pointer_optional() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const report := fn(holds: b8, label: String) {
    if holds {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const main := fn() {
    let address := meta.zero(?*u8);
    report(address is .none, "meta.zero of ?*u8 is .none, the null address");
    let inner: ?u32 = .none;
    let outer: ??u32 = inner;
    report(outer is .some(.none), "a wrap of an inner .none never yields the outer .none");
    report(meta.default(?u32) is .none, "the default of every optional is .none");
};
"#;
    algebraic_reports(
        "r120_zero_none",
        source,
        &[
            "meta.zero of ?*u8 is .none, the null address",
            "a wrap of an inner .none never yields the outer .none",
            "the default of every optional is .none",
        ],
    );
    let tagged = "scope main;

const meta := scope \"std/meta\";

const absent := fn() -> b8 {
    let count := meta.zero(?u32);
    return count is .none;
};
";
    let null = "scope main;

const absent := fn() -> b8 {
    let address: ?*u8 = null;
    return address is .none;
};
";
    algebraic_one_error(null, Some("= null"), &["null"], "there is no null: nothing builds .none but .none");
    algebraic_one_error(
        tagged,
        Some("meta.zero(?u32)"),
        &[],
        "meta.zero refuses a tagged optional, so zero bytes never read as .none",
    );
}

#[test]
fn r120_nya_fix_drops_a_written_wrap_where_the_wrap_applies() {
    let source = "scope main;

const found := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    return .value(count);
};

const bound := fn(count: u32) -> ?u32 {
    let wrapped: ?u32 = .some(count);
    return wrapped;
};

const present := fn(bound: ?u32) -> b8 {
    return bound is .some(_);
};
";
    let fixed = "scope main;

const found := fn(count: u32) -> Result(u32, union { empty; }) {
    if count == 0 {
        return .error(.empty);
    }
    return count;
};

const bound := fn(count: u32) -> ?u32 {
    let wrapped: ?u32 = count;
    return wrapped;
};

const present := fn(bound: ?u32) -> b8 {
    return bound is .some(_);
};
";
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let code = cli::run(&["fix".to_owned(), SOURCE_PATH.to_owned()], &platform);
    assert_eq!(code, 0, "nya fix: {}", String::from_utf8_lossy(&console.output()));
    let rewritten = platform.files.read(Path::new(SOURCE_PATH)).expect("the fixed file reads");
    assert_eq!(String::from_utf8_lossy(&rewritten), fixed, "return .value(x) and .some(x) lose their written wrap");
}
