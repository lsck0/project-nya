//! Names in a body: a block's names end with it, and the innermost of one name is found.

use std::path::Path;

use frontend::check::NEEDS_MAX;
use harness::sim::Seed;

use super::super::check::{check_run, codes_and_lines, platform_with_std};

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
fn places(diagnostic: &serde_json::Value) -> Vec<(u64, String)> {
    let mut spans: Vec<&serde_json::Value> = diagnostic["spans"].as_array().expect("spans").iter().collect();
    spans.sort_by_key(|span| span["primary"] != true);
    let place = |span: &serde_json::Value| {
        (span["line"].as_u64().expect("a line"), span["text"].as_str().expect("a text").to_owned())
    };
    spans.into_iter().map(place).collect()
}

/// The one diagnostic of a source: its code and places.
fn one_error(source: &str) -> (String, Vec<(u64, String)>) {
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
        assert_eq!((code.as_str(), places.as_slice()), ("N0037", &[(6, "frames".to_owned())][..]), "{value}");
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
        assert_eq!((code.as_str(), places.as_slice()), ("N0027", &wanted[..]), "{what}");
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
        assert_eq!((code.as_str(), places.as_slice()), ("N0027", &wanted[..]), "{what}");
    }
}

#[test]
fn a_file_declares_a_name_once_but_for_overloads() {
    let twice = "scope main;\n\nconst A := 1;\nconst B := 2;\nconst A := 3;\n";
    assert_eq!(one_error(twice), ("N0027".to_owned(), vec![(5, "A".to_owned()), (3, "A".to_owned())]));
    let scalar = "scope main;\n\nconst u8 := 1;\n";
    assert_eq!(one_error(scalar), ("N0027".to_owned(), vec![(3, "u8".to_owned())]));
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
    let source = b"scope main;\n\nconst .{ area, Square, LIMIT = MOST } := scope \"shapes\";\n\
        const shapes := scope \"shapes\";\nconst again := shapes;\nconst MOST_AGAIN := again.LIMIT;\n\
        const TYPED: u16 = MOST_AGAIN;\n\nconst f := fn(square: *Square, small: u8) -> u32 {\n    \
        let sum: u8 = small + MOST_AGAIN;\n    let typed: u16 = TYPED;\n    \
        return area(square) + area(MOST) + again.area(3);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    for (line, name) in [
        ("const .{ area, hidden } := scope \"shapes\";", "hidden"),
        ("const .{ missing = found } := scope \"shapes\";", "missing"),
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
    assert_eq!(one_error(twice), ("N0027".to_owned(), vec![(5, "A.x".to_owned()), (4, "A.x".to_owned())]));
    let nowhere = "scope main;\n\nconst Gone.x := 1;\n";
    assert_eq!(one_error(nowhere), ("N0008".to_owned(), vec![(3, "Gone".to_owned())]));
}

