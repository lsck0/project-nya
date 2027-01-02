//! Places and structs: literals of structs and unions, a field of a struct place, and the one implicit conversion between
//! pointers.

use std::path::Path;

use frontend::check::{Shape, Type};
use frontend::layout::LayoutKind;
use frontend::loader::{Layout, Library, load};
use harness::jobs::ThreadExecutor;
use harness::sim::Seed;

use super::super::check::{
    GEOMETRY_FIELDS, GEOMETRY_PATH, LIBRARY_PATH, NUMBERS, SOURCE_PATH, algebraic_checks_clean, algebraic_one_error,
    algebraic_reports, assert_checks, assert_one_error_at, check_one_error, check_run, checker_codes, codes_and_lines,
    diagnostic_positions, line_containing, platform_with_std, unmarked_write_code, with_meta,
};
use super::super::database::{database_of, declared};

#[test]
fn a_field_of_a_field_is_read_as_its_own_type() {
    let platform = platform_with_std(Seed(0));
    let types = "const Inner := struct {\n    narrow: u8;\n    wide: u64;\n};\n\nconst Outer := struct {\n    inner: Inner;\n};\n";
    let source =
        format!("scope main;\n\n{types}\nconst f := fn(outer: Outer) -> u64 {{\n    return outer.inner.wide;\n}};\n");
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let missing = source.replacen("inner.wide", "inner.none", 1);
    let (_, code, diagnostics) = check_run(&platform, missing.as_bytes());
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0020".to_owned(), 13)], "`Inner` has no field `none`");
}

#[test]
fn a_writing_pointer_passes_as_a_reading_one_and_never_back() {
    let platform = platform_with_std(Seed(0));
    let narrows = b"scope main;\n\nconst f := fn(pointer: *mut u8) -> *u8 {\n    return pointer;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, narrows);
    assert_eq!((code, diagnostics.len()), (0, 0), "`*mut T` narrows to `*T`, R-047: {diagnostics:?}");
    let widens = b"scope main;\n\nconst f := fn(pointer: *u8) -> *mut u8 {\n    return pointer;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, widens);
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(codes_and_lines(&diagnostics), [("N0009".to_owned(), 4)], "a reading pointer writes nothing");
}

const DECLARATIONS: &str = "scope main;

const Point := struct {
    x: u32;
    y: u32;
};

const Sample := union {
    idle;
    counted: u32;
    located: Point;
};

const f := fn() {
";

/// The codes and lines of `statement` as the one statement of a function over `DECLARATIONS`, on line 15.
fn statement_codes(statement: &str) -> Vec<(String, u64)> {
    let source = format!("{DECLARATIONS}    {statement}\n}};\n");
    let (_, _, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    codes_and_lines(&diagnostics)
}

#[test]
fn a_literal_gives_one_error_for_each_mistake() {
    for (statement, codes) in [
        ("let point: Point = .{ y = 2, x = 1 };", &[][..]),
        ("let sample: Sample = .located(.{ x = 1, y = 2 });", &[]),
        ("let point: Point = (.{ x = 1, y = 2 });", &[]),
        ("let point: Point = .{ x = 1, z = 2 };", &["N0020"]),
        ("let point: Point = .{ x = 1, x = 2 };", &["N0030"]),
        ("let point: Point = .{ x = 1 };", &["N0033"]),
        ("let point: Point = .{ x = missing, y = 2 };", &["N0008"]),
        ("let point: Point = .{ x = 1, y = 2, z = missing };", &["N0020", "N0008"]),
        ("let number: u32 = .{ x = 1 };", &["N0009"]),
        ("let sample: Sample = .{ counted = 1 };", &["N0009"]),
        ("let unknown: Missing = .{ x = 1 };", &["N0008"]),
        ("let sample: Sample = .absent;", &["N0020"]),
        ("let sample: Sample = .counted;", &["N0012"]),
        ("let sample: Sample = .counted(1, 2);", &["N0012"]),
        ("let sample: Sample = .idle();", &["N0012"]),
        ("let point: Point = .idle;", &["N0009"]),
        ("missing(.{ x = 1 }, .idle);", &["N0008"]),
    ] {
        let expected: Vec<(String, u64)> = codes.iter().map(|code| ((*code).to_owned(), 15)).collect();
        assert_eq!(statement_codes(statement), expected, "{statement}");
    }
}

#[test]
fn a_type_names_each_member_once() {
    for members in ["struct {\n    x: u32;\n    x: u8;\n}", "union {\n    x;\n    x: u8;\n}"] {
        let source = format!("scope main;\n\nconst Twice := {members};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0030".to_owned(), 5)]), "{members}");
    }
}

