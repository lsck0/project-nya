//! The functions a use may mean: those a type attaches, found once, from one scope or two, and many of one name,
//! R-186, R-222, R-282.

use super::super::check::{MAIN, codes_and_lines, project_check};
use super::uses::{
    Returns, assert_choice_waits_for_its_place, beside_struct, body_of, error_of, function, located, one,
};

#[test]
fn a_receiver_whose_two_types_attach_one_function_finds_it_once() {
    let pair = "const A.at := fn(a: *A) -> *A {\n    return a;\n};\nconst A.at := fn(a: *mut A) -> *mut A {\n    return a;\n};\n\
        const A.sum := fn(a: A) -> u32 {\n    return a.x;\n};\n";
    let errors = located(pair, "", "let mut a: A = .{ x = 1 }; let r := a.at().sum();");
    assert_eq!(errors, one("N0018", "a.at()"), "R-282: the one parameter takes both of the pair");
}

#[test]
fn a_name_of_three_thousand_overloads_is_checked() {
    assert_choice_waits_for_its_place();
    let mut source = String::from("scope main;\n\n");
    for index in 0..3_000 {
        source.push_str(&format!(
            "const T{index} := struct {{\n    x: u32;\n}};\n\n\
             const g := fn(value: T{index}) -> u32 {{\n    return {index};\n}};\n\n"
        ));
    }
    source.push_str("const f := fn(value: T1500, other: T2999) -> u32 {\n    return g(value) + g(other);\n};\n");
    let (_, callees) = body_of(&source);
    assert_eq!(callees, ["main.g(main.T1500) -> u32", "main.g(main.T2999) -> u32"], "`+` is an intrinsic");
}

/// Two scopes' functions of one signature are two, though no error stands at either, R-222.
#[test]
fn two_scopes_functions_of_one_signature_are_ambiguous_at_a_use() {
    let base = ("a.nl", "scope a;\n\npub const P := struct {\n    x: u32;\n};\n");
    let attaches = |name: &str, result: u32| {
        format!(
            "scope {name};\n\nconst .{{ P }} := scope \"a\";\n\npub const P.go := fn(p: P) -> u32 {{\n    return {result};\n}};\n"
        )
    };
    let (first, second) = (attaches("b", 1), attaches("c", 2));
    let main = "scope main;\n\nconst .{ P } := scope \"a\";\nconst b := scope \"b\";\nconst c := scope \"c\";\n\n\
        const f := fn(p: P) {\n    let r := p.go();\n};\n";
    let (_, diagnostics) = project_check(&[(MAIN, main), base, ("b.nl", &first), ("c.nl", &second)]);
    assert!(codes_and_lines(&diagnostics).contains(&("N0018".to_owned(), 8)), "{diagnostics:?}");
}

#[test]
fn an_associated_function_is_called_through_its_type_alone() {
    let made = function("A.made", "from: u32", Returns { result: "u32", value: "from" });
    let error = error_of(&beside_struct(&made, "a: A", "let r := a.made();"));
    assert_eq!((error.code.as_str(), error.primary.as_str()), ("N0008", "made"), "R-185: {}", error.message);
    assert!(error.message.contains("`A.made(...)`"), "{}", error.message);
    let beside = format!("{made}{}", function("A.made", "a: A", Returns { result: "u32", value: "a.x" }));
    let (_, callees) = body_of(&beside_struct(&beside, "a: A", "let r := a.made(); let s := A.made(1);"));
    assert_eq!(callees, ["main.A.made(main.A) -> u32", "main.A.made(u32) -> u32"]);
}
