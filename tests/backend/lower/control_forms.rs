//! Every control form in every place an expression stands, R-061, run at compile time and built, against
//! `fuzz::control_forms`; the order in which a form beside other operands runs, R-326; the defers and jumps of a block
//! that gives a value, R-056, R-284; and the type of branches that end differently, R-060.

use fuzz::control_forms::{FORMS, TYPED_PLACES, TYPES, form_places, form_program, untyped_form_program, untyped_forms};

use crate::{module_run, source_run_with};

use super::{database_with, exiting, program_module};

/// Each program compares a compile-time run of its functions with their calls, in `debug` and in `release`.
#[test]
fn r061_a_form_gives_its_value_in_every_place_of_an_expression() {
    for form in FORMS {
        let source = form_program(form);
        for mode in ["debug", "release"] {
            let run = source_run_with(&format!("form_{}_{mode}", form.name), source.as_bytes(), &[mode]);
            let place = usize::from(run.code).checked_sub(1).and_then(|index| form_places(form).nth(index));
            let place = place.map(|place| place.name);
            assert_eq!(run.code, 0, "{} in {place:?}, {mode}: {}\n{source}", form.name, run.stderr);
        }
    }
}

/// Literals behind branches take their type from the place, whichever that is, R-261.
#[test]
fn r061_a_form_of_literals_takes_the_type_its_place_wants() {
    for place_type in TYPES {
        for form in untyped_forms(place_type) {
            let source = untyped_form_program(form, place_type);
            for mode in ["debug", "release"] {
                let name = format!("untyped_{}_{}_{mode}", form.name, place_type.name);
                let run = source_run_with(&name, source.as_bytes(), &[mode]);
                let place = usize::from(run.code).checked_sub(1).and_then(|index| TYPED_PLACES.get(index));
                let place = place.map(|place| place.name);
                assert_eq!(run.code, 0, "{name} in {place:?}: {}\n{source}", run.stderr);
            }
        }
    }
}

const DECLARATIONS: &str = "const Pair := struct {
    left: s32;
    right: s32;
};

const digits := fn(first_digit: s32, second_digit: s32, third_digit: s32) -> s32 {
    return first_digit * 100 + second_digit * 10 + third_digit;
};

const total := fn(pair: Pair, extra: s32) -> s32 {
    return pair.left * 100 + pair.right * 10 + extra;
};

const logged := fn(log: *mut s32, digit: s32) -> s32 {
    *log = *log * 10 + digit;
    return digit;
};

const picked := fn(first: s32, second: s32) -> s32 {
    return first;
};

const picked := fn(first: s32, second: u8) -> u8 {
    return second;
};

const nothing := fn() {
};
";

/// Runs `body` over an `n: s32` with 0, 1 and 2, at compile time and built, and asserts what it returns.
fn returns(name: &str, body: &str, expected: [i32; 3]) {
    let mut declarations = format!("{DECLARATIONS}\nconst answer := fn(n: s32) -> s32 {{\n    {body}\n}};\n");
    let mut checks = String::new();
    for (argument, given) in expected.iter().enumerate() {
        declarations.push_str(&format!("const AT_{argument}: s32 = answer({argument});\n"));
        checks.push_str(&format!("    if AT_{argument} != {given}: exit({});\n", argument + 1));
        checks.push_str(&format!("    if answer({argument}) != {given}: exit({});\n", argument + 11));
    }
    let source = exiting(&declarations, &format!("{checks}    exit(0);\n"));
    let module = program_module(&database_with(source.as_bytes()), &format!("lower_forms_{name}"));
    let code = module_run(module).code;
    assert_eq!(code, Some(0), "{name}: from 1 a compile-time run, from 11 the program, was wrong\n{body}");
}

