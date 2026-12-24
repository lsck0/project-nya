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

/// A `?*T` is followed as any pointer is, R-254, R-290, wherever a constant holds it: one to storage that ended and a
/// `*mut` are errors at their path, and an absent one, even of a `?*mut T`, leads nowhere.
#[test]
fn an_optional_pointer_no_constant_may_hold_names_its_path_in_every_holder() {
    let types = "const Reading := struct { target: ?*u64; };\n\n\
                 const Writing := struct { target: ?*mut u64; };\n\n\
                 const Paired := struct { pair: (u32, ?*u64); };\n\n\
                 const Choice := union { reading: ?*u64; writing: ?*mut u64; };\n\n";
    let absent = program(&format!(
        "{types}const lone: ?*u64 = .none;\n\nconst nested: ??*u64 = .some(.none);\n\n\
         const reading: Reading = .{{ target = .none }};\n\nconst writing: Writing = .{{ target = .none }};\n\n\
         const paired: Paired = .{{ pair = (1, .none) }};\n\nconst choice: Choice = .writing(.none);\n"
    ));
    assert_eq!(reported(&absent), []);
    assert_eq!(value(&absent, "lone").bytes(), [0; 8]);
    assert_eq!(value(&absent, "nested").bytes()[0], 1, "`.some(.none)` keeps its tag");
    assert_eq!(value(&absent, "choice").bytes()[0], 1);

    let holders = [
        ("?*u64", "&cell", ".some", false),
        ("??*u64", ".some(.some(&cell))", ".some.some", false),
        ("Reading", ".{ target = &cell }", ".target.some", false),
        ("Paired", ".{ pair = (1, &cell) }", ".pair.1.some", false),
        ("Choice", ".reading(&cell)", ".reading.some", false),
        ("?*mut u64", "&mut cell", ".some", true),
        ("Writing", ".{ target = &mut cell }", ".target.some", true),
        ("Choice", ".writing(&mut cell)", ".writing.some", true),
    ];
    for (holder, built, path, is_writing) in holders {
        let database = program(&format!(
            "{types}const build := fn() -> {holder} {{\n    let mut cell: u64 = 3;\n    return {built};\n}};\n\n\
             const held: {holder} = build();\n"
        ));
        let expected = match is_writing {
            true => format!("`held{path}` is a `*mut`, through which nothing may write a constant"),
            false => format!("`held{path}` points into storage that ended or to none, which no constant keeps"),
        };
        let found: Vec<(Code, String)> =
            reported(&database).into_iter().map(|found| (found.code, found.message)).collect();
        assert_eq!(found, [(Code::EvaluationFailed, expected)], "{holder} = {built}");
    }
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