#[test]
fn a_pattern_s_one_mistake_is_one_error_at_its_own_name() {
    let gone = "scope main;\n\nconst .{ a, b } := gone;\n";
    assert_eq!(one_error(gone), ("N0008".to_owned(), vec![(3, "gone".to_owned())]));
    let nested = "scope main;\n\nconst .{ gone = .{ a, b } } := scope \"std\";\n";
    assert_eq!(one_error(nested), ("N0008".to_owned(), vec![(3, "gone".to_owned())]));
    let platform = platform_with_std(Seed(0));
    let same = b"scope main;\n\nconst .{\n    first = a,\n    second = a,\n} := scope \"std\";\n\
        const .{ third = a } := scope \"std\";\n";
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
fn errors(source: &str) -> Vec<(String, u64)> {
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
    assert_eq!(one_error(&twice), ("N0027".to_owned(), vec![(6, "A.y".to_owned()), (5, "T.y".to_owned())]));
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
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0008".to_owned(), 4)]), "{source}");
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
    assert_eq!((code.as_str(), places.len()), ("N0036", 2), "{places:?}");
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
    ];
    for (value, wanted) in values {
        let source = format!("scope main;\nconst f := fn() {{ let mut c := {value}; }};\n");
        let (_, _, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!(codes_and_lines(&diagnostics), [("N0037".to_owned(), 2)], "{value}: {diagnostics:?}");
        let help = diagnostics[0]["notes"].to_string();
        assert!(help.contains(&format!("`let mut c: {wanted} = ...`")), "{value}: {help}");
    }
    let too_wide = "scope main;\nconst f := fn() { let mut c := 999999999999999999999999999999999999999999; };\n";
    assert_eq!(errors(too_wide), [("N0010".to_owned(), 2)]);
}

#[test]
fn a_cycle_hides_no_other_error_of_its_steps() {
    let source = "scope main;\nconst A: Missing = A;\n";
    let mut codes: Vec<String> = errors(source).into_iter().map(|(code, _)| code).collect();
    codes.sort();
    assert_eq!(codes, ["N0008", "N0036"]);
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

/// A local may take a name the prelude gives every file, R-210: inside its block the name is the local's.
#[test]
fn a_local_may_take_a_name_of_the_prelude() {
    let clean = [
        "const f := fn() -> u8 { let String: u8 = 1; return String; };",
        "const f := fn() -> u8 { let mut void: u8 = 1; void = 2; return void; };",
        "const f := fn(PRECEDENCE: u8) -> u8 { return PRECEDENCE; };",
        "const f := fn() -> String { { let String: u8 = 1; } let text: String = \"x\"; return text; };",
        "const f := fn() -> u8 {\n    let String: u8 = 1;\n    const g := fn() -> u8 { let text: String = \"x\"; return 2; };\n    \
         return String;\n};",
    ];
    for text in clean {
        assert_eq!(errors(&format!("scope main;\n{text}\n")), [], "{text}");
    }
    // What stays an error: a declaration of a file or a body, one of the language's own types, and the rest of R-210.
    let refused = [
        "const String := 4;",
        "const f := fn() -> u8 { const String: u8 = 1; return String; };",
        "const f := fn() -> u8 { let u32: u8 = 1; return u32; };",
        "const f := fn(u32: u8) -> u8 { return u32; };",
        "const f := fn() { let String: u8 = 1; let String: u8 = 2; };",
        "const f := fn() { let mut String: u8 = 1; { let String: u8 = 2; } };",
        "const f := fn() { let String: u8 = 1; { const String: u8 = 2; } };",
    ];
    for text in refused {
        assert_eq!(errors(&format!("scope main;\n{text}\n")), [("N0027".to_owned(), 2)], "{text}");
    }
}

/// Where a local has taken a prelude's name, a type or a constant that names it means the local, each one error naming
/// both places.
#[test]
fn a_local_with_a_prelude_s_name_is_what_its_block_names() {
    let cases = [
        ("    let other: String = \"x\";\n", 4),
        ("    let other: *String = \"x\";\n", 4),
        ("    const other := String;\n", 4),
        ("    { let inner: u8 = 1; const other := String; }\n", 4),
    ];
    for (line, at) in cases {
        let source = format!("scope main;\nconst f := fn() {{\n    let String: u8 = 1;\n{line}}};\n");
        let wanted = vec![(at, "String".to_owned()), (3, "String".to_owned())];
        assert_eq!(one_error(&source), ("N0017".to_owned(), wanted), "{line}");
    }
    let typed = "scope main;\nconst f := fn() {\n    let String: u8 = 1;\n    const other: u8 = String;\n};\n";
    assert_eq!(errors(typed), [("N0017".to_owned(), 4)]);
}

/// A constant of a body is checked on its own, and still every name it writes outside a function's body means the local.
#[test]
fn a_body_constant_s_type_signature_and_value_see_the_locals_of_the_block() {
    let forms = [
        "const other: NAME = \"x\";",
        "const other: NAME = 1;",
        "const other: *NAME = 1;",
        "const other := struct { s: NAME; };",
        "const other := struct { s: *NAME; };",
        "const other := struct { s: fn(NAME) -> u8; };",
        "const other := union { a: NAME; };",
        "const other := fn() -> NAME { return 1; };",
        "const other := fn(value: NAME) { };",
        "const other := fn(value: fn() -> NAME) { };",
        "const other := NAME;",
        "const other := NAME.x;",
        "const other: u8 = NAME.x;",
        "const other: NAME.x = 1;",
        "const .{ other } := NAME;",
    ];
    for name in ["String", "size"] {
        for form in forms {
            let line = form.replace("NAME", name);
            for source in [
                format!("scope main;\nconst f := fn() {{\n    let {name}: u8 = 1;\n    {line}\n}};\n"),
                format!("scope main;\nconst f := fn(\n    {name}: u8) {{\n    {{ {line} }}\n}};\n"),
            ] {
                let wanted = vec![(4, name.to_owned()), (3, name.to_owned())];
                assert_eq!(one_error(&source), ("N0017".to_owned(), wanted), "{line}");
            }
        }
    }
    // Each place that names the local is an error beside every other mistake of the constant, R-142.
    let source = "scope main;\nconst f := fn(String: u8) {\n    const P := struct {\n        a: String;\n        \
        b: missing;\n        c: String;\n    };\n};\n";
    let wanted = [("N0017", 4), ("N0008", 5), ("N0017", 6)].map(|(code, line)| (code.to_owned(), line));
    assert_eq!(errors(source), wanted);
    for name in ["String", "size"] {
        let errors = |body: &str| {
            let body = body.replace("NAME", name);
            let source = format!("scope main;\nconst f := fn(NAME: u8) {{\n{body}\n}};\n").replace("NAME", name);
            let found = errors(&source);
            found.into_iter().map(|(code, line)| format!("{code}:{line}")).collect::<Vec<_>>().join(" ")
        };
        let independent = [
            (
                "const g := fn(a: NAME) -> u8 {\nlet q: u8 = 300;\nmissing();\nreturn gone; };",
                "N0017:3 N0010:4 N0008:5 N0008:6",
            ),
            ("const c: Missing =\nNAME;", "N0008:3 N0017:4"),
            ("const A := struct { b: B;\ns: NAME; };\nconst B := struct { a: A; };", "N0036:3 N0017:4"),
        ];
        for (body, wanted) in independent {
            assert_eq!(errors(body), wanted, "{name}: {body}");
        }
        // What uses the constant sees an error type and says nothing more.
        for uses in [
            "const c := NAME; let y: u32 = c; let z: c = 1; const d: u8 = c; const e := struct { c: c; };",
            "const c: NAME = \"x\"; let y: u8 = c;",
            "const c := struct { s: NAME; }; let p: c = .{ s = 1 }; let y: u8 = p.s;",
            "const g := fn() -> NAME { return 1; }; let y: u8 = g();",
            "const h := fn(a: NAME) { let y: u8 = a; }; h(1); h(\"x\");",
            "const NAME.x := 1;",
            "const NAME.f := fn() { };",
        ] {
            assert_eq!(errors(uses), "N0017:3", "{name}: {uses}");
        }
    }
    // A name of a pattern is a local of its `case` alone, and one bound after the constant is none it sees.
    let cases = "scope main;\nconst f := fn(value: u8) {\n    switch value {\n        case 1 { const c: String = \"x\"; }\n        \
        case String { const c: String = \"x\"; }\n        case _ { }\n    }\n    \
        const d: String = \"x\";\n    let String: u8 = 1;\n};\n";
    assert_eq!(errors(cases), [("N0017".to_owned(), 5)]);
    // Out of the local's block, and in a file, the name is the prelude's.
    let clean = "scope main;\nconst P := struct { s: String; };\nconst f := fn() {\n    { let String: u8 = 1; }\n    \
        const other: String = \"x\";\n};\n";
    assert_eq!(errors(clean), []);
}

#[test]
fn a_name_taken_from_the_language_is_one_error_however_often_it_is_used() {
    for name in ["u32", "String"] {
        let source = format!(
            "scope main;\nconst {name} := 4;\nconst f := fn(a: {name}) -> {name} {{ let b: {name} = a; return b; }};\n"
        );
        assert_eq!(errors(&source), [("N0027".to_owned(), 2)], "{name}");
    }
}

/// Declarations in a row, the first `first` and each after it naming the one before by `next`.
fn chain(links: usize, first: &str, next: impl Fn(String) -> String) -> String {
    let mut source = format!("scope main;\n\nconst c000000{first};\n");
    for link in 1..=links {
        source.push_str(&format!("const c{link:06}{};\n", next(format!("c{:06}", link - 1))));
    }
    source
}

type LinkForm = (&'static str, &'static str, fn(String) -> String);

/// An alias, a typed constant, and a struct holding the one before by value.
const LINK_FORMS: &[LinkForm] = &[
    ("alias", " := 7", |before| format!(" := {before}")),
    ("typed constant", ": u8 = 7", |before| format!(": u8 = {before}")),
    ("struct", " := struct { value: u8; }", |before| format!(" := struct {{ held: {before}; }}")),
];

#[test]
fn a_chain_of_declarations_past_the_limit_is_one_error_at_its_first_link_too_far() {
    for (form, first, next) in LINK_FORMS {
        let platform = platform_with_std(Seed(0));
        let (_, code, diagnostics) = check_run(&platform, chain(NEEDS_MAX, first, next).as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{form}: {diagnostics:?}");
        // The line of link `n` is `n + 3`.
        let name = format!("c{:06}", NEEDS_MAX + 1);
        let wanted = ("N0038".to_owned(), vec![(NEEDS_MAX as u64 + 4, name)]);
        assert_eq!(one_error(&chain(NEEDS_MAX + 1, first, next)), wanted, "{form}");
        assert_eq!(one_error(&chain(100_000, first, next)), wanted, "{form}");
    }
}

#[test]
fn a_chain_through_the_scopes_its_paths_name_is_one_error() {
    let links = 2_000;
    let through_member = chain(links, " := 7", |before| format!(" := again.{before}"))
        .replace("scope main;\n\n", "scope main;\nconst own := scope \"main\"; const again := own;\n");
    let through_scope = chain(links, " := scope \"main\"", |before| format!(" := {before}.c000000"));
    for source in [through_member, through_scope] {
        let (code, places) = one_error(&source.replace("\nconst c", "\npub const c"));
        assert_eq!((code.as_str(), places.len()), ("N0038", 1), "{places:?}");
    }
}

#[test]
fn a_cycle_longer_than_the_limit_is_one_error_naming_every_step_from_its_smallest_key() {
    for (form, first, next) in LINK_FORMS {
        let last = "c001000".to_owned();
        let source =
            chain(1_000, first, next).replacen(&format!("c000000{first}"), &format!("c000000{}", next(last)), 1);
        let (code, places) = one_error(&source);
        assert_eq!((code.as_str(), places.len()), ("N0036", 1_001), "{form}");
        assert_eq!(places[0], (3, "c001000".to_owned()), "{form}");
    }
}

/// Cycles that share steps: every use through which the smallest step needs itself, then what is left without it.
#[test]
fn cycles_that_share_steps_are_each_reported_once() {
    let source = "scope main;\nconst A := struct { b: B; c: C; };\nconst B := struct { a: A; c: C; };\n\
        const C := struct { a: A; b: B; };\n";
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let messages: Vec<&str> =
        diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or("")).collect();
    let wanted = ["`A` needs `B`, `B` needs `A`", "`A` needs `C`, `C` needs `A`", "`B` needs `C`, `C` needs `B`"];
    assert_eq!(messages.len(), wanted.len(), "{messages:?}");
    for (message, steps) in messages.iter().zip(wanted) {
        assert!(message.contains(steps), "{message}");
    }
}

#[test]
fn two_files_of_one_scope_path_are_one_error_naming_both() {
    let platform = platform_with_std(Seed(0));
    for (path, text) in
        [("a/b.c.nl", "scope one;\npub const f := fn() { };\n"), ("a/b/c.nl", "scope c;\npub const f := fn() { };\n")]
    {
        platform.files.write(&Path::new("/project").join(path), text.as_bytes()).expect("a write");
    }
    let source = "scope main;\n\nconst x := scope \"a/b.c\";\nconst y := scope \"a/b/c\";\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0039");
    let mut files: Vec<_> =
        diagnostics[0]["spans"].as_array().expect("spans").iter().map(|span| span["file"].clone()).collect();
    files.sort_by_key(|file| file.to_string());
    assert_eq!(files, ["/project/a/b.c.nl", "/project/a/b/c.nl"]);
}

#[test]
fn a_type_s_member_and_a_file_s_declaration_of_one_symbol_are_one_error_naming_both() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new("/project/main/b.nl"), b"scope b;\npub const f := fn() { };\n").expect("a write");
    let source = "scope main;\n\nconst other := scope \"main/b\";\nconst b := struct { };\nconst b.f := fn() { };\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0039");
    let files: Vec<_> =
        diagnostics[0]["spans"].as_array().expect("spans").iter().map(|span| span["file"].clone()).collect();
    assert_eq!(files, ["/project/main.nl", "/project/main/b.nl"]);
}

