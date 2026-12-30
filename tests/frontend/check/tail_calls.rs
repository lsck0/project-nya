//! `crates/frontend/src/check/tail_calls.rs`: which calls of a function to itself may take its frame, R-390, as the
//! interpreter and the lowering both read it.

use fuzz::generate_body::declared;

use crate::interpret::constants::program;

#[test]
fn a_self_call_takes_the_frame_where_a_return_gives_it_and_no_argument_points_into_it() {
    for (last, taken) in [
        ("return f(pointer, value - 1);", 1),
        ("return f(pointer, f(pointer, 0));", 1),
        ("return other(pointer, value);", 0),
        ("return f(pointer, value - 1) + 1;", 0),
        ("let given := f(pointer, value - 1);\n    return given;", 0),
        ("let next: u32 = 1;\n    return f(&next, value - 1);", 0),
    ] {
        let source = format!(
            "const other := fn(pointer: *u32, value: u32) -> u32 {{\n    return value;\n}};\n\n\
             const f := fn(pointer: *u32, value: u32) -> u32 {{\n    if value == 0 {{\n        return 0;\n    }}\n    \
             {last}\n}};\n"
        );
        let database = program(&source);
        let input = database.instance_input(declared(&database, "f")).expect("f checks clean");
        assert_eq!(input.self_tail_calls.len(), taken, "{last}");
    }
}
