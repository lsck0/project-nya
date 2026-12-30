//! Names in a body: a block's names end with it, and the innermost of one name is found.

use std::path::Path;

use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std};

#[test]
fn a_block_s_names_end_with_it() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    { let inner := value; }\n    return inner;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0008".to_owned(), 5)], "`inner` is the block's alone");
}

#[test]
fn a_mutable_local_is_read_as_its_type() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    let mut next: u8 = value + 1;\n    return next;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

/// Each `(line, text)` a diagnostic's spans mark, the primary one first.
pub(super) fn places(diagnostic: &serde_json::Value) -> Vec<(u64, String)> {
    let mut spans: Vec<&serde_json::Value> = diagnostic["spans"].as_array().expect("spans").iter().collect();
    spans.sort_by_key(|span| span["primary"] != true);
    let place = |span: &serde_json::Value| {
        (span["line"].as_u64().expect("a line"), span["text"].as_str().expect("a text").to_owned())
    };
    spans.into_iter().map(place).collect()
}

/// The one diagnostic of a source: its code and places.
pub(super) fn one_error(source: &str) -> (String, Vec<(u64, String)>) {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{source}\n{diagnostics:?}");
    (diagnostics[0]["code"].as_str().expect("a code").to_owned(), places(&diagnostics[0]))
}

#[test]
fn a_mutable_local_of_an_untyped_value_states_its_type() {
    for value in ["0", "-1", "LIMIT", "2 + 3", "LIMIT + 1", "(2 + (LIMIT * 3)) + 1"] {
        let (code, places) = one_error(&format!(
            "scope main;\n\nconst LIMIT := 5;\n\nconst f := fn() {{\n    let mut frames := {value};\n}};\n"
        ));
        assert_eq!((code.as_str(), places.as_slice()), ("N0042", &[(6, "frames".to_owned())][..]), "{value}");
    }
}

#[test]
fn a_name_bound_over_another_is_one_error_naming_both() {
    let cases = [
        ("over a `let mut`", "    let mut total: u8 = 1;\n    { let total: u8 = 2; }\n", "total", 7, 6),
        ("twice in one block", "    let total: u8 = 1;\n    let total: u8 = 2;\n", "total", 7, 6),
        ("twice in an inner block", "    { let total: u8 = 1; { }\n    let total: u8 = 2; }\n", "total", 7, 6),
        ("over a parameter in its block", "    let value: u8 = 1;\n", "value", 6, 5),
        ("over a constant", "    let LIMIT: u8 = 1;\n", "LIMIT", 6, 3),
        ("over a body constant", "    const base := 1;\n    { let base: u8 = 1; }\n", "base", 7, 6),
        ("a constant over a constant", "    const LIMIT := 1;\n", "LIMIT", 6, 3),
        ("a constant over a local", "    let base: u8 = 1;\n    { const base := 1; }\n", "base", 7, 6),
        ("a constant twice in one block", "    const base := 1;\n    const base := 2;\n", "base", 7, 6),
    ];
    for (what, body, name, line, first) in cases {
        let (code, places) =
            one_error(&format!("scope main;\n\nconst LIMIT := 5;\n\nconst f := fn(value: u8) {{\n{body}}};\n"));
        let wanted = [(line, name.to_owned()), (first, name.to_owned())];
        assert_eq!((code.as_str(), places.as_slice()), ("N0030", &wanted[..]), "{what}");
    }
    let parameters = [
        ("a parameter over a constant", "LIMIT: u8", "LIMIT", 3),
        ("a parameter over the function itself", "f: u8", "f", 5),
        ("one name for two parameters", "a: u8, a: u8", "a", 5),
    ];
    for (what, parameters, name, first) in parameters {
        let (code, places) = one_error(&format!(
            "scope main;\n\nconst LIMIT := 5;\n\nconst f := fn({parameters}) -> u8 {{\n    return {name};\n}};\n"
        ));
        let wanted = [(5, name.to_owned()), (first, name.to_owned())];
        assert_eq!((code.as_str(), places.as_slice()), ("N0030", &wanted[..]), "{what}");
    }
}

