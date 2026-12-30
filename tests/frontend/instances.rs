//! `crates/frontend/src/instances.rs`: which instances a program may have, R-311, and what else is reported beside those
//! it may not.

mod graph;
mod growth;

use super::check::depth::{checked, program, row_of_calls};

/// The most work a check of a program takes whose instances double until they are refused.
const DOUBLING_WORK_MAX: u64 = 300_000;

/// A program that ends is accepted however many instances one function has, however long the row of calls to them is
/// and whichever declaration stands first, R-311.
#[test]
fn a_program_that_ends_is_accepted_in_any_order() {
    let functions: String = (0..65).map(|index| format!("const g{index} := fn(value: b8) {{ }};\n")).collect();
    let calls: String = (0..65).map(|index| format!(" apply(value, g{index});")).collect();
    let applied = format!(
        "{}{functions}const apply := fn(value: $T, $f: fn(value: T)) {{ f(value); }};\n\
         const spread := fn(value: b8) {{{calls} }};",
        row_of_calls(80)
    );
    let near = "const near := fn() { h40(true); };";
    let far = "const far := fn() { h0(true); };";
    for (first, second) in [(near, far), (far, near)] {
        let source = program(&format!("{applied}\n{first}\n{second}"), "apply(true, spread);");
        assert_eq!(checked(&source).errors, [], "{first}");
    }
}

/// Instances that double at each level and end at last are refused once they are over more than 4,096 lists of
/// arguments, whether a list grows by what nests in it or by its length, R-311.
#[test]
fn instances_that_double_too_often_are_one_error() {
    let doubling = |levels: usize| {
        let level = |index: usize| {
            let next = index + 1;
            format!(
                "const d{index} := fn(T: type, value: T) {{ d{next}(*T, &value); let held: ?T = value; \
                 d{next}(?T, held); }};\n"
            )
        };
        (0..levels).map(level).collect::<String>() + &format!("const d{levels} := fn(T: type, value: T) {{ }};\n")
    };
    let lengthening = |levels: usize| {
        let level = |index: usize| {
            let parameters: Vec<String> = (0..index).map(|place| format!("p{place}: $T{place}")).collect();
            let passed: String = (0..index).map(|place| format!("p{place}, ")).collect();
            let next = index + 1;
            let calls = format!("d{next}({passed}true); d{next}({passed}u8.(1));");
            let calls = if index < levels { calls } else { String::new() };
            format!("const d{index} := fn({}) {{ {calls} }};\n", parameters.join(", "))
        };
        (0..=levels).map(level).collect::<String>()
    };
    assert_eq!(checked(&program(&doubling(11), "d0(b8, true);")).errors, []);
    for (levels, calls, called) in [(doubling(40), "d0(b8, true);", "d0"), (lengthening(30), "d0();", "d1")] {
        let refused = checked(&program(&levels, calls));
        assert_eq!(refused.errors.len(), 1, "{:?}", refused.messages);
        let message = format!(
            "this call of `{called}` leads to instances over more than 4096 lists of arguments, each written over the \
             one before"
        );
        assert_eq!(refused.messages[0], message);
        assert!(refused.work < DOUBLING_WORK_MAX, "{}", refused.work);
    }
}

/// Calls with arguments of their own add up and do not multiply, so that no number of them is refused, R-311.
#[test]
fn calls_of_their_own_arguments_are_no_growth() {
    const DEEP: &str = "************u8";
    let functions = |written: &str| -> String {
        (0..520).map(|index| format!("const g{index} := fn(value: {written}) {{ }};\n")).collect()
    };
    let calls = |call: &dyn Fn(usize) -> String| -> String { (0..520).map(call).collect() };
    let row =
        format!("{}const all := fn(v: {DEEP}) {{ {} }};", functions("$T"), calls(&|index| format!("g{index}(v); ")));
    let callbacks = format!(
        "const apply := fn(value: $T, $f: fn(item: T)) {{ f(value); }};\n{}const all := fn(v: {DEEP}) {{ {} }};",
        // A bare `$T` reads the outermost pointer, R-283.
        functions(&DEEP[1..]),
        calls(&|index| format!("apply(v, g{index}); "))
    );
    for declarations in [row, callbacks] {
        assert_eq!(checked(&program(&declarations, "")).errors, []);
    }
}

/// An argument that a body or a clause writes of a type of its own is no growth over the body's argument of the same
/// type, and one that follows from it is, R-311.
#[test]
fn an_argument_of_the_same_type_by_chance_is_no_growth() {
    // Types of `*` and `?` over `base`, each another one.
    let types = |base: &str, count: usize| -> Vec<String> {
        let wraps = |index: usize| (0..13).map(move |bit| if index >> bit & 1 == 1 { '*' } else { '?' });
        (0..count).map(|index| format!("?{}{base}", wraps(index).collect::<String>())).collect()
    };
    let calls = |base: &str| -> String {
        let call = |(index, written): (usize, String)| format!("let a{index}: {written} = .none; take(a{index}); ");
        types(base, 4_200).into_iter().enumerate().map(call).collect()
    };
    let called =
        |base: &str| format!("const take := fn(value: $T) {{ }};\nconst all := fn(value: $T) {{ {} }};", calls(base));
    let clause = |base: &str| {
        format!(
            "const take := fn(value: ?$T) requires ok(T) {{ }};\nconst ok := fn(T: type) -> b8 {{ return true; }};\n\
             const all := fn(value: $T) requires big(T) {{ }};\nconst big := fn(T: type) -> b8 {{ {} return true; }};",
            calls(base)
        )
    };
    for given in ["true", "u8.(1)"] {
        for declarations in [called("u8"), clause("u8")] {
            assert_eq!(checked(&program(&declarations, &format!("all({given});"))).errors, [], "{given}");
        }
        for (declarations, code) in [(called("T"), "N0050"), (clause("T"), "N0012")] {
            let refused = checked(&program(&declarations, &format!("all({given});")));
            assert_eq!(refused.errors, [(code.to_owned(), "all".to_owned())], "{given}: {:?}", refused.messages);
        }
    }
}

/// Functions without end hide no error that is independent of them, and are one error for each cause, R-142.
#[test]
fn endless_functions_leave_the_other_errors_of_the_program() {
    let marked = |code: &str, text: &str| (code.to_owned(), text.to_owned());
    let bad = "const bad := fn(value: $T) -> u32 { return value; };\n\
               const grow := fn(value: $T) { let held: ?T = value; grow(held); };";
    let divided = "const divide := fn(value: $T, n: u32) -> u32 { return 1 / n; };\nconst NONE := divide(true, 0);\n\
                   const grow := fn(value: $T) { let held: ?T = value; grow(held); };";
    let two = "const grow := fn(value: $T) { let held: ?T = value; grow(held); };\n\
               const other := fn(value: $T) { let held: ?T = value; other(held); };";
    for (declarations, statements, expected) in [
        (bad, "bad(true); grow(true);", [marked("N0009", "value"), marked("N0050", "grow")]),
        (divided, "grow(true); let none := NONE;", [marked("N0048", "/"), marked("N0050", "grow")]),
        (two, "grow(true); other(true);", [marked("N0050", "grow"), marked("N0050", "other")]),
    ] {
        let checked = checked(&program(declarations, statements));
        assert_eq!(checked.errors, expected, "{declarations}: {:?}", checked.messages);
    }
}
