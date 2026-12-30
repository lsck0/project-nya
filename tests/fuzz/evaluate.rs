//! The reference evaluator of `fuzz::evaluate`: bodies whose runs are worked out by hand from the specs' text, so the
//! oracle the expansion is compared with is itself held to it, and nothing here reads a core tree.

use std::collections::BTreeMap;
use std::path::PathBuf;

use frontend::database::{Database, SourceText};
use frontend::loader::{Layout, Library};
use fuzz::evaluate::{Run, Stop, Value, body_run};

/// The run of `const main := fn() { <body> };` with the constant `LEVEL` 3.
fn run(body: &str) -> Run {
    let mut database = Database::new(
        Layout { library: Library::of_scopes("/", &["engine", "std"]), project: PathBuf::from("/project") },
        1,
        backend::lower::spirv_compile,
    );
    let source = format!("scope main;\n\nconst main := fn() {{ {body} }};\n");
    let edit = database.apply_edit(&[PathBuf::from("/project/main.nl")], vec![SourceText::read(source.into_bytes())]);
    let declaration = database.file_summary(edit.added[0]).declarations[0];
    let syntax = database.declaration_syntax(declaration).unwrap_or_else(|| panic!("{body} has a copy"));
    body_run(&syntax, None, &BTreeMap::from([("LEVEL".to_owned(), 3)]), &[], false, 0)
}

/// The integers `body` hands to `use`, in order, and how it ended.
fn used(body: &str) -> (Vec<i64>, Stop) {
    let Run { calls, end, .. } = run(body);
    let number = |call: &String| {
        let text = call.strip_prefix("use[Integer(").and_then(|rest| rest.strip_suffix(")]"));
        text.and_then(|text| text.parse().ok()).unwrap_or_else(|| panic!("{body} calls {call}"))
    };
    (calls.iter().map(number).collect(), end)
}

#[test]
fn a_boolean_operator_runs_its_right_side_only_where_it_decides() {
    let end = Stop::Return(Value::Unit);
    let cases: [(&str, &[i64]); 4] = [
        ("if 1 < 2 and 2 < 1 { use(1); } else { use(2); }", &[2]),
        ("if 1 < 2 or missing { use(1); }", &[1]),
        ("if 2 < 1 and missing { use(1); } else { use(2); }", &[2]),
        ("if not 2 < 1 and not (1 < 1) { use(1); }", &[1]),
    ];
    for (body, expected) in cases {
        assert_eq!(used(body), (expected.to_vec(), end.clone()), "{body}");
    }
}

#[test]
fn a_jump_leaves_the_loop_it_names() {
    let end = Stop::Return(Value::Unit);
    let cases: [(&str, &[i64]); 4] = [
        ("for x in 0 .. 3 { if x == 1 { continue; }\n use(x); }", &[0, 2]),
        ("for x in 0 .. 3 { for y in 5 .. 9 { if y == 6 { break; }\n use(x + y); } }", &[5, 6, 7]),
        ("for x in 0 .. 3 { for y in 5 .. 9 { if y == 6 { break x; }\n use(x + y); } }\n use(9);", &[5, 9]),
        ("loop:outer { while 1 < 2 { use(1); break outer; } }\n use(block:made { break made 4; });", &[1, 4]),
    ];
    for (body, expected) in cases {
        assert_eq!(used(body), (expected.to_vec(), end.clone()), "{body}");
    }
}

#[test]
fn a_limit_traps_past_its_bound_and_a_wrong_program_says_so() {
    assert_eq!(used("while 1 < 2 limit iterations 2 { use(1); }"), (vec![1, 1, 1], Stop::Trap));
    for body in ["let x := 1; x = 2;", "use(missing);", "if 1 { use(1); }"] {
        assert!(matches!(run(body).end, Stop::Wrong(_)), "{body}: {:?}", run(body));
    }
}

#[test]
fn conditions_and_lets_hold_in_order_up_to_the_first_that_fails() {
    let cases: [(&str, &[i64]); 4] = [
        ("if 1 < 2 and let x := 4 and x < 5 and let y := x + 1 { use(y); }", &[5]),
        ("if 2 < 1 and let x := missing { use(1); } else { use(2); }", &[2]),
        ("if 1 < 2 and let 3 := 4 and missing { use(1); } else { use(2); }", &[2]),
        ("if let x := 4 and 5 < x and let y := missing { use(1); } else if 1 < 2 { use(3); }", &[3]),
    ];
    for (body, expected) in cases {
        assert_eq!(used(body), (expected.to_vec(), Stop::Return(Value::Unit)), "{body}");
    }
    // A write logs itself too; each turn reads the conditions anew.
    let Run { calls, end, .. } = run("let mut i := 0; while i < 5 and let x := i + 1 and x < 3 { use(x); i = x; }");
    let expected = ["use[Integer(1)]", "write[Integer(1)]", "use[Integer(2)]", "write[Integer(2)]"];
    assert_eq!((calls, end), (expected.map(str::to_owned).to_vec(), Stop::Return(Value::Unit)));
}

#[test]
fn a_constant_in_a_pattern_is_compared_and_a_name_is_bound() {
    let cases: [(&str, &[i64]); 5] = [
        ("use(switch 3 { case LEVEL: { 1 }; case _: { 2 }; });", &[1]),
        ("use(switch 4 { case LEVEL: { 1 }; case other: { other }; });", &[4]),
        ("use(switch 4 { case LEVEL: 1; case other: other; });", &[4]),
        ("switch 3 { case whole @ LEVEL: use(whole + 1); case _: {}; }", &[4]),
        ("switch 4 { case x if x < 3: { use(1); }; case x: { use(x + 1); }; }", &[5]),
    ];
    for (body, expected) in cases {
        assert_eq!(used(body), (expected.to_vec(), Stop::Return(Value::Unit)), "{body}");
    }
}