#[test]
fn a_place_is_written_and_pointed_to_through_mut_alone() {
    let (point, sample) = ("let mut point: Point = .{ x = 1, y = 2 };", "let fixed: Point = .{ x = 1, y = 2 };");
    for (statement, codes) in [
        (format!("{point} point = .{{ x = 3, y = point.x }};"), &[][..]),
        (format!("{point} let pointer := &mut point; (*pointer).x = 3; pointer.y = 4;"), &[]),
        (format!("{point} let pointer := &mut point; let inner := &mut pointer.x; *inner = 5;"), &[]),
        (format!("{point} let pointer := &mut point; let copy: Point = pointer; let read: *Point = pointer;"), &[]),
        (format!("{point} let pointer := &(point); let x := pointer.x + pointer.y;"), &[]),
        (format!("{sample} fixed = .{{ x = missing, y = 2 }};"), &["N0034", "N0008"]),
        (format!("{sample} let pointer := &fixed; pointer.x = 3;"), &["N0034"]),
        (format!("{sample} let pointer := &fixed; let writer := &mut pointer.x;"), &["N0034"]),
        (format!("{sample} let pointer: *mut Point = &fixed;"), &["N0009"]),
        (format!("{point} point = 4;"), &["N0009"]),
        (format!("{point} point.z = 4;"), &["N0020"]),
        ("missing = 4;".to_owned(), &["N0008"]),
        ("3 = 4;".to_owned(), &["N0034"]),
        ("let pointer := &3;".to_owned(), &["N0034"]),
        ("Point.{ x = 1, y = 2 }.x = 3;".to_owned(), &["N0034"]),
        ("let number: u32 = 3; let read := *number;".to_owned(), &["N0015"]),
        ("let number: u32 = 3; let outer := &number; let twice := &outer; let read := **twice;".to_owned(), &["N0034"]),
        ("let number: u32 = 3; let outer: **u32 = &number;".to_owned(), &["N0009"]),
        (
            "let number: u32 = 3; let inner := &number; let outer: **u32 = &inner; let read: u32 = *(*outer);"
                .to_owned(),
            &[],
        ),
        ("let number: u32 = 3; let read: u32 = *&number;".to_owned(), &[]),
        ("let number: u32 = 3; let twice := &&number;".to_owned(), &["N0034"]),
        ("let mut number: u32 = 3; let value := (number = 4);".to_owned(), &["N0003"]),
        ("let mut number: u32 = 3; number = number = 4;".to_owned(), &["N0003"]),
    ] {
        let expected: Vec<(String, u64)> = codes.iter().map(|code| ((*code).to_owned(), 15)).collect();
        assert_eq!(statement_codes(&statement), expected, "{statement}");
    }
}

/// `private`, `pub` or another language's word before a field or a variant is one error at the word, and its certain
/// fix leaves a program that checks.
#[test]
fn r028_a_visibility_word_before_a_field_is_an_error_its_certain_fix_deletes() {
    for word in ["private", "pub", "public", "protected"] {
        for (before, after) in [
            ("struct {\n    ", "health: u32;\n    mana: u32;\n}"),
            ("struct {\n    health: u32;\n    ", "mana: u32;\n}"),
            ("union {\n    ", "idle;\n    counted: u32;\n}"),
            ("union {\n    idle;\n    ", "counted: u32;\n}"),
        ] {
            let head = format!("scope main;\n\nconst Player := {before}");
            let source = format!("{head}{word} {after};\n");
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
            let [diagnostic] = diagnostics.as_slice() else { panic!("one error: {source}{diagnostics:?}") };
            assert_eq!((code, diagnostic["code"].as_str()), (1, Some("N0003")), "{source}");
            let (start, end) = (head.len() as u64, (head.len() + word.len()) as u64);
            let span = &diagnostic["spans"][0];
            assert_eq!((span["byte_start"].as_u64(), span["byte_end"].as_u64()), (Some(start), Some(end)), "{source}");
            let edits = diagnostic["edits"].as_array().expect("a diagnostic lists its edits");
            assert_eq!(edits.len(), 1, "{diagnostic}");
            assert_eq!(
                (edits[0]["applicability"].as_str(), edits[0]["text"].as_str()),
                (Some("certain"), Some("")),
                "{diagnostic}"
            );
            let (from, to) = (edits[0]["span"]["byte_start"].as_u64(), edits[0]["span"]["byte_end"].as_u64());
            let (from, to) = (from.expect("an edit has a start"), to.expect("an edit has an end"));
            let mut fixed = source.clone();
            fixed.replace_range(from as usize..to as usize, "");
            assert_eq!(fixed, format!("{head}{after};\n"));
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), fixed.as_bytes());
            assert_eq!((code, diagnostics.len()), (0, 0), "{fixed}{diagnostics:?}");
        }
    }
}

