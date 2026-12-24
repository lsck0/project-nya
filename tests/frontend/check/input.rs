//! The lowering's input: shapes, layouts and conversions as the checker answers them, and nothing for a body in error.

use frontend::check::{Conversion, InputMissing, Shape};
use frontend::database::Instance;
use frontend::lang::Scalar;

use crate::interpret::constants::program;

use super::super::database::{database_of, declared};
use super::places::structs_nested;

const TYPES: &str = "scope main;\n\nconst Inner := struct { byte: u8; word: u32; };\n\n\
                     const Outer := struct { inner: Inner; pointer: *Outer; };\n\n";

#[test]
fn an_aggregate_s_layout_follows_those_of_the_aggregates_it_holds() {
    let database =
        database_of(&format!("{TYPES}const f := fn(outer: Outer) -> u32 {{\n    return outer.inner.word;\n}};\n"));
    let input = database.function_input(declared(&database, "f")).expect("f checks clean");
    assert_eq!((input.parameters.as_slice(), input.result), (&[Shape::Aggregate(1)][..], Shape::Scalar(Scalar::U32)));
    let layouts: Vec<(u64, u32)> = input.aggregates.iter().map(|layout| (layout.size, layout.align)).collect();
    assert_eq!(layouts, [(8, 4), (16, 8)]);
    let parts = input.aggregate_parts(&input.aggregates[1]);
    assert_eq!(parts, [(0, Shape::Aggregate(0)), (8, Shape::Pointer)]);
    let places: Vec<Shape> = input.places.clone();
    assert_eq!(places, [Shape::Aggregate(1), Shape::Aggregate(0), Shape::Scalar(Scalar::U32)]);
}

#[test]
fn a_union_in_place_has_a_layout_after_those_of_the_structs_nested_in_it() {
    let source = "\nconst f := fn(value: *union { a: T250; }) -> union { a: T250; } {\n    return *value;\n};\n";
    let database = database_of(&format!("{}{source}", structs_nested(250, "u64")));
    let input = database.function_input(declared(&database, "f")).expect("f checks clean");
    assert_eq!(input.result, Shape::Aggregate(251));
    let parts = input.aggregate_parts(&input.aggregates[251]);
    assert_eq!(parts, [(0, Shape::Scalar(Scalar::U8)), (8, Shape::Aggregate(250))]);
}

/// Each of 250 structs holds the one before it in 60 instances of a generic, 15,250 types in all, which `NEEDS_MAX`
/// does not count: no walk over them may need a stack of their number.
#[test]
fn a_union_in_place_over_deeply_nested_instances_needs_no_stack_of_their_number() {
    let mut source =
        "scope main;\n\nconst Box := struct(T: type) { held: T; };\nconst T0 := struct { value: u64; };\n".to_owned();
    for index in 1..=250 {
        let boxed = format!("{}T{}{}", "Box(".repeat(60), index - 1, ")".repeat(60));
        source.push_str(&format!("const T{index} := struct {{ held: {boxed}; }};\n"));
    }
    source.push_str("\nconst f := fn(value: *union { a: T250; }) -> union { a: T250; } {\n    return *value;\n};\n");
    let database = database_of(&source);
    let input = database.function_input(declared(&database, "f")).expect("f checks clean");
    assert_eq!(input.result, Shape::Aggregate(250 * 61 + 1));
}

#[test]
fn a_pointer_passing_as_a_reading_one_needs_no_code() {
    let database = database_of("scope main;\n\nconst f := fn(pointer: *mut u8) -> *u8 {\n    return pointer;\n};\n");
    let input = database.function_input(declared(&database, "f")).expect("f checks clean");
    assert_ne!(input.body.types, input.body.converted, "the conversion is recorded");
    assert_eq!(input.conversions, [Conversion::Same]);
}

#[test]
fn a_body_in_error_has_no_input() {
    let database = database_of("scope main;\n\nconst f := fn(value: u8) -> *u8 {\n    return value;\n};\n");
    assert!(database.function_input(declared(&database, "f")).is_none());
}