#[test]
fn a_file_declares_a_name_once_but_for_overloads() {
    let twice = "scope main;\n\nconst A := 1;\nconst B := 2;\nconst A := 3;\n";
    assert_eq!(one_error(twice), ("N0030".to_owned(), vec![(5, "A".to_owned()), (3, "A".to_owned())]));
    let scalar = "scope main;\n\nconst u8 := 1;\n";
    assert_eq!(one_error(scalar), ("N0030".to_owned(), vec![(3, "u8".to_owned())]));
    let platform = platform_with_std(Seed(0));
    let overloads = b"scope main;\n\nconst f := fn(value: u8) {};\nconst f := fn(value: u16) {};\n";
    let (_, code, diagnostics) = check_run(&platform, overloads);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-186: {diagnostics:?}");
}

#[test]
fn a_nested_function_names_its_locals_after_an_outer_local() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn() {\n    let mut total: u8 = 1;\n    \
        const inner := fn(total: u8) -> u8 {\n        return total;\n    };\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-210: {diagnostics:?}");
}

#[test]
fn an_alias_names_what_its_path_names() {
    let platform = platform_with_std(Seed(0));
    let write = |path: &str, text: &[u8]| platform.files.write(Path::new(path), text).expect("a write");
    write(
        "/project/shapes.nl",
        b"scope shapes;\n\npub const Square := struct { side: u32; };\npub const LIMIT := 7;\n\
          pub const area := fn(square: *Square) -> u32 { return 4; };\n\
          pub const area := fn(side: u32) -> u32 { return side * side; };\nconst hidden := 1;\n",
    );
    let source = b"scope main;\n\nconst .{ area, Square, LIMIT as MOST } := scope \"shapes\";\n\
        const shapes := scope \"shapes\";\nconst again := shapes;\nconst MOST_AGAIN := again.LIMIT;\n\
        const TYPED: u16 = MOST_AGAIN;\n\nconst f := fn(square: *Square, small: u8) -> u32 {\n    \
        let sum: u8 = small + MOST_AGAIN;\n    let typed: u16 = TYPED;\n    \
        return area(square) + area(MOST) + again.area(3);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    for (line, name) in [
        ("const .{ area, hidden } := scope \"shapes\";", "hidden"),
        ("const .{ missing as found } := scope \"shapes\";", "missing"),
        ("const shapes := scope \"shapes\"; const gone := shapes.missing;", "missing"),
        ("const shapes := scope \"shapes\"; const gone: u32 = shapes.hidden;", "hidden"),
    ] {
        let source = format!("scope main;\n\n{line}\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{line}: {diagnostics:?}");
        assert_eq!(places(&diagnostics[0])[0], (3, name.to_owned()), "{line}");
    }
}

#[test]
fn a_constant_of_a_constant_takes_its_declared_type() {
    let (code, places) = one_error("scope main;\n\nconst A := 300;\nconst B: u8 = A;\n");
    assert_eq!(places, [(4, "A".to_owned())], "300 fits no `u8`: {code}");
    let (_, places) = one_error("scope main;\n\nconst A: u8 = 3;\nconst B: u16 = (B8);\nconst B8: b8 = A;\n");
    assert_eq!(places, [(5, "A".to_owned())], "a `u8` is no `b8`");
}

#[test]
fn a_constant_of_a_literal_has_its_type_or_one_error() {
    let platform = platform_with_std(Seed(0));
    let source =
        b"scope main;\n\nconst LOW: s8 = -128;\nconst DEEP := ((-5));\nconst YES := true;\nconst NO: b8 = YES;\n\
        const WORD := \"word\";\nconst AGAIN: String = WORD;\nconst BYTES: *u8 = WORD;\n\n\
        const f := fn() -> s8 {\n    let yes: b8 = NO;\n    let word: String = AGAIN;\n    \
        let bytes: *u8 = BYTES;\n    return LOW;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    for (line, text) in [
        ("const STEP: u32 = \"one\";", "\"one\""),
        ("const STEP: u32 = true;", "true"),
        ("const STEP: b8 = 1;", "1"),
        ("const STEP: u8 = -1;", "1"),
        ("const STEP: String = \"\\q\";", "\\q"),
    ] {
        let (_, places) = one_error(&format!("scope main;\n\n{line}\n"));
        assert_eq!(places, [(3, text.to_owned())], "{line}");
    }
}