#[test]
fn a_visibility_word_before_a_field_comes_with_the_help_that_says_what_its_edit_does() {
    let source = b"scope main;\n\nconst Player := struct { pub health: u32; };\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source);
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    let helps: Vec<_> = diagnostics[0]["notes"].as_array().expect("notes").iter().collect();
    assert!(helps.contains(&&serde_json::json!({ "kind": "help", "text": "remove `pub`" })), "{helps:?}");
}

/// An operator with nothing around it reads as one without operands, R-257, which nothing declares.
#[test]
fn an_operator_without_its_operand_is_one_error() {
    for statement in [
        "value = &;",
        "value = *;",
        "let pointer := &;",
        "&;",
        "*;",
        "&*;",
        "&&;",
        "let sample: Sample = .counted(&);",
        "let point: Point = .{ x = 1, y = * };",
        "let point := Point.{ x = &, y = 2 };",
        "* = 3;",
        "value = value + &;",
        "value = * + value;",
        "value = +;",
        "{ value = &; }",
    ] {
        let source = format!("let mut value: u32 = 1; {statement}");
        assert_eq!(statement_codes(&source), [("N0015".to_owned(), 15)], "{statement}");
    }
    for written in ["*", "&", "&&", "&u64", "&mut u64", "&*u64", "*&u64", "**&&u64"] {
        let source = format!("scope main;\n\nconst f := fn(pointer: {written}) {{}};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0015".to_owned(), 3)]), "`{written}`");
        assert_eq!(statement_codes(&format!("let pointer: {written} = 3;")), [("N0015".to_owned(), 15)], "{written}");
    }
}

/// A `noreturn` value stands wherever a pointer or a struct is wanted, and gives `noreturn`.
#[test]
fn a_place_form_takes_a_value_that_never_comes() {
    for statement in [
        "let value: u32 = *stop();",
        "let value: u32 = stop().field;",
        "let value: *Point = &stop();",
        "let value: *Point = &mut stop().x;",
        "let value: *u8 = meta.element(stop(), 1);",
        "*stop() = 3;",
        "*stop() = true;",
        "stop() = \"text\";",
        "stop() = Point.{ x = 1 };",
        "stop().x = 3;",
        "stop() = 3;",
        "meta.element(stop(), 1).x = 3;",
    ] {
        let source = format!(
            "scope main;\n\nconst meta := scope \"std/meta\";\n\nconst Point := struct {{\n    x: u32;\n}};\n\n\
             @c_import const stop: fn() -> noreturn;\n\nconst f := fn() {{\n    {statement}\n}};\n"
        );
        let platform = platform_with_std(Seed(0));
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{statement}: {diagnostics:?}");
        let layout =
            Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: "/project".into() };
        let executor = ThreadExecutor::new(1);
        let database =
            load(&platform, &executor, layout, Path::new(SOURCE_PATH), backend::lower::spirv_compile).database;
        let root = database.files().iter().copied().find(|&file| database.path(file) == Path::new(SOURCE_PATH));
        let declarations = database.declarations(root.expect("the root is loaded"));
        let lowered = declarations
            .into_iter()
            .any(|found| database.declaration_key(found).name == "f" && database.function_input(found).is_some());
        assert!(lowered, "{statement}: a function that checks is lowered");
    }
}

/// A type inferred one level deeper by each `let` passes what a program may write; its name is cut, and nothing that
/// walks it needs a stack of its depth.
#[test]
fn a_type_deeper_than_any_written_one_is_named_up_to_a_depth() {
    let mut source = "scope main;\n\nconst f := fn() {\n    let a0: u64 = 1;\n".to_owned();
    for index in 1..=20_000 {
        source.push_str(&format!("    let a{index} := &a{};\n", index - 1));
    }
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), format!("{source}}};\n").as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let refused = format!("{source}    let last: u8 = a20000;\n}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), refused.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0009".to_owned(), 20_005)]));
    let found = format!("expected `u8`, found `{}...`", "*".repeat(256));
    assert_eq!(diagnostics[0]["message"].as_str(), Some(found.as_str()));
}