/// A struct whose field names no type is an error where it is written, and one that holds it by value is none of its
/// own: a function over the outer one has no input. One of no bytes ends the walk over what is held all the same.
#[test]
fn a_struct_that_holds_one_in_error_or_one_of_no_bytes_ends_the_walk() {
    let held = |field: &str| {
        let source = format!(
            "scope main;\n\nconst Nothing := struct {{}};\nconst Inner := struct {{ {field} }};\n\
             const Outer := struct {{ inner: Inner; last: u8; }};\n\
             const f := fn(outer: Outer) -> u8 {{ return outer.last; }};\n"
        );
        let database = database_of(&source);
        database.function_input(declared(&database, "f")).is_some()
    };
    assert!(!held("first: u32; second: missing;"));
    assert!(held("first: Nothing;"));
    assert!(held("first: u32;"));
}

/// No code is generated for a function that another declaration duplicates, nor for one that nothing can name, R-064.
#[test]
fn a_function_nothing_can_call_has_no_input() {
    let database = program(
        "const kept := fn() -> u8 {\n    return 1;\n};\n\nconst twice := fn() -> u8 {\n    return 1;\n};\n\n\
         const twice := fn() -> u8 {\n    return 2;\n};\n\nconst _ := fn() -> u8 {\n    return 3;\n};\n",
    );
    let file = database.files()[0];
    let has_input = |name: &str| -> Vec<bool> {
        let declarations = database.declarations(file).into_iter();
        let named = declarations.filter(|&declaration| database.declaration_key(declaration).name == name);
        named.map(|declaration| database.instance_input(Instance::of(&database, declaration)).is_some()).collect()
    };
    assert_eq!(has_input("kept"), [true]);
    assert_eq!(has_input("twice"), [true, false]);
    assert_eq!(has_input("_"), [false]);
}

/// A function without an input names what is in error, at whatever depth it holds it, and a constant that gives a count
/// the error type through another declaration; one with an input names nothing.
#[test]
fn a_missing_input_names_what_is_in_error() {
    let database = database_of(
        "scope main;\n\nconst Inner := struct { second: missing; };\nconst Outer := struct { inner: Inner; };\n\
         const holds := fn(outer: Outer) -> u8 { return 1; };\nconst COUNT: u32 = missing;\n\
         const Counted := struct { bytes: u8[COUNT]; };\nconst counts := fn(counted: Counted) -> u8 { return 1; };\n\
         const calls := fn() -> u8 { return wrong(1); };\nconst wrong := fn(value: missing) -> u8 { return 1; };\n\
         const points := fn(inner: *Inner) -> u8 { return 1; };\nconst own := fn() -> u8 { return missing; };\n",
    );
    let missing = |name: &str| database.function_input_missing(declared(&database, name));
    let in_error = |name: &str| Some(InputMissing::InError(declared(&database, name)));
    assert_eq!(missing("holds"), in_error("Inner"));
    assert_eq!(missing("counts"), in_error("COUNT"));
    assert_eq!(missing("calls"), in_error("wrong"));
    assert_eq!(missing("own"), in_error("own"));
    assert_eq!(missing("wrong"), Some(InputMissing::NotLowered));
    assert_eq!(missing("points"), None);
}

/// A constant whose type is another name of nothing is in error without a word, so what reads it, or a constant that
/// reads it, names the one that reports the error.
#[test]
fn a_missing_input_follows_a_declaration_in_error_without_a_word() {
    let database = database_of(
        "scope main;\n\nconst Gone := missing;\nconst held: Gone = .{};\nconst next: Gone = held;\n\
         const read := fn() -> u8 { let value := held; return 1; };\n\
         const reads := fn() -> u8 { let value := next; return 1; };\n",
    );
    let gone = declared(&database, "Gone");
    for silent in ["held", "next"] {
        assert!(database.declaration_signature(declared(&database, silent)).diagnostics.is_empty(), "{silent}");
    }
    for name in ["read", "reads"] {
        let function = declared(&database, name);
        assert_eq!(database.function_input_missing(function), Some(InputMissing::InError(gone)), "{name}");
        assert_eq!(database.error_origin(function), Some(gone), "{name}");
    }
}