#[test]
fn a_type_s_member_is_named_through_it() {
    let platform = platform_with_std(Seed(0));
    let counters = b"scope counters;\n\npub const Counter := struct { clicks: u32; };\n\
        pub const Counter.LIMIT: u32 = 9;\npub const Counter.twice := fn(value: u32) -> u32 { return value + value; };\n\
        const Counter.hidden := 1;\n";
    platform.files.write(Path::new("/project/counters.nl"), counters).expect("a write");
    let source = |value: &str| {
        format!(
            "scope main;\n\nconst counters := scope \"counters\";\nconst .{{ Counter }} := counters;\n\
             const f := fn() -> u32 {{\n    return {value};\n}};\n"
        )
    };
    let clean = source("Counter.twice(counters.Counter.LIMIT)");
    let (_, code, diagnostics) = check_run(&platform, clean.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    for name in ["hidden", "missing"] {
        let (_, code, diagnostics) = check_run(&platform, source(&format!("Counter.{name}")).as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{name}: {diagnostics:?}");
        assert_eq!(places(&diagnostics[0])[0], (6, name.to_owned()));
    }
    let twice = "scope main;\n\nconst A := struct { };\nconst A.x := 1;\nconst A.x := 2;\nconst x := 3;\n";
    assert_eq!(one_error(twice), ("N0030".to_owned(), vec![(5, "A.x".to_owned()), (4, "A.x".to_owned())]));
    let nowhere = "scope main;\n\nconst Gone.x := 1;\n";
    assert_eq!(one_error(nowhere), ("N0008".to_owned(), vec![(3, "Gone".to_owned())]));
}

#[test]
fn a_pattern_s_one_mistake_is_one_error_at_its_own_name() {
    let gone = "scope main;\n\nconst .{ a, b } := gone;\n";
    assert_eq!(one_error(gone), ("N0008".to_owned(), vec![(3, "gone".to_owned())]));
    let nested = "scope main;\n\nconst .{ gone = .{ a, b } } := scope \"std/io\";\n";
    assert_eq!(one_error(nested), ("N0008".to_owned(), vec![(3, "gone".to_owned())]));
    let platform = platform_with_std(Seed(0));
    let same = b"scope main;\n\nconst .{\n    first as a,\n    second as a,\n} := scope \"std/io\";\n\
        const .{ third as a } := scope \"std/io\";\n";
    let (_, _, diagnostics) = check_run(&platform, same);
    let missing: Vec<_> = diagnostics.iter().filter(|diagnostic| diagnostic["code"] == "N0008").map(places).collect();
    let wanted = [(4, "first"), (5, "second"), (7, "third")].map(|(line, name)| vec![(line, name.to_owned())]);
    assert_eq!(missing, wanted);
}

#[test]
fn a_member_stands_in_its_type_s_own_block_and_a_discard_binds_nothing() {
    let hidden =
        "scope main;\n\nconst f := fn(_: u8, _: u8) {\n    { const T := struct { }; }\n    const T.x := 1;\n};\n";
    assert_eq!(one_error(hidden), ("N0008".to_owned(), vec![(5, "T".to_owned())]));
}

/// The codes and lines of a source's errors.
pub(super) fn errors(source: &str) -> Vec<(String, u64)> {
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    codes_and_lines(&diagnostics)
}

#[test]
fn a_member_declared_through_an_alias_is_the_type_s() {
    let head = "scope main;\nconst T := struct { a: u32; };\nconst A := T;\nconst B := A;\n";
    for holder in ["T", "A", "B"] {
        for used in ["T", "A", "B"] {
            let source = format!(
                "{head}const {holder}.y := 7;\nconst {holder}.f := fn() -> u32 {{ return {used}.y; }};\n\
                 const g := fn() -> u32 {{ return {used}.f(); }};\nconst c: u8 = {used}.y;\nconst d := {used}.y;\n"
            );
            assert_eq!(errors(&source), [], "{source}");
        }
    }
    let twice = format!("{head}const T.y := 7;\nconst A.y := 8;\n");
    assert_eq!(one_error(&twice), ("N0030".to_owned(), vec![(6, "A.y".to_owned()), (5, "T.y".to_owned())]));
    let overloads = format!(
        "{head}const T.f := fn() -> u8 {{ return 1; }};\nconst A.f := fn(x: u8) -> u8 {{ return x; }};\n\
         const g := fn() -> u8 {{ return B.f(A.f()); }};\n"
    );
    assert_eq!(errors(&overloads), []);
    let own = "scope main;\nconst T := struct { };\nconst A := T.y;\nconst A.y := 1;\n";
    assert_eq!(errors(own).first(), Some(&("N0008".to_owned(), 3)));
    let in_a_body = "scope main;\nconst f := fn() -> u32 {\n    const T := struct { };\n    const A := T;\n    \
         const A.y := 7;\n    return T.y;\n};\n";
    assert_eq!(errors(in_a_body), []);
}

#[test]
fn an_underscore_names_nothing() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new("/project/g.nl"), b"scope g;\npub const _ := 5;\n").expect("a write");
    let sources = [
        "scope main;\nconst _ := 5;\nconst _ := 6;\nconst f := fn() -> u32 { return _; };\n",
        "scope main;\nconst g := scope \"g\";\n\nconst f := fn() -> u32 { return g._; };\n",
        "scope main;\nconst _ := scope \"g\";\n\nconst f := fn() -> u32 { return _.x; };\n",
        "scope main;\nconst f := fn() -> u32 {\n    const _ := 5;\n    return _;\n};\n",
        "scope main;\n\n\nconst f := fn(_: u32) -> u32 { return _; };\n",
    ];
    for source in sources {
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        // Each `const _` is an error of its own until a tag may reach it, R-064.
        let mut found = codes_and_lines(&diagnostics);
        found.retain(|(code, _)| code != "N0031");
        assert_eq!((code, found), (1, vec![("N0008".to_owned(), 4)]), "{source}");
    }
}