/// `const T<n>` down to `const T1`, each a struct of the next, and `T0` with one field of `innermost`.
pub(super) fn structs_nested(count: usize, innermost: &str) -> String {
    let mut source = "scope main;\n\n".to_owned();
    for index in (1..=count).rev() {
        source.push_str(&format!("const T{index} := struct {{ held: T{}; }};\n", index - 1));
    }
    source.push_str(&format!("const T0 := struct {{ value: {innermost}; }};\n"));
    source
}

/// Structs that hold one another 20,000 deep, the outermost first, need no stack of their number: they are one error,
/// the first one that needs too many others in a row, and a cycle through more of them than layouts nest is found from
/// wherever it is entered.
#[test]
fn a_chain_of_structs_needs_no_stack_of_its_length() {
    let used = "\nconst f := fn(value: *T20000) -> T20000 {\n    return value;\n};\n";
    let source = format!("{}{used}", structs_nested(20_000, "u64"));
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (1, 1), "{diagnostics:?}");
    assert_eq!(diagnostics[0]["code"], "N0043");
    let database = database_of(&structs_nested(2_000, "T2000"));
    for name in ["T2000", "T0", "T7"] {
        let written = Type::named(&database, declared(&database, name));
        assert_eq!(database.type_layout(written).kind, LayoutKind::Cyclic, "{name} holds itself");
    }
}

/// A storage names its element's layout, so the longest chain of structs that has one is laid out from the inside.
#[test]
fn a_storage_adds_the_layouts_its_element_holds_before_its_own() {
    let used = "\nconst meta := scope \"std/meta\";\n\
        const f := fn(value: meta.storage(T250, 1)) -> u32 {\n    return 0;\n};\n";
    let source = format!("{}{used}", structs_nested(250, "u64"));
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
    let layout = Layout { library: Library::of_scopes(LIBRARY_PATH, &["engine", "std"]), project: "/project".into() };
    let database =
        load(&platform, &ThreadExecutor::new(1), layout, Path::new(SOURCE_PATH), backend::lower::spirv_compile)
            .database;
    let root = database.files().iter().copied().find(|&file| database.path(file) == Path::new(SOURCE_PATH));
    let declarations = database.declarations(root.expect("the root is loaded"));
    let found = declarations.into_iter().find(|&found| database.declaration_key(found).name == "f");
    let input = database.function_input(found.expect("`f` is declared")).expect("the body is clean");
    let layouts = &input.aggregates;
    assert_eq!(layouts.len(), 252, "each struct from the innermost on, then the storage");
    assert_eq!(input.storage_element(&layouts[251]), Some(Shape::Aggregate(250)));
}

/// A long cycle entered through structs outside it: a chain that ends as deep as layouts nest, one short of it, one
/// past it and far past it. Each struct of the chain and of the cycle has no layout, and one that the cycle only follows
/// has its own.
#[test]
fn a_cycle_entered_from_outside_needs_no_stack_of_its_length() {
    for chain in [63, 64, 65, 200] {
        let mut source = structs_nested(20_000, "T20000");
        source.push_str("const Plain := struct { value: u64; };\n");
        source.push_str("const S0 := struct { plain: Plain; held: T20000; again: T7; };\n");
        for index in 1..=chain {
            source.push_str(&format!("const S{index} := struct {{ held: S{}; }};\n", index - 1));
        }
        let database = database_of(&source);
        let kind = |name: &str| database.type_layout(Type::named(&database, declared(&database, name))).kind.clone();
        for name in [&format!("S{chain}"), "S1", "S0", "T20000", "T0", "T7", "T10000"] {
            assert_eq!(kind(name), LayoutKind::Cyclic, "{name}, entered through a chain of {chain}");
        }
        assert_eq!(kind("Plain"), LayoutKind::Struct { offsets: vec![0] });
    }
}

