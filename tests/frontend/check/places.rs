//! Places and structs: literals of structs and unions, a field of a struct place, and the one implicit conversion between
//! pointers.

use std::path::Path;

use frontend::check::{Shape, Type};
use frontend::layout::LayoutKind;
use frontend::loader::{Layout, Library, load};
use harness::jobs::ThreadExecutor;
use harness::sim::Seed;

use super::super::check::{LIBRARY_PATH, SOURCE_PATH, check_run, codes_and_lines, platform_with_std};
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
