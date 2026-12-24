//! `crates/frontend/src/interpret/report.rs`: the errors of constants without a value, R-143, R-198, R-290: what each
//! says, and the places it labels.

use frontend::diagnostic::Code;
use frontend::interpret::Cause;
use frontend::lang::TrapKind;
use fuzz::generate_body::declared;

use super::constants::{cause, labels, pairs, program, reported, value};

#[test]
fn a_constant_without_a_value_is_reported_once_and_what_reads_it_is_silent() {
    let database = program(
        "const sum := fn(left: u32, right: u32) -> u32 {\n    return left + right;\n};\n\n\
         const large: Point = .{ x = sum(4294967295, 1), y = 2 };\n\n\
         const larger: Line = .{ from = large, to = large };\n",
    );
    assert_eq!(cause(&database, "large"), Cause::Trap(TrapKind::Overflow));
    assert_eq!(cause(&database, "larger"), Cause::Broken(declared(&database, "large")));
    let [diagnostic] = &reported(&database)[..] else { panic!("one error: {:?}", reported(&database)) };
    assert_eq!(diagnostic.code, Code::EvaluationFailed);
    assert_eq!(diagnostic.message, "compile time code traps with `overflow` in `sum`, called by `large`");
    let expected = pairs(&[("traps with `overflow`", "+"), ("`large` calls here", "sum")]);
    assert_eq!(labels(&database, diagnostic), expected);
}

/// A pointer to storage that ended, one to none and a `*mut` are errors at their constant naming where the value holds
/// them, R-290, while an empty slice's start, which nothing reads through, is none.
#[test]
fn a_value_that_points_where_no_constant_may_names_the_path() {
    let database = program(
        "const meta := scope \"std/meta\";\n\n\
         const Reading := struct { count: u32; target: *u64; };\n\n\
         const Writing := struct { count: u32; target: *mut u64; };\n\n\
         const reading := fn() -> Reading {\n    let cell: u64 = 3;\n    return .{ count = 1, target = &cell };\n};\n\n\
         const writing := fn() -> Writing {\n    let mut cell: u64 = 3;\n    return .{ count = 1, target = &mut cell };\n};\n\n\
         const ended: Reading = reading();\n\n\
         const loose: Reading = .{ count = 1, target = meta.dangling(*u64) };\n\n\
         const held: Writing = writing();\n\n\
         const none: Slice(*u64) = .{};\n",
    );
    assert_eq!(value(&database, "none").bytes(), [0; 16]);
    let diagnostics = reported(&database);
    let messages: Vec<(Code, &str)> = diagnostics.iter().map(|found| (found.code, found.message.as_str())).collect();
    let nothing =
        |name: &str| format!("`{name}.target` points into storage that ended or to none, which no constant keeps");
    let writing = "`held.target` is a `*mut`, through which nothing may write a constant";
    let expected = [nothing("ended"), nothing("loose"), writing.to_owned()];
    assert_eq!(messages, expected.iter().map(|text| (Code::EvaluationFailed, text.as_str())).collect::<Vec<_>>());
}

/// Two constants of one name in two functions are told apart by the functions, so their cycle has one report.
#[test]
fn a_cycle_of_constants_with_one_name_is_reported_once() {
    let database = program(
        "const ping := fn() -> u32 {\n    const near: Point = .{ x = pong(), y = 1 };\n    return near.x;\n};\n\n\
         const pong := fn() -> u32 {\n    const near: Point = .{ x = ping(), y = 1 };\n    return near.x;\n};\n",
    );
    let [diagnostic] = &reported(&database)[..] else { panic!("one error: {:?}", reported(&database)) };
    assert_eq!(diagnostic.code, Code::NeedsItself);
    let expected = pairs(&[
        ("`near` in `ping` needs `near` in `pong` here, in `pong`", "near"),
        ("`near` in `pong` needs `near` in `ping` here, in `ping`", "near"),
    ]);
    assert_eq!(labels(&database, diagnostic), expected);
}