/// An operand read before a form that changes its place keeps what it read, R-326.
#[test]
fn r326_a_form_runs_in_its_turn_among_the_operands_beside_it() {
    for (name, body, expected) in [
        ("operand", "let mut a: s32 = n;\n    return a * 10 + { a = 7; a };", [7, 17, 27]),
        ("argument", "let mut a: s32 = n;\n    return digits(a, if n < 5 { a = 7; a } else { 0 }, a);", [77, 177, 277]),
        (
            "struct",
            "let mut p := Pair.{ left = 1, right = 2 };\n    return total(p, { p.left = 9; p.right });",
            [122; 3],
        ),
        (
            "field",
            "let mut p := Pair.{ left = 1, right = 2 };\n    return p.left + ({ p.left = 5; p.left }) + p.left;",
            [11; 3],
        ),
        (
            "element",
            "let mut a := s32[3].{ 1, 2, 3 };\n    let b := s32[2].{ a[1], { a[1] = 8; a[1] } };\n    return b[0] * 10 + b[1];",
            [28; 3],
        ),
        (
            "written_place",
            "let mut a := s32[3].{ 1, 2, 3 };\n    let mut i: u64 = 0;\n    a[i] = { i = 2; 9 };\n    return a[0] * 100 + a[2];",
            [903; 3],
        ),
        ("pointee", "let mut a: s32 = n;\n    let p := &mut a;\n    return *p * 10 + { *p = 4; *p };", [4, 14, 24]),
        (
            "branches",
            "let mut log: s32 = 0;\n    let v := digits(logged(&mut log, 1), if n == 1 { logged(&mut log, 2) } else { logged(&mut log, 3) }, logged(&mut log, 4));\n    return log;",
            [134, 124, 134],
        ),
        (
            "operands_after_a_jump",
            "let mut log: s32 = 0;\n    let v := block:out {\n        digits(logged(&mut log, 1), if n == 1 { break out 9; } else { logged(&mut log, 2) }, logged(&mut log, 3))\n    };\n    return log * 1000 + v;",
            [123_123, 1_009, 123_123],
        ),
        ("return", "return digits(1, if n == 1 { return 55; } else { 2 }, 3);", [123, 55, 123]),
        (
            "continue",
            "let mut sum: s32 = 0;\n    let mut i: s32 = 0;\n    while i < 5 {\n        i += 1;\n        sum += 1 + if i == 2 { continue; } else { 9 };\n    }\n    return sum;",
            [40; 3],
        ),
        (
            "break",
            "let mut sum: s32 = 0;\n    let mut i: s32 = 0;\n    while i < 5 {\n        i += 1;\n        sum += 1 + if i == 4 { break; } else { 9 };\n    }\n    return sum;",
            [30; 3],
        ),
    ] {
        returns(name, body, expected);
    }
}

/// A block's value is built before what it defers runs, and a labelled block's by whichever `break` leaves it.
#[test]
fn r061_a_block_builds_its_value_before_its_defers_run() {
    for (name, body, expected) in [
        (
            "deferred_call",
            "let mut log: s32 = 0;\n    let v := {\n        defer logged(&mut log, 1);\n        logged(&mut log, 2)\n    };\n    return log * 10 + v;",
            [212; 3],
        ),
        (
            "deferred_write",
            "let mut a: s32 = n;\n    let v := {\n        defer a = 90;\n        a\n    };\n    return v * 100 + a;",
            [90, 190, 290],
        ),
        (
            "deferred_struct",
            "let mut p := Pair.{ left = 1, right = 2 };\n    let v := {\n        defer p.left = 90;\n        p\n    };\n    return v.left * 100 + p.left;",
            [190; 3],
        ),
        (
            "deferred_break",
            "let mut a: s32 = n;\n    let v := block:out {\n        defer a = 90;\n        if n == 1 { break out a; }\n        a + 1\n    };\n    return v * 100 + a;",
            [190, 190, 390],
        ),
        (
            "deferred_return",
            "let mut a: s32 = n;\n    defer a = 90;\n    return 1 + if n == 1 { a } else { a + 1 };",
            [2, 2, 4],
        ),
        (
            "deferred_form",
            "let mut a: s32 = 0;\n    {\n        defer switch n { case 0: { a = 4; }; case _: { a = 5; }; }\n        a = 1;\n    }\n    return a;",
            [4, 5, 5],
        ),
        (
            "outer_label",
            "return block:outer {\n        let x := block:inner {\n            if n == 0 { break outer 10; }\n            if n == 1 { break inner 20; }\n            30\n        };\n        x + 1\n    };",
            [10, 21, 31],
        ),
        (
            "label_through_loops",
            "return block:out {\n        let mut i: s32 = 0;\n        while i < 9 {\n            if i == 4 { break out i + n; }\n            i += 1;\n        }\n        77\n    };",
            [4, 5, 6],
        ),
        (
            "captured",
            "let mut a := n + 1;\n    let v := [mut a] {\n        a += 5;\n        a + 1\n    };\n    return v * 100 + a;",
            [706, 807, 908],
        ),
    ] {
        returns(name, body, expected);
    }
}