#[test]
fn a_name_on_a_path_needs_no_layout() {
    let missing = "scope main;\n\nconst T := struct { x: A; };\nconst A := T.missing;\n";
    assert_eq!(errors(missing), [("N0008".to_owned(), 4)]);
    let through_alias = "scope main;\n\nconst T := struct { x: A; };\nconst B := T;\nconst A := B.missing;\n";
    assert_eq!(errors(through_alias), [("N0008".to_owned(), 5)]);
    let member = "scope main;\n\nconst T := struct { x: inner; y: U; };\nconst T.Member := struct { a: u32; };\n\
        const inner := T.Member;\nconst U := struct { t: T; };\n";
    let (code, places) = one_error(member);
    assert_eq!((code.as_str(), places.len()), ("N0041", 2), "{places:?}");
}

#[test]
fn a_mutable_local_s_help_names_a_type_its_value_fits() {
    let text = "scope main;\nconst S := \"x\";\nconst f := fn() { let mut b := \"x\"; let mut c := S; };\n";
    assert_eq!(errors(text), []);
    let platform = platform_with_std(Seed(0));
    let values = [
        ("5", "s32"),
        ("5000000000", "s64"),
        ("-5000000000", "s64"),
        ("9223372036854775808", "u64"),
        ("-9223372036854775809", "s128"),
        ("170141183460469231731687303715884105728", "u128"),
        // A float literal is an `f64`, though an integer type would hold `1e9` and `1.0`, R-261.
        ("1.5", "f64"),
        ("1e9", "f64"),
        ("1.0", "f64"),
        ("(1.5)", "f64"),
        ("-1.5", "f64"),
        ("RATIO", "f64"),
    ];
    for (value, wanted) in values {
        let source = format!("scope main;\nconst f := fn() {{ let mut c := {value}; }};\nconst RATIO := 1.5;\n");
        let (_, _, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), [("N0042".to_owned(), 2)], "{value}: {diagnostics:?}");
        let help = diagnostics[0]["notes"].to_string();
        assert!(help.contains(&format!("`let mut c: {wanted} = ...`")), "{value}: {help}");
    }
    for wrong in ["999999999999999999999999999999999999999999", "1e999", "0755"] {
        let source = format!("scope main;\nconst f := fn() {{ let mut c := {wrong}; }};\n");
        assert_eq!(errors(&source), [("N0010".to_owned(), 2)], "{wrong}");
    }
}