/// One token of joined pointer operators is as deep as its symbols, in an expression and in a type.
#[test]
fn joined_pointer_operators_count_against_the_nesting_limit() {
    for symbols in [257, 100_000] {
        let (reads, stars) = ("*&".repeat(symbols / 2 + 1), "*".repeat(symbols));
        for source in [
            format!("scope main;\n\nconst f := fn(x: u32) {{ let y: u32 = {reads}x; }};\n"),
            format!("scope main;\n\nconst f := fn(x: {stars}u32) {{}};\n"),
            format!("scope main;\n\nconst S := struct {{ x: {stars}mut u32; }};\n"),
        ] {
            let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
            let codes = codes_and_lines(&diagnostics);
            assert_eq!((code, codes), (1, vec![("N0004".to_owned(), 3)]), "{symbols} joined symbols");
        }
    }
    let source = format!(
        "scope main;\n\nconst f := fn(x: u32, p: {}u32) {{ let y: u32 = {}x; }};\n",
        "*".repeat(200),
        "*&".repeat(100)
    );
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 0), "{diagnostics:?}");
}

#[test]
fn an_operand_and_a_conversion_read_a_pointer() {
    for (statement, codes) in [
        ("let sum := pointer + 1;", &[][..]),
        ("let sum := 1 + pointer;", &[]),
        ("let sum := pointer + pointer;", &[]),
        ("let sum := *pointer + number;", &[]),
        ("let sum := number + *pointer;", &[]),
        ("let wide := u64.(pointer);", &[]),
        ("let wide := u64.(*pointer);", &[]),
        ("let sum := pointer + true_name;", &["N0008"]),
    ] {
        let source = format!("let number: u32 = 3; let pointer := &number; {statement}");
        let expected: Vec<(String, u64)> = codes.iter().map(|code| ((*code).to_owned(), 15)).collect();
        assert_eq!(statement_codes(&source), expected, "{statement}");
    }
}