/// A branch that never returns fits beside any value, a form none of whose branches ends fits any place, and branches
/// that all give `void` give `void`.
#[test]
fn r060_a_form_takes_the_type_of_the_branches_that_end() {
    for (name, body, expected) in [
        ("leaving_first", "let v := 1 + if n > 100 { exit(1) } else { n };\n    return v;", [1, 2, 3]),
        ("all_leaving", "let v: s32 = 1 + if n == 1 { return 7; } else { return 8; };\n    return v;", [8, 7, 8]),
        ("endless_loop", "let v: s32 = loop { return 5; };\n    return v;", [5; 3]),
        ("void", "let v: void = if n == 1 { nothing() } else { nothing() };\n    return n;", [0, 1, 2]),
        ("void_loop", "let v := loop { break; };\n    return n;", [0, 1, 2]),
        (
            "void_label",
            "let v := block:out {\n        if n == 1 { break out; }\n        nothing()\n    };\n    return n;",
            [0, 1, 2],
        ),
    ] {
        returns(name, body, expected);
    }
}

/// What stands before an operand that never ends runs and nothing behind it does, whichever overload would fit.
#[test]
fn r060_an_operand_that_never_ends_decides_nothing() {
    const PICKED: &str = "let mut log: s32 = 0;\n    let x := picked(logged(&mut log, n), { return log + 5; });\n";
    for (name, body, expected) in [
        ("never_literal", "let x := 1 + loop { return 3; };\n    return 9;", [3; 3]),
        ("never_branches", "let x := 1 + if n == 1 { return 7; } else { return 8; };\n    return 9;", [8, 7, 8]),
        ("never_both", "let x := ({ return 1; }) == { return 2; };\n    return 9;", [1; 3]),
        ("never_left", "let x := (({ return n; }) + 1) * 2;\n    return 9;", [0, 1, 2]),
        ("never_index", "let a := s32[2].{ 4, 5 };\n    let x := a[{ return 3; }] + 1;\n    return 9;", [3; 3]),
        ("never_lane", "let v := f32x4.{ 1, 2, 3, 4 };\n    let x := v[{ return 3; }];\n    return 9;", [3; 3]),
        ("never_written", "let mut a := s32[2].{ 4, 5 };\n    a[{ return 3; }] = 4;\n    return 9;", [3; 3]),
        ("never_compound", "let mut x: u8 = 1;\n    x += { return 3; };\n    return 9;", [3; 3]),
        ("never_shift", "let x := 1 << { return 3; };\n    return 9;", [3; 3]),
        ("never_converted", "let w := s64.({ return 3; });\n    let x := w > 3;\n    return 9;", [3; 3]),
        ("never_in_branch", "let x := if n == 1 { 1 + { return 7; } } else { n };\n    return x;", [0, 7, 2]),
        ("never_behind", "let mut a: s32 = n;\n    let x := ({ a = 4; a }) + { return a; };\n    return 9;", [4; 3]),
        ("never_argument", &format!("{PICKED}    return 9;"), [5, 6, 7]),
        (
            "never_before",
            "let mut log: s32 = 0;\n    defer log = 1;\n    let x := picked({ return log; }, logged(&mut log, 8));\n    return 9;",
            [0; 3],
        ),
    ] {
        returns(name, body, expected);
    }
}

/// The same beside the operators that negate, invert and wrap, a character, a `distinct` number and a text.
#[test]
fn an_operand_that_never_ends_ends_every_operator() {
    const LOGGED: &str = "let mut log: s32 = n;\n    let x := logged(&mut log, 1)";
    for (name, body, expected) in [
        ("never_wrapping", "let x := 1 +% { return 3; };\n    return 9;", [3; 3]),
        ("never_wrapping_behind", &format!("{LOGGED} +% {{ return log; }};\n    return 9;")[..], [1, 11, 21]),
        ("never_negated", "let x := -({ return n; });\n    return 9;", [0, 1, 2]),
        ("never_inverted", "let x := ~({ return 3; });\n    return 9;", [3; 3]),
        ("never_character", "let x := 'a' + { return 3; };\n    return 9;", [3; 3]),
        ("never_text", "let x := \"a\" == { return 3; };\n    return 9;", [3; 3]),
    ] {
        returns(name, body, expected);
    }
}