/// Operators over untyped values name the type of what they give: a truth's or the first that holds
/// an integer.
#[test]
fn a_mutable_local_s_help_names_the_type_operators_give() {
    let platform = platform_with_std(Seed(0));
    let values = [
        ("2 < 3", "b8"),
        ("(2 < 3)", "b8"),
        ("(2 < 3) and true", "b8"),
        ("true or (LIMIT == 4)", "b8"),
        ("not (2 < 3)", "b8"),
        ("2 + 3", "s32"),
        ("-(LIMIT + 1)", "s32"),
        ("2147483647 + 1", "s64"),
        ("LIMIT * 5000000000", "s64"),
        ("9223372036854775807 + 1", "u64"),
        ("0 - 9223372036854775807 - 2", "s128"),
        ("2147483647 + 2 * 3", "s64"),
        ("1 << 40", "s64"),
    ];
    let source = |value: &str| {
        format!("scope main;\nconst LIMIT := 5;\nconst f := fn() {{ let mut c := {value}; }};\n").into_bytes()
    };
    let (_, _, diagnostics) = check_run(&platform, &source("7 / 0"));
    assert_eq!(codes_and_lines(&diagnostics), [("N0010".to_owned(), 3)], "no value, so no type: {diagnostics:?}");
    for (value, wanted) in values {
        let (_, _, diagnostics) = check_run(&platform, &source(value));
        assert_eq!(codes_and_lines(&diagnostics), [("N0042".to_owned(), 3)], "{value}: {diagnostics:?}");
        let notes = diagnostics[0]["notes"].to_string();
        assert!(notes.contains(&format!("`let mut c: {wanted} = ...`")), "{value}: {notes}");
    }
}

/// A `let mut` states the type of a number, whose size matters, and not that of a truth, R-210.
#[test]
fn a_mutable_local_takes_b8_from_a_bare_truth_and_no_type_from_a_number() {
    for truth in ["true", "false"] {
        let source = format!(
            "scope main;\nconst takes := fn(value: *mut b8) {{}};\n\
             const f := fn() {{ let mut added := {truth}; added = true; takes(&mut added); }};\n"
        );
        assert_eq!(errors(&source), [], "{truth} gives a `b8`");
    }
    for value in ["0", "(2 < 3) and true"] {
        let source = format!("scope main;\nconst f := fn() {{ let mut n := {value}; }};\n");
        assert_eq!(errors(&source), [("N0042".to_owned(), 2)], "{value} states its type");
    }
}

#[test]
fn a_cycle_hides_no_other_error_of_its_steps() {
    let source = "scope main;\nconst A: Missing = A;\n";
    let mut codes: Vec<String> = errors(source).into_iter().map(|(code, _)| code).collect();
    codes.sort();
    assert_eq!(codes, ["N0008", "N0041"]);
}

#[test]
fn a_constant_of_a_local_says_that_it_is_one() {
    let cases =
        [("    let x: u32 = 1;\n    const c := x;\n", 4, 3), ("    let x: u32 = 1;\n    const c: u32 = x;\n", 4, 3)];
    for (body, line, bound) in cases {
        let source = format!("scope main;\nconst f := fn(p: u32) {{\n{body}}};\n");
        assert_eq!(one_error(&source), ("N0017".to_owned(), vec![(line, "x".to_owned()), (bound, "x".to_owned())]));
    }
    let parameter = "scope main;\nconst f := fn(p: u32) {\n    const d: u32 = p;\n};\n";
    assert_eq!(one_error(parameter), ("N0017".to_owned(), vec![(3, "p".to_owned()), (2, "p".to_owned())]));
    let gone = "scope main;\nconst f := fn() {\n    const d: u32 = gone;\n    const e := gone;\n};\n";
    assert_eq!(errors(gone), [("N0008".to_owned(), 3), ("N0008".to_owned(), 4)]);
}

/// A type's member says what its value does not find as any constant does.
#[test]
fn a_member_of_a_local_or_of_nothing_says_so() {
    for (value, code, name) in [("x", "N0017", "x"), ("x.y", "N0017", "x"), ("nope", "N0008", "nope")] {
        let source = format!(
            "scope main;\nconst f := fn(x: u32) {{\n    const R := struct {{ }};\n    const R.k := {value};\n}};\n"
        );
        let (found, places) = one_error(&source);
        assert_eq!((found.as_str(), &places[0]), (code, &(4, name.to_owned())), "{value}");
    }
    assert_eq!(one_error("scope main;\nconst R := struct { };\nconst R.k := nope;\n").0, "N0008");
}

