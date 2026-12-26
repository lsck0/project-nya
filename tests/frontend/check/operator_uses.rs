//! The operands and receivers of a use that wait for their choice, and the errors of a use that a scope beside the
//! type's takes no part in, R-116, R-192, R-282.

use super::super::check::{MAIN, codes_and_lines, project_check};
use super::uses::{body_named, database_of, errors_of, located, one};

/// Three scopes: `a` declares `P`, `b` attaches `go` and `(_ <+> _)` to it, and the main file attaches its own.
const THREE_A: (&str, &str) = ("a.nl", "scope a;\n\npub const P := struct {\n    x: u32;\n};\n");
const THREE_B: (&str, &str) = (
    "b.nl",
    "scope b;\n\nconst .{ P } := scope \"a\";\n\npub const P.go := fn(p: P, n: u32) -> u32 {\n    return n;\n};\n\n\
     @precedence(.add) pub const P.(_ <+> _) := fn(p: P, n: u32) -> u32 {\n    return n;\n};\n",
);

fn three_scopes(own: &str, statement: &str) -> Vec<(String, u64)> {
    let main = format!(
        "scope main;\n\nconst .{{ P }} := scope \"a\";\nconst b := scope \"b\";\n\n{own}\n\
         const f := fn(s: P) {{\n    {statement}\n}};\n"
    );
    let (code, diagnostics) = project_check(&[(MAIN, &main), THREE_A, THREE_B]);
    assert_eq!(code, 1, "the program has one error and the check does not crash: {diagnostics:?}");
    codes_and_lines(&diagnostics)
}

/// A function or an operator that a third scope attaches is no `N0030`, so a use that neither it nor the file's own
/// takes is the error of its own, never one lost.
#[test]
fn a_use_neither_the_files_own_nor_a_third_scopes_attachment_takes_is_one_error() {
    let go = "const P.go := fn(p: P, n: b8) -> u32 {\n    return 1;\n};\n";
    assert_eq!(three_scopes(go, "let r := s.go(s);"), [("N0012".to_owned(), 11)]);
    let plus = "@precedence(.add) const P.(_ <+> _) := fn(p: P, n: b8) -> u32 {\n    return 1;\n};\n";
    assert_eq!(three_scopes(plus, "let r := s <+> s;"), [("N0015".to_owned(), 11)]);
}

const BAGS: &str = "const Bag := struct { size: u64; };\nconst Bag.push := fn(bag: *mut Bag, by: u64) -> u64 {\n    \
    return by;\n};\nconst A := struct { k: u64; };\nconst B := struct { k: u64; };\nconst Two := struct { a: Bag; };\n\
    const Two.(_[_]) := fn(two: *Two, index: A) -> *Bag {\n    return &two.a;\n};\n\
    const Two.(_[_]) := fn(two: *mut Two, index: B) -> *mut Bag {\n    return &mut two.a;\n};\n";

/// R-282, R-278, R-194: where the method after an index writes, the index is the writing one, as for a call.
#[test]
fn an_index_as_a_methods_receiver_takes_the_writing_overload_its_method_demands() {
    let two = "let mut two: Two = .{ a = .{ size = 1 } };";
    let source =
        |statement: &str| format!("scope main;\n\n{BAGS}\nconst f := fn() {{\n    {two}\n    {statement}\n}};\n");
    assert_eq!(errors_of(&source("two[.{ k = 1 }].push(1);")).len(), 0);
    let (_, callees) = body_named(&database_of(&source("two[.{ k = 1 }].push(1);")), "f");
    let writing = "main.Two.(_[_])(*mut main.Two, main.B) -> *mut main.Bag";
    assert_eq!(
        callees.iter().rev().take(2).rev().collect::<Vec<_>>(),
        [writing, "main.Bag.push(*mut main.Bag, u64) -> u64"]
    );
    let (_, callees) = body_named(&database_of(&source("let size := two[.{ k = 1 }].size;")), "f");
    assert_eq!(callees, ["main.Two.(_[_])(*main.Two, main.A) -> *main.Bag"], "a read takes the reading one");
}

const WAITING: &str =
    "const pick := fn(n: u8) -> u8 {\n    return n;\n};\nconst pick := fn(n: u64) -> b8 {\n    return true;\n};\n";

/// R-192, R-282: the operand of a postfix operator or an index waits as any operand does, and takes the type its place
/// wants and its literal class.
#[test]
fn the_operand_of_a_postfix_operator_or_an_index_waits_for_its_choice() {
    let postfix =
        "const (_%%) := fn(a: u8) -> u8 {\n    return a;\n};\nconst (_%%) := fn(a: u32) -> u32 {\n    return a;\n};\n";
    assert_eq!(located(postfix, "", "let r: u8 = 3%%;"), []);
    assert_eq!(located(postfix, "", "let r: u32 = 3%%;"), []);
    let wide = "const (_%%) := fn(a: u32) -> u32 {\n    return a;\n};\n";
    assert_eq!(located(wide, "", "let r := 3%%;"), [], "a literal's class brings the operators of its integers");
    let only_bytes = "const (_%%) := fn(a: u8) -> u8 {\n    return a;\n};\n";
    assert_eq!(located(&format!("{WAITING}{only_bytes}"), "", "let r := pick(1)%%;"), []);
    let indexed = "const A.(_[_]) := fn(a: *A, i: u8) -> u8 {\n    return i;\n};\nconst wide := fn(n: u8) -> A {\n    return .{ x = 1 };\n};\nconst wide := fn(n: u64) -> u8 {\n    return 1;\n};\n";
    assert_eq!(located(indexed, "", "let r: u8 = wide(1)[2];"), []);
    assert_eq!(located(WAITING, "", "let r := u32.(pick(1));"), [], "only the `u8` converts into `u32`");
}