/// R-025: a function's symbol holds its parameter types and its result, so only an equal signature is a second
/// function of one symbol, whichever of several overloads has it.
#[test]
fn a_type_s_member_and_a_file_s_declaration_of_two_symbols_stand_together() {
    let run = |file: &str, member: &str| {
        let platform = platform_with_std(Seed(0));
        platform
            .files
            .write(Path::new("/project/main/b.nl"), format!("scope b;\n{file}\n").as_bytes())
            .expect("a write");
        let source = format!("scope main;\nconst other := scope \"main/b\";\nconst b := struct {{ }};\n{member}\n");
        check_run(&platform, source.as_bytes()).2
    };
    let import = "@c_import(.{ symbol = \"getpid\", library = \"c\" })";
    for (file, member) in [
        ("pub const f := fn() { };", "const b.f := fn(x: u8) { };"),
        ("pub const f := fn() -> u8 { return 1; };", "const b.f := fn() { };"),
        ("pub const f := fn() { };\npub const f := fn(x: u16) { };", "const b.f := fn(x: u8) { };"),
        (&format!("{import} pub const f: fn() -> s32;"), &format!("{import} const b.f: fn() -> s32;")),
    ] {
        assert_eq!(run(file, member), Vec::<serde_json::Value>::new(), "{file} {member}");
    }
    let overloads = "pub const f := fn() { };\npub const f := fn(x: u8) { };\npub const f := fn(x: u16) { };";
    let diagnostics = run(overloads, "const b.f := fn(x: s8) { };\nconst b.f := fn(y: u8) { };");
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0039");
    assert_eq!(places(&diagnostics[0]), [(5, "b.f".to_owned()), (3, "f".to_owned())]);
    // A signature in error has no symbol to compare.
    let diagnostics = run("pub const f := fn(x: missing) { };", "const b.f := fn(x: missing) { };");
    assert_eq!(codes_and_lines(&diagnostics).len(), 2, "{diagnostics:?}");
    assert!(diagnostics.iter().all(|diagnostic| diagnostic["code"] == "N0008"), "{diagnostics:?}");
}

#[test]
fn a_cycle_through_files_is_one_error_at_its_smallest_key() {
    let platform = platform_with_std(Seed(0));
    let left = b"scope left;\n\nconst main := scope \"main\";\npub const L: u8 = main.M;\n";
    platform.files.write(Path::new("/project/left.nl"), left).expect("a write");
    let source = b"scope main;\n\nconst left := scope \"left\";\npub const M := left.L;\nconst READS: u8 = M;\n";
    let (_, code, diagnostics) = check_run(&platform, source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0036");
    assert_eq!(places(&diagnostics[0]), [(4, "M".to_owned()), (4, "L".to_owned())]);
    assert_eq!(diagnostics[0]["spans"][0]["file"], "/project/left.nl", "left.nl sorts first");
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