/// What a local is to a constant depends on where its name stands: a value known too late, or no type.
#[test]
fn a_local_in_a_constant_is_told_as_the_value_or_the_type_it_stands_for() {
    let value = "a constant is computed at compile time, and `a` is a local";
    let of_type = "`a` is a local, no type";
    for (constant, wanted) in [
        ("const C: u32 = a;", value),
        ("const C: u32 = (a);", value),
        ("const C := ((a));", value),
        ("const C: u32 = (a.b);", value),
        ("const C: a = 1;", of_type),
        ("const C := struct { x: a; };", of_type),
        ("const C := fn(x: a) { };", of_type),
        ("const C := fn() -> *a { return 1; };", of_type),
    ] {
        let source = format!("scope main;\nconst f := fn() {{ let a: u32 = 1; {constant} }};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{constant}: {diagnostics:?}");
        assert_eq!(diagnostics[0]["message"], wanted, "{constant}");
    }
}

#[test]
fn a_mutable_local_of_a_typed_expression_states_no_type() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    let mut next := (value + 1) + 2;\n    \
        return next;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-210: {diagnostics:?}");
}

#[test]
fn an_inner_let_shadows_a_parameter_and_a_read_only_local() {
    let platform = platform_with_std(Seed(0));
    let source = b"scope main;\n\nconst f := fn(value: u8) -> u8 {\n    let base: u8 = 1;\n    \
        { let value: u8 = 2; { let base: u8 = 3; } let base: u8 = value; }\n    return value + base;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "R-210: {diagnostics:?}");
}

/// A body's constants read the compile time parameters of the function around them, R-210, from P5 on: until then a use
/// of one says so, and never that nothing has the name, nor means a file's declaration of the same name.
#[test]
fn a_parameter_of_the_function_around_a_body_constant_waits_for_its_phase() {
    let platform = platform_with_std(Seed(0));
    let statements = [
        "let step := fn(n: T) -> T { return n; };",
        "let step := fn() { let kept: ?T = .none; };",
        "const step := fn(n: T) -> T { return n; };",
        "const outer := fn() { const inner := fn(n: T) {}; };",
        "const three: T = 3;",
    ];
    for declared_too in ["", "const T := struct {};\n"] {
        for statement in statements {
            let source = format!(
                "scope main;\n{declared_too}const g := fn(value: $T) {{ {statement} }};\n\
                 const f := fn(n: u32) {{ g(n); }};\n"
            );
            if declared_too.is_empty() {
                let (code, errors) = check_error_text(&platform, source.as_bytes());
                assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P5\n"), "{source}");
                continue;
            }
            // The `$T` itself shadows the file's constant, which is the error there.
            let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
            assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0030".to_owned(), 3)]), "{source}");
        }
    }
}

/// `scope` without a path is the type of a scope, R-238, P5's as a value, and no import that found nothing.
#[test]
fn the_type_scope_as_a_value_waits_for_its_phase() {
    for value in ["scope", "scope.member"] {
        let source = format!("scope main;\nconst io := {value};\nconst main := fn() {{ io.println(); }};\n");
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(code, 2, "{value}: {errors}");
        assert!(errors.starts_with("nya check: not supported yet: P5"), "{value}: {errors}");
    }
}

/// A function's own body reads its compile time parameters by their arguments, also where a block declares a constant
/// or a literal.
#[test]
fn a_body_that_declares_a_constant_reads_its_own_compile_time_parameters() {
    let platform = platform_with_std(Seed(0));
    for declared in ["const extra: u64 = 1;", "let extra := fn(n: u32) -> u32 { return n; };"] {
        for returned in ["let wide: u64 = 1; return count + wide;", "let kept := meta.zero(T); return count;"] {
            let source = format!(
                "scope main;\nconst meta := scope \"std/meta\";\n\
                 const g := fn(values: *Array($T, $count)) -> u64 {{ {declared} {returned} }};\n\
                 const f := fn(values: *Array(u32, 4)) -> u64 {{ return g(values); }};\n"
            );
            assert_eq!(check_error_text(&platform, source.as_bytes()), (0, String::new()), "{source}");
        }
        let converted = format!(
            "scope main;\nconst g := fn(value: $T, small: u8) -> T {{ {declared} return T.(small); }};\n\
             const f := fn(n: u32, small: u8) -> u32 {{ return g(n, small); }};\n"
        );
        assert_eq!(check_error_text(&platform, converted.as_bytes()), (0, String::new()), "{converted}");
    }
}