/// R-282, R-116, R-045: a count that waits is refused for the types that are no count, never as a whole.
#[test]
fn a_waiting_shift_count_keeps_the_types_that_count() {
    assert_eq!(located(WAITING, "v: u32", "let r := v << pick(1);"), []);
    assert_eq!(located(WAITING, "", "let mut x: u32 = 1;\n    x <<= pick(1);"), []);
    assert_eq!(located(WAITING, "v: u32x4", "let r := v << pick(1);"), []);
    let values = "const pick := fn(n: u8) -> u32x4 {\n    return .{ 1, 2, 3, 4 };\n};\nconst pick := fn(n: u64) -> b8 {\n    return true;\n};\n";
    assert_eq!(located(values, "v: u32x4", "let r := pick(1) << v;"), []);
}

/// R-192, R-045: an operator a program declares over a vector where the language has none is found.
#[test]
fn an_operator_a_program_declares_over_a_vector_the_language_lacks_is_found() {
    let cases = [
        ("(_ << _) := fn(a: s32x4, b: u8) -> s32x4", "v: s32x4", "let r := v << 1;"),
        ("(_ << _) := fn(a: f32x4, b: u8) -> f32x4", "v: f32x4", "let r := v << 1;"),
        ("(_ << _) := fn(a: s32x4, b: u8) -> s32x4", "v: s32x4, c: u8", "let r := v << c;"),
        ("(_ % _) := fn(a: f32x4, b: f32) -> f32x4", "v: f32x4", "let r := v % 1.0;"),
        ("(_ % _) := fn(a: f32x4, b: f32x4) -> f32x4", "v: f32x4, w: f32x4", "let r := v % w;"),
    ];
    for (operator, parameters, statement) in cases {
        let declared = format!("const {operator} {{\n    return a;\n}};\n");
        assert_eq!(located(&declared, parameters, statement), [], "{operator}: {statement}");
    }
    let signed = "const (_ << _) := fn(a: s32x4, b: u8) -> s32x4 {\n    return a;\n};\n";
    let refused = located(signed, "v: s32x4, c: s8", "let r := v << c;");
    assert_eq!(refused, one("N0015", "<<"), "a count of another type is refused still");
}

/// R-270: an operator whose body applies its own shape, unconditionally, to arguments of its own parameter types calls
/// itself for ever, which is an error whose fix adds parentheses; the same use under a condition, or over other types,
/// is none.
#[test]
fn an_operator_that_applies_its_own_shape_to_its_own_parameter_types_is_an_error() {
    let plus = |body: &str| format!("@precedence(.add) const A.(_ <+> _) := fn(a: A, b: A) -> A {{\n{body}\n}};\n");
    assert_eq!(located(&plus("    return a <+> b;"), "", ""), one("N0023", "<+>"));
    let negate = "const A.(-_) := fn(a: A) -> A {\n    return -a;\n};\n";
    assert_eq!(located(negate, "", ""), one("N0023", "-"));
    let guarded = plus("    if a.x > 3 {\n        return a <+> b;\n    }\n    return a;");
    assert_eq!(located(&guarded, "", ""), []);
    let fields = plus("    return .{ x = a.x + b.x };");
    assert_eq!(located(&fields, "", ""), []);
}

/// R-270 names the family shape `(_[_])` and the postfix operators beside the infix and prefix ones: an index and a
/// postfix operator whose body applies its own shape, unconditionally, to its own parameter types is the same error.
#[test]
fn an_index_or_postfix_operator_that_applies_its_own_shape_is_an_error() {
    let index = |body: &str| format!("const A.(_[_]) := fn(a: A, i: u32) -> u32 {{\n{body}\n}};\n");
    let found = located(&index("    return a[i];"), "", "");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["N0023"], "{found:?}");
    let guarded = index("    if i > 3 {\n        return a[i];\n    }\n    return i;");
    assert_eq!(located(&guarded, "", ""), []);
    let other = "const A.(_[_]) := fn(a: A, i: u32) -> u32 {\n    let j: u8 = 1;\n    return a[j];\n};\n\
                 const A.(_[_]) := fn(a: A, i: u8) -> u32 {\n    return 1;\n};\n";
    assert_eq!(located(other, "", ""), [], "an index over other types is another overload");
    let postfix = |body: &str| format!("const A.(_%%) := fn(a: A) -> A {{\n{body}\n}};\n");
    let found = located(&postfix("    return a%%;"), "", "");
    assert_eq!(found.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["N0023"], "{found:?}");
    let guarded = postfix("    if a.x > 3 {\n        return a%%;\n    }\n    return a;");
    assert_eq!(located(&guarded, "", ""), []);
}

/// R-101: `and` and `or` short-circuit, their right operand is lazy, so a use of the operator's own shape there is not
/// reached unconditionally; one on the left, which is eager, is.
#[test]
fn the_right_side_of_and_and_or_is_conditional_for_the_own_shape_rule() {
    let flag = |body: &str| format!("@precedence(.add) const A.(_ <+> _) := fn(a: A, b: A) -> b8 {{\n{body}\n}};\n");
    assert_eq!(located(&flag("    return a.x == 0 or (a <+> b);"), "", ""), []);
    assert_eq!(located(&flag("    return a.x == 0 and (a <+> b);"), "", ""), []);
    let left = located(&flag("    return a <+> b or a.x == 0;"), "", "");
    assert_eq!(left.iter().map(|(code, _)| code.as_str()).collect::<Vec<_>>(), ["N0023"], "{left:?}");
}