#[test]
fn r047_only_a_let_mut_local_is_reassigned() {
    let platform = platform_with_std(Seed(0));
    let mutable = b"scope main;\n\nconst main := fn() {\n    let mut count: u32 = 0;\n    count = 1;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, mutable);
    assert_eq!((code, diagnostics.len()), (0, 0), "a let mut local is reassigned: {diagnostics:?}");
    let unmarked = unmarked_write_code(&platform);
    let parameter = b"scope main;\n\nconst bump := fn(count: u32) {\n    count = 2;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, parameter);
    assert_eq!((code, diagnostics.len()), (1, 1), "a parameter is a read-only local: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(4, 5)], "the error is at the assigned place");
    assert_eq!(
        checker_codes(&diagnostics),
        std::slice::from_ref(&unmarked),
        "writing a parameter is an unmarked write"
    );
    let fixed_field = b"scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\nconst main := fn() {\n    let point: Point = .{ x = 1, y = 2 };\n    point.x = 3;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, fixed_field);
    assert_eq!((code, diagnostics.len()), (1, 1), "a field of a let local is never written: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(10, 5)], "the error is at the written field");
    assert_eq!(
        checker_codes(&diagnostics),
        std::slice::from_ref(&unmarked),
        "writing a let local's field is an unmarked write"
    );
    let parameter_field = b"scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\nconst f := fn(point: Point) {\n    point.x = 3;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, parameter_field);
    assert_eq!((code, diagnostics.len()), (1, 1), "a field of a by-value parameter is never written: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(9, 5)], "the error is at the written field");
    assert_eq!(
        checker_codes(&diagnostics),
        std::slice::from_ref(&unmarked),
        "writing a parameter's field is an unmarked write"
    );
    let mutable_field = b"scope main;\n\nconst Point := struct {\n    x: u32;\n    y: u32;\n};\n\nconst main := fn() {\n    let mut point: Point = .{ x = 1, y = 2 };\n    point.x = 3;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, mutable_field);
    assert_eq!((code, diagnostics.len()), (0, 0), "a field of a let mut local is written: {diagnostics:?}");
}

#[test]
fn r047_a_star_mut_pointer_writes_and_a_star_pointer_only_reads() {
    let platform = platform_with_std(Seed(0));
    let writing = b"scope main;\n\nconst Sensor := struct {\n    reading: u32;\n};\n\nconst clear := fn(sensor: *mut Sensor, slot: *mut u32) {\n    sensor.reading = 0;\n    *slot = 0;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, writing);
    assert_eq!((code, diagnostics.len()), (0, 0), "a *mut T writes what it reaches: {diagnostics:?}");
    let reading = b"scope main;\n\nconst Sensor := struct {\n    reading: u32;\n};\n\nconst clear := fn(sensor: *Sensor, slot: *u32) {\n    sensor.reading = 0;\n    *slot = 0;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, reading);
    assert_eq!((code, diagnostics.len()), (1, 2), "a *T writes neither a field nor its pointee: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(8, 5), (9, 5)], "each error is at its written place");
    let unmarked = unmarked_write_code(&platform);
    assert_eq!(checker_codes(&diagnostics), [unmarked.clone(), unmarked], "each write through a *T is unmarked");
}

#[test]
fn r047_a_star_mut_pointer_passes_as_a_star_pointer_never_back() {
    let platform = platform_with_std(Seed(0));
    let calls = b"scope main;\n\nconst look := fn(value: *u32) {};\n\nconst change := fn(value: *mut u32) {};\n\nconst main := fn() {\n    let mut count: u32 = 0;\n    look(&mut count);\n    look(&count);\n    change(&mut count);\n    change(&count);\n};\n";
    let (_, code, diagnostics) = check_run(&platform, calls);
    assert_eq!((code, diagnostics.len()), (1, 1), "only a *T for a *mut T is refused: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(12, 12)], "the error is at the argument");
    let refusal = checker_codes(&diagnostics).remove(0);
    assert_ne!(refusal, unmarked_write_code(&platform), "a *T for a *mut T is a type error, no unmarked write");
}

#[test]
fn r247_meta_element_steps_a_pointer_keeping_its_mut() {
    let platform = platform_with_std(Seed(0));
    let stepping = b"scope main;\n\nconst meta := scope \"std/meta\";\n\nconst Reading := struct {\n    value: u64;\n};\n\nconst second := fn(readings: *Reading) -> u64 {\n    return meta.element(readings, 1).value;\n};\n\nconst clear := fn(readings: *mut Reading) {\n    meta.element(readings, 1).value = 0;\n};\n\nconst spoil := fn(readings: *Reading) {\n    meta.element(readings, 1).value = 0;\n};\n";
    let (_, code, diagnostics) = check_run(&platform, stepping);
    assert_eq!((code, diagnostics.len()), (1, 1), "an element of a *T is read only: {diagnostics:?}");
    assert_eq!(diagnostic_positions(&diagnostics), [(18, 5)], "the error is at the written element's field");
    let unmarked = unmarked_write_code(&platform);
    assert_eq!(checker_codes(&diagnostics), [unmarked], "writing an element of a *T is an unmarked write");
}

#[test]
fn r028_fields_read_anywhere_and_write_only_through_mut() {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(GEOMETRY_PATH), GEOMETRY_FIELDS).expect("the simulated file system writes");
    let reached = br#"scope main;

const geometry := scope "geometry";

const sum := fn(point: *geometry.Point) -> s32 {
    return point.x + point.y;
};

const moved := fn(point: *mut geometry.Point) {
    point.x = point.y;
};

const radius := fn(shape: geometry.Shape) -> s32 {
    return switch shape {
        case .circle(value): { value };
        case .empty: { 0 };
    };
};

const main := fn() {
    let mut point: geometry.Point = .{ x = 1, y = 2 };
    point.y = point.x;
    moved(&mut point);
    let total := sum(&point);
    let size := radius(.circle(3));
};
"#;
    let (_, code, diagnostics) = check_run(&platform, reached);
    assert_eq!((code, diagnostics.len()), (0, 0), "fields of another scope's types read and write: {diagnostics:?}");
    let local = br#"scope main;

const geometry := scope "geometry";

const main := fn() {
    let point: geometry.Point = .{ x = 1, y = 2 };
    point.y = 3;
};
"#;
    check_one_error(&platform, local, "point.y = 3;", "a field of a local without `mut` is read-only");
    let pointer = br#"scope main;

const geometry := scope "geometry";

const moved := fn(point: *geometry.Point) {
    point.x = 3;
};
"#;
    check_one_error(&platform, pointer, "point.x = 3;", "a field reached through a `*T` is read-only");
}

#[test]
fn r113_address_of_gives_pointer_and_mut_only_through_mut() {
    let platform = platform_with_std(Seed(0));
    let places = br"scope main;

const LIMIT: s32 = 3;

const Point := struct {
    x: s32;
    y: s32;
};

const moved := fn(point: *mut Point) {
    let x := &mut point.x;
    *x = 3;
};

const main := fn() {
    let mut count: s32 = 1;
    let reader := &count;
    let writer := &mut count;
    *writer = 2;
    let read: s32 = *reader;
    let mut point: Point = .{ x = 1, y = 2 };
    let field := &mut point.y;
    *field = 4;
    moved(&mut point);
    let view := &point;
    let x: s32 = view.x;
    let whole: Point = *view;
    let ceiling: *s32 = &LIMIT;
    let bound: s32 = *ceiling;
};
";
    let (_, code, diagnostics) = check_run(&platform, places);
    assert_eq!(
        (code, diagnostics.len()),
        (0, 0),
        "`&` and `&mut` over locals and fields and `&` of a constant check: {diagnostics:?}"
    );
    let constant = b"scope main;\n\nconst LIMIT: s32 = 3;\n\nconst main := fn() {\n    let writer := &mut LIMIT;\n};\n";
    check_one_error(&platform, constant, "&mut LIMIT", "a constant is read-only memory, so `&mut` of it is an error");
    let local = b"scope main;\n\nconst main := fn() {\n    let count: s32 = 1;\n    let writer := &mut count;\n};\n";
    check_one_error(&platform, local, "&mut count", "`&mut` needs a `let mut` local");
    let field = br"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const main := fn() {
    let point: Point = .{ x = 1, y = 2 };
    let writer := &mut point.x;
};
";
    check_one_error(&platform, field, "&mut point.x", "`&mut` of a field needs it reached through `mut`");
    let through = br"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const moved := fn(point: *Point) {
    let writer := &mut point.x;
};
";
    check_one_error(&platform, through, "&mut point.x", "`&mut` of a field through a `*T` is an error");
    let write = br"scope main;

const main := fn() {
    let mut count: s32 = 1;
    let reader := &count;
    *reader = 2;
};
";
    check_one_error(&platform, write, "*reader = 2;", "a `*T` writes nothing");
    let deep = br"scope main;

const Point := struct {
    x: s32;
    y: s32;
};

const deep := fn(pointer: *Point) -> s32 {
    let inner: *Point = pointer;
    let outer := &inner;
    return outer.x;
};
";
    check_one_error(&platform, deep, "return outer.x;", "an expression dereferences at most one level");
}

#[test]
fn r283_pointer_read_where_value_is_wanted_checks() {
    let platform = platform_with_std(Seed(0));
    let read = br"scope main;

const pointee := fn(pointer: *s32) -> s32 {
    return pointer;
};

const doubled := fn(value: s32) -> s32 {
    return value + value;
};

const main := fn() {
    let mut count: s32 = 3;
    let pointer := &count;
    let copy: s32 = pointer;
    let again := pointee(pointer);
    let twice := doubled(pointer);
    let writer := &mut count;
    let held: s32 = writer;
    *writer = copy;
};
";
    let (_, code, diagnostics) = check_run(&platform, read);
    assert_eq!((code, diagnostics.len()), (0, 0), "a `*s32` and a `*mut s32` read as an `s32`: {diagnostics:?}");
    let pointee = br"scope main;

const main := fn() {
    let count: s32 = 3;
    let pointer := &count;
    let copy: u32 = pointer;
};
";
    check_one_error(&platform, pointee, "let copy: u32", "the read gives the pointee's type, an s32 for a u32");
    let write = br"scope main;

const main := fn() {
    let mut count: s32 = 3;
    let mut writer := &mut count;
    writer = 4;
};
";
    check_one_error(&platform, write, "writer = 4;", "a write goes through `*`, never through the read");
}

#[test]
fn r113_address_of_an_indexed_element_is_mut_only_through_mut() {
    let platform = platform_with_std(Seed(0));
    let taken = with_meta(&format!(
        "{NUMBERS}const read_first := fn(values: *s32[4]) -> *s32 {{
    return &values[0];
}};

const write_first := fn(values: *mut s32[4]) -> *mut s32 {{
    return &mut values[0];
}};

const write_slice := fn(values: Slice(*mut s32)) -> *mut s32 {{
    return &mut values[0];
}};

const main := fn() {{
    let mut values: s32[4] = numbers();
    let reading: *s32 = &values[1];
    let writing: *mut s32 = &mut values[2];
    *writing = 5;
    let first := read_first(&values);
    let written := write_first(&mut values);
    let through := write_slice(values[..]);
}};
"
    ));
    assert_checks(&platform, taken.as_bytes(), "`&` and `&mut` take an indexed element's pointer");
    let let_local = with_meta(&format!(
        "{NUMBERS}const main := fn() {{
    let values: s32[4] = numbers();
    let reading: *s32 = &values[1];
    let writing: *mut s32 = &mut values[2];
}};
"
    ));
    assert_one_error_at(
        &platform,
        let_local.as_bytes(),
        line_containing(&let_local, "&mut values[2]"),
        "`&mut` on an element of a `let` array",
    );
    let read_pointer = with_meta(
        "const write_first := fn(values: *s32[4]) -> *mut s32 {
    return &mut values[0];
};
",
    );
    assert_one_error_at(
        &platform,
        read_pointer.as_bytes(),
        line_containing(&read_pointer, "&mut values[0]"),
        "`&mut` on an element through a `*` pointer",
    );
    let read_slice = with_meta(
        "const write_first := fn(values: Slice(*s32)) -> *mut s32 {
    return &mut values[0];
};
",
    );
    assert_one_error_at(
        &platform,
        read_slice.as_bytes(),
        line_containing(&read_slice, "&mut values[0]"),
        "`&mut` on an element of a reading slice",
    );
}