/// A compile time parameter is a name of its function's own block, R-210: it shadows no constant, and nothing else of
/// that block has its name.
#[test]
fn a_compile_time_parameter_takes_its_name_as_any_other_does() {
    let platform = platform_with_std(Seed(0));
    let refused = [
        ("const T: s32 = 3;\nconst f := fn(T: type, x: T) -> T { return x; };", "a `T: type` over a constant"),
        ("const T: s32 = 3;\nconst f := fn(x: $T) -> T { return x; };", "a `$T` over a constant"),
        (
            "const count: u64 = 3;\nconst f := fn(x: *$T[$count]) -> u64 { return count; };",
            "a `$count` over a constant",
        ),
        ("const Held := struct(T: type, T: u64) { x: u8; };", "a second parameter of its name"),
        ("const Held := struct(u32: type) { x: u8; };", "a type's parameter named like a type of the language"),
        ("const T: s32 = 3;\nconst Held := struct(T: type) { x: u8; };", "a type's parameter over a constant"),
        ("const f := fn(u32: type, x: s32) -> s32 { return x; };", "a type of the language"),
        ("const f := fn(T: type, T: s32) -> s32 { return T; };", "a run time parameter of its name"),
        ("const f := fn(T: type, x: T) -> T { let T: s32 = 3; return x; };", "a local of its block"),
        ("const f := fn(x: $T) -> $T { let T: s32 = 3; return x; };", "a local of the block of `$T`"),
        ("const f := fn(T: type, x: T) -> T { const T := u64; return x; };", "a constant of its block"),
        ("const f := fn(T: type, x: T) -> T { { const T := u64; } return x; };", "a constant of an inner block"),
    ];
    for (declarations, what) in refused {
        let call = match declarations {
            _ if declarations.contains("T: u64") => "let held := Held(u8, 3).{ x = 1 };",
            _ if declarations.contains("struct(") => "let held := Held(u8).{ x = 1 };",
            _ if declarations.contains("$count") => "let values: Array(s32, 2) = .{ 1, 2 };\n    f(&values);",
            _ if declarations.contains("T: type, T") => "f(s32, a);",
            _ if declarations.contains(": type") => "f(s32, a);",
            _ => "f(a);",
        };
        let source =
            format!("scope main;\n\n{declarations}\n\nconst main := fn() {{\n    let a: s32 = 1;\n    {call}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((code, codes), (1, vec!["N0030".to_owned()]), "{what}: {diagnostics:?}");
    }
}

/// Two parameters of one name that a constant or a type of the language has as well are one error each, R-142.
#[test]
fn a_repeated_compile_time_parameter_is_one_error_where_its_name_is_taken_outside_too() {
    let platform = platform_with_std(Seed(0));
    let declared = [
        "const T := 3;\nconst f := fn(T: type, T: type) { };",
        "const T := 3;\nconst Held := struct(T: type, T: type) { x: u8; };",
        "const f := fn(u8: type, u8: type) { };",
        "const Held := struct(u8: type, u8: type) { x: u8; };",
    ];
    for declarations in declared {
        let source = format!("scope main;\n\n{declarations}\n\nconst main := fn() {{ }};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        assert_eq!((code, codes), (1, vec!["N0030".to_owned(); 2]), "{declarations}: {diagnostics:?}");
    }
}

/// A local of an inner block may take a parameter's name, R-210, and there the name means the local, which is no type.
#[test]
fn a_local_of_an_inner_block_shadows_a_compile_time_parameter() {
    let platform = platform_with_std(Seed(0));
    let source = |body: &str| {
        format!(
            "scope main;\n\nconst f := fn(T: type, x: T) -> s32 {{\n    {{\n        let T: s32 = 3;\n        {body}\n    \
             }}\n    return 0;\n}};\n\nconst main := fn() {{\n    let a: s32 = 1;\n    f(s32, a);\n}};\n"
        )
    };
    let (_, code, diagnostics) = check_run(&platform, source("return T;").as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, source("let y: T = 1;").as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0017".to_owned(), 6)]), "{diagnostics:?}");
}
