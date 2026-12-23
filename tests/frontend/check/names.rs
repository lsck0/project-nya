//! Names in a body: a block's names end with it, and the innermost of one name is found.

use std::path::Path;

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