#[test]
fn r239_b1_is_read_and_written_by_value_and_widens_to_b8() {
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

const Tile := struct {
    visible: b1;
    solid: b1;
    selected: b1;
    height: u8;
};

const reveal := fn(tile: *mut Tile) {
    tile.visible = true;
    tile.selected = true;
};

const passes := fn(open: b8) -> b8 {
    return open;
};

const main := fn() {
    let mut tile: Tile = .{ visible = false, solid = true, selected = false, height = 3 };
    reveal(&mut tile);
    report(tile.visible and tile.selected, "a *mut to its struct writes a b1");
    report(tile.solid and tile.height == 3, "the other fields keep their values");
    report(passes(tile.solid), "a b1 passes for a b8");
    let wide: b8 = tile.visible;
    report(wide, "a b1 widens to b8 in an initializer");
    if tile.visible and not tile.solid {
        report(false, "if, and, or and not read a b1");
    } else {
        report(tile.visible or tile.solid, "if, and, or and not read a b1");
    }
    let mut flags := meta.zero(b1[192]);
    flags[3] = true;
    flags[63] = true;
    flags[64] = true;
    flags[130] = true;
    let copied := flags[3];
    flags[3] = false;
    report(copied and not flags[3], "an element of b1[N] is read by value");
    report(flags[63] and not flags[0] and not flags[62], "each element is its own bit");
    report(flags[64] and flags[130] and not flags[65] and not flags[129] and not flags[131], "bits past a word read");
};
"#;
    algebraic_reports(
        "r239_b1_values",
        source,
        &[
            "a *mut to its struct writes a b1",
            "the other fields keep their values",
            "a b1 passes for a b8",
            "a b1 widens to b8 in an initializer",
            "if, and, or and not read a b1",
            "an element of b1[N] is read by value",
            "each element is its own bit",
            "bits past a word read",
        ],
    );
}

#[test]
fn r239_b1_has_no_address() {
    let whole = "scope main;

const Tile := struct {
    visible: b1;
    height: u8;
};

const height_of := fn(tile: *Tile) -> u8 {
    return tile.height;
};

const raised := fn(given: Tile) -> u8 {
    let tile := given;
    let height := &tile.height;
    return height_of(&tile) + *height;
};
";
    algebraic_checks_clean(whole, "& takes the struct and its other fields");
    let field = "scope main;

const Tile := struct {
    visible: b1;
    height: u8;
};

const shown := fn(tile: *Tile) -> b8 {
    let visible := &tile.visible;
    return *visible;
};
";
    algebraic_one_error(field, Some("&tile.visible"), &[], "& on a b1 field");
    let element = "scope main;

const meta := scope \"std/meta\";

const flipped := fn() -> b8 {
    let mut flags := meta.zero(b1[8]);
    let flag := &mut flags[2];
    *flag = true;
    return flags[2];
};
";
    algebraic_one_error(element, Some("&mut flags[2]"), &[], "&mut on an element of b1[N]");
}

#[test]
fn r239_bit_views_are_std_bits_and_slice_of_b1_cannot_exist() {
    let views = "scope main;

const bits := scope \"std/bits\";
const iter := scope \"std/iter\";

const solid_count := fn(walls: bits.BitSlice) -> u64 {
    return bits.ones(walls) |> iter.count();
};

const both_set := fn(walls: bits.BitSlice, flags: bits.BitSet, index: u64) -> b8 {
    return walls[index] and flags[index];
};
";
    algebraic_checks_clean(views, "BitSlice and BitSet index, and bits.ones walks the set bits");
    let slice = "scope main;

const first := fn(flags: Slice(*b1)) -> b8 {
    return flags[0];
};
";
    algebraic_one_error(slice, Some("Slice(*b1)"), &[], "Slice(*b1) cannot exist");
}
