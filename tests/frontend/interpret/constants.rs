//! Constants whose value a body gives, R-070: what each evaluates to, one read by another, the report of one that has
//! no value and of one that needs itself, R-198, and the one form of a NaN in an interned value, R-289.

use std::path::Path;
use std::sync::Arc;

use frontend::check::Type;
use frontend::database::{Database, SourceText, name_text};
use frontend::diagnostic::{Code, Diagnostic};
use frontend::interpret::{Cause, Evaluation, Object, Pointer, Value, value_intern};
use frontend::lang::{Scalar, TrapKind};
use fuzz::generate_body::{database_of, database_with, declared, named};
use harness::sim::{FileSystem, RealFileSystem};

const TYPES: &str = "scope main;\n\nconst Point := struct { x: u32; y: u8; };\n\n\
                     const Line := struct { from: Point; to: Point; };\n\n\
                     const Link := struct { value: u32; to: *Point; };\n\n";

fn program(constants: &str) -> Database {
    let core = RealFileSystem::new().read(Path::new("std/core.nl")).expect("the prelude reads");
    let meta = RealFileSystem::new().read(Path::new("std/meta.nl")).expect("std/meta reads");
    database_with(&format!("{TYPES}{constants}"), &[("core.nl", &core), ("meta.nl", &meta)])
}

fn evaluated(database: &Database, name: &str) -> Evaluation {
    database.constant_value(declared(database, name)).as_ref().clone()
}

fn value(database: &Database, name: &str) -> Value {
    evaluated(database, name).outcome.unwrap_or_else(|failure| panic!("`{name}`: {failure:?}"))
}

fn cause(database: &Database, name: &str) -> Cause {
    evaluated(database, name).outcome.expect_err("the constant has no value").cause
}

/// The diagnostics of the program's own file, once it is known to parse.
fn reported(database: &Database) -> Vec<Diagnostic> {
    let file = database.files()[0];
    assert_eq!(database.file_diagnostics(file).as_slice(), []);
    database.file_check_diagnostics(file)
}

/// Each label's text and what it covers in the program's own file, the primary one first.
fn labels(database: &Database, diagnostic: &Diagnostic) -> Vec<(String, String)> {
    let source = database.text(database.files()[0]).bytes();
    let covered = |start: u32, end: u32| String::from_utf8_lossy(&source[start as usize..end as usize]).into_owned();
    diagnostic.labels.iter().map(|label| (label.text.clone(), covered(label.span.start, label.span.end))).collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected.iter().map(|&(text, covered)| (text.to_owned(), covered.to_owned())).collect()
}

#[test]
fn a_constant_is_the_value_its_body_gives() {
    let database = program(
        "const origin: Point = .{ x = 1, y = 2 };\n\n\
         const line: Line = .{ from = origin, to = moved(origin, 5) };\n\n\
         const numbers: u32[4] = .{ 1, 2, line.to.x, 4 };\n\n\
         const lanes: f32x3 = .{ 1, 2, 0.5 };\n\n\
         const doubled: f32x3 = lanes + lanes;\n\n\
         const link: Link = .{ value = numbers[2], to = &origin };\n\n\
         const moved := fn(point: Point, by: u32) -> Point {\n    return .{ x = point.x + by, y = point.y };\n};\n\n\
         const within := fn(n: u32) -> u32 {\n    const near: Point = .{ x = 7, y = 8 };\n    return near.x + n;\n};\n",
    );
    assert_eq!(reported(&database), []);
    let origin = value(&database, "origin");
    assert_eq!(origin.bytes(), [1, 0, 0, 0, 2, 0, 0, 0]);
    assert!(!origin.objects()[0].is_written(5, 6), "padding is no part of the value");
    assert_eq!(value(&database, "line").bytes(), [1, 0, 0, 0, 2, 0, 0, 0, 6, 0, 0, 0, 2, 0, 0, 0]);
    let numbers: Vec<u8> = [1u32, 2, 6, 4].iter().flat_map(|number| number.to_le_bytes()).collect();
    assert_eq!(value(&database, "numbers").bytes(), numbers);
    let doubled: Vec<u8> = [2f32, 4., 1.].iter().flat_map(|lane| lane.to_le_bytes()).collect();
    assert_eq!(value(&database, "doubled").bytes()[..12], doubled);
    let link = value(&database, "link");
    assert_eq!(link.objects()[0].pointers, [Pointer { offset: 8, target: 0, object: 1 }]);
    assert_eq!((&link.bytes()[..4], &link.objects()[1]), (&[6, 0, 0, 0][..], &origin.objects()[0]));
    let within = database.evaluation(declared(&database, "within"), Value::of_bytes(&3u32.to_le_bytes()));
    assert_eq!(within.outcome.as_ref().map(Value::bytes), Ok(&10u32.to_le_bytes()[..]));
}

/// A constant is evaluated once under a budget of its own: what reads it is charged its bytes and none of its steps.
#[test]
fn a_constant_is_charged_to_itself() {
    let database = program(
        "const counted: Point = .{ x = count(1000), y = 1 };\n\n\
         const copy: Point = counted;\n\n\
         const count := fn(rounds: u32) -> u32 {\n    let mut sum: u32 = 0;\n    \
         while sum < rounds { sum += 1; }\n    return sum;\n};\n",
    );
    assert_eq!(reported(&database), []);
    assert!(evaluated(&database, "counted").steps > 1000);
    assert!(evaluated(&database, "copy").steps < 10);
    assert_eq!(value(&database, "copy"), value(&database, "counted"));
}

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

/// The cycle is one error at its smallest constant, whichever constant is asked first, and a constant that reads one of
/// the cycle has no report of its own.
#[test]
fn a_cycle_through_values_is_reported_once_wherever_it_is_entered() {
    let source = "const first: Point = .{ x = 1, y = through(3) };\n\n\
                  const through := fn(n: u8) -> u8 {\n    return n + second.y;\n};\n\n\
                  const second: Point = .{ x = third.x, y = 1 };\n\n\
                  const third: Point = first;\n\n\
                  const outside: Point = second;\n";
    for entered in ["first", "second", "third", "outside"] {
        let database = program(source);
        let _ = evaluated(&database, entered);
        for name in ["first", "second", "third"] {
            assert_eq!(cause(&database, name), Cause::NeedsItself, "{name}, entered at {entered}");
        }
        assert_eq!(cause(&database, "outside"), Cause::Broken(declared(&database, "second")), "entered at {entered}");
        let [diagnostic] = &reported(&database)[..] else { panic!("one error: {:?}", reported(&database)) };
        assert_eq!(diagnostic.code, Code::NeedsItself);
        assert_eq!(
            diagnostic.message,
            "`first` needs itself to be computed: `first` needs `second`, `second` needs `third`, \
             `third` needs `first`"
        );
        let expected = pairs(&[
            ("`first` needs `second` here, in `through`", "second"),
            ("`second` needs `third` here", "third"),
            ("`third` needs `first` here", "first"),
        ]);
        assert_eq!(labels(&database, diagnostic), expected);
    }
}

#[test]
fn a_constant_may_need_itself_alone_and_a_read_that_never_runs_needs_nothing() {
    let database = program(
        "const alone: Point = .{ x = alone.x, y = 1 };\n\n\
         const chosen: Point = .{ x = choose(true), y = 1 };\n\n\
         const choose := fn(short: b8) -> u32 {\n    if short { return 3; }\n    return chosen.x;\n};\n",
    );
    assert_eq!(value(&database, "chosen").bytes()[..4], [3, 0, 0, 0]);
    let [diagnostic] = &reported(&database)[..] else { panic!("one error: {:?}", reported(&database)) };
    assert_eq!(diagnostic.message, "`alone` needs itself to be computed: `alone` needs `alone`");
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

/// The constants of a chain are evaluated from its end, so its length is no depth of the thread's stack.
#[test]
fn a_long_chain_of_constants_evaluates() {
    const LINKS: u32 = 5_000;
    let mut constants = String::new();
    for link in 0..LINKS {
        constants.push_str(&format!("const c{link}: Point = .{{ x = c{}.x, y = 1 }};\n\n", link + 1));
    }
    constants.push_str(&format!("const c{LINKS}: Point = .{{ x = 9, y = 1 }};\n"));
    let database = program(&constants);
    assert_eq!(reported(&database), []);
    assert_eq!(value(&database, "c0").bytes()[..4], [9, 0, 0, 0]);
}

/// The names of these constants lead around in a circle through `at`, though no evaluation does: each reads the next.
#[test]
fn a_long_chain_through_one_function_evaluates() {
    const LINKS: u32 = 3_000;
    let mut constants = "const at := fn(n: u32) -> u32 {\n".to_owned();
    for link in 1..LINKS {
        constants.push_str(&format!("    if n == {link} {{ return c{link}.x; }}\n"));
    }
    constants.push_str("    return 9;\n};\n\n");
    for link in 0..LINKS {
        constants.push_str(&format!("const c{link}: Point = .{{ x = at({}), y = 1 }};\n\n", link + 1));
    }
    let database = program(&constants);
    assert_eq!(reported(&database), []);
    assert_eq!(value(&database, "c0").bytes()[..4], [9, 0, 0, 0]);
}

#[test]
fn a_long_cycle_is_one_error() {
    const LINKS: u32 = 5_000;
    let mut constants = String::new();
    for link in 0..LINKS {
        constants.push_str(&format!("const c{link}: Point = .{{ x = c{}.x, y = 1 }};\n\n", (link + 1) % LINKS));
    }
    let database = program(&constants);
    let [diagnostic] = &reported(&database)[..] else { panic!("one error") };
    assert_eq!(diagnostic.code, Code::NeedsItself);
    assert!(diagnostic.message.starts_with("`c0` needs itself to be computed: `c0` needs `c1`, `c1` needs `c2`"));
    assert_eq!(diagnostic.labels.len(), LINKS as usize);
}

/// An array without elements has no bytes, though its element type is a float's.
#[test]
fn elements_without_bytes_evaluate() {
    let database = program(
        "const Row := struct { items: f32[0]; };\n\n\
         const grid: f32[3][0] = .{ .{}, .{}, .{} };\n\n\
         const rows: Row[3] = .{ .{ items = .{} }, .{ items = .{} }, .{ items = .{} } };\n",
    );
    assert_eq!(reported(&database), []);
    assert!(value(&database, "grid").bytes().is_empty());
    assert!(value(&database, "rows").bytes().is_empty());
}

/// Edits that close a cycle, open it and close a smaller one leave what a program read fresh gives.
#[test]
fn a_cycle_comes_and_goes_with_an_edit() {
    let source = |third: &str| {
        format!(
            "const first: Point = .{{ x = second.x, y = 1 }};\n\n\
             const second: Point = .{{ x = third.x, y = 1 }};\n\n\
             const third: Point = .{{ x = {third}, y = 1 }};\n"
        )
    };
    let (around, open, smaller) = (source("first.x"), source("4"), source("second.x"));
    let mut edited = program("");
    let path = edited.path(edited.files()[0]).to_path_buf();
    for (constants, errors) in [(&around, 1), (&open, 0), (&smaller, 1), (&around, 1), (&open, 0)] {
        let text = format!("{TYPES}{constants}");
        edited.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(text.into_bytes())]);
        let fresh = program(constants);
        assert_eq!(reported(&edited).len(), errors, "{constants}");
        assert_eq!(reported(&edited), reported(&fresh), "{constants}");
        for name in ["first", "second", "third"] {
            let [after_edits, alone] = [&edited, &fresh].map(|database| evaluated(database, name).outcome.ok());
            assert_eq!(after_edits, alone, "{name} of {constants}");
        }
    }
}

/// An edit runs the evaluations again that read what it changed, and no other, R-381.
#[test]
fn an_edit_evaluates_only_the_constants_it_reaches() {
    let source = |by: u32| {
        format!(
            "const step := fn(n: u32) -> u32 {{\n    return n + {by};\n}};\n\n\
             const stepped: Point = .{{ x = step(1), y = 1 }};\n\n\
             const reader: Point = stepped;\n\n\
             const apart: Point = .{{ x = 7, y = 1 }};\n"
        )
    };
    let mut database = program(&source(1));
    let path = database.path(database.files()[0]).to_path_buf();
    let held = |database: &Database| {
        assert_eq!(reported(database), []);
        ["stepped", "reader", "apart"].map(|name| database.constant_value(declared(database, name)))
    };
    let before = held(&database);
    let text = format!("{TYPES}{}", source(2));
    database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(text.into_bytes())]);
    let after = held(&database);
    let evaluated_again = [0, 1, 2].map(|index| !Arc::ptr_eq(&before[index], &after[index]));
    assert_eq!(evaluated_again, [true, true, false]);
}

/// An edit of a function a constant calls changes its value or its report, and one above them moves the report alone.
#[test]
fn an_edit_reaches_the_constants_that_need_it() {
    let source = |above: &str, by: u32| {
        format!(
            "{above}{TYPES}const step := fn(n: u32) -> u32 {{\n    return n + {by};\n}};\n\n\
             const point: Point = .{{ x = step(1), y = 1 }};\n"
        )
    };
    let mut database = program("");
    let path = database.path(database.files()[0]).to_path_buf();
    let mut edit = |above: &str, by: u32| {
        database.apply_edit(std::slice::from_ref(&path), vec![SourceText::read(source(above, by).into_bytes())]);
        let labels = reported(&database).iter().flat_map(|found| labels(&database, found)).collect::<Vec<_>>();
        (evaluated(&database, "point").outcome.map(|value| value.bytes()[0]).ok(), labels)
    };
    let trapped = pairs(&[("traps with `overflow`", "+"), ("`point` calls here", "step")]);
    assert_eq!(edit("", 1), (Some(2), Vec::new()));
    assert_eq!(edit("", 2), (Some(3), Vec::new()));
    assert_eq!(edit("", u32::MAX), (None, trapped.clone()));
    assert_eq!(edit("// A line above.\n", u32::MAX), (None, trapped));
}

/// Every NaN of an interned value is the canonical one, whatever its bytes were given as, and a NaN's bits in an
/// integer or an unwritten float stay as they are.
#[test]
fn an_interned_value_has_one_nan() {
    let database = database_of(
        "scope main;\n\nconst Mixed := struct { bits: u32; single: f32; double: f64; lanes: f32x3; };\n\n\
         const Holder := struct { to: *Mixed; };\n",
    );
    const PAYLOAD: u32 = 0xffc0_1234;
    const QUIET: u32 = 0x7fc0_0000;
    let mixed = |single: u32, double: u64, lane: u32| {
        let mut bytes = [PAYLOAD.to_le_bytes(), single.to_le_bytes()].concat();
        bytes.extend(double.to_le_bytes());
        bytes.extend([1f32.to_bits(), lane, 0x7f80_0000, PAYLOAD].into_iter().flat_map(u32::to_le_bytes));
        let mut object = Object::written(bytes);
        object.mark(28, 32, false);
        object
    };
    let given = mixed(PAYLOAD, 0xfff0_0000_0000_0001, 0x7f80_0001);
    let interned = mixed(QUIET, 0x7ff8_0000_0000_0000, QUIET);
    let holding = |object: &Object| {
        let to = Object { pointers: vec![Pointer { offset: 0, target: 0, object: 1 }], ..Object::written(vec![0; 8]) };
        Value::new(vec![to, object.clone()])
    };
    let written = |name| named(&database, name);
    let intern = |written: Type, value: Value| value_intern(&database, written, value);
    assert_eq!(intern(written("Mixed"), Value::new(vec![given.clone()])), Ok(Value::new(vec![interned.clone()])));
    assert_eq!(intern(written("Holder"), holding(&given)), Ok(holding(&interned)));
    let bits = Value::of_bytes(&PAYLOAD.to_le_bytes());
    assert_eq!(intern(Type::scalar(Scalar::U32), bits.clone()), Ok(bits.clone()));
    assert_eq!(intern(Type::scalar(Scalar::F32), bits), Ok(Value::of_bytes(&QUIET.to_le_bytes())));
}

/// Each element of a slice is interned as the first is, as far as its storage goes, and a matrix as its lanes are.
#[test]
fn every_element_of_a_slice_and_of_a_matrix_is_interned() {
    const PAYLOAD: u32 = 0xffc0_1234;
    const QUIET: u32 = 0x7fc0_0000;
    let database = program(
        "const Samples := struct { all: Slice(*f32); };\n\nconst Links := struct { all: Slice(**f32); };\n\n\
         const Matrix := struct { all: f32x2x2; };\n",
    );
    let intern = |name: &str, value: Value| value_intern(&database, named(&database, name), value);
    let slice = |count: u64| {
        let mut object = Object::written([0u64.to_le_bytes(), count.to_le_bytes()].concat());
        object.pointers.push(Pointer { offset: 0, target: 0, object: 1 });
        object
    };
    let floats = |bits: u32, count: usize| Object::written(bits.to_le_bytes().repeat(count));
    for count in [3, u64::MAX] {
        let given = Value::new(vec![slice(count), floats(PAYLOAD, 3)]);
        let interned = Value::new(vec![slice(count), floats(QUIET, 3)]);
        assert_eq!(intern("Samples", given), Ok(interned), "{count} elements");
    }

    let links = |bits: u32, second: Object| {
        let mut starts = Object::written(vec![0; 16]);
        starts.pointers.push(Pointer { offset: 0, target: 0, object: 2 });
        starts.pointers.push(Pointer { offset: 8, target: 0, object: 3 });
        Value::new(vec![slice(2), starts, floats(bits, 1), second])
    };
    assert_eq!(intern("Links", links(PAYLOAD, floats(PAYLOAD, 1))), Ok(links(QUIET, floats(QUIET, 1))));
    let Err(Cause::Dangling(Some(path))) = intern("Links", links(PAYLOAD, floats(PAYLOAD, 0))) else {
        panic!("the second element points to nothing")
    };
    assert_eq!(name_text(&database, path), ".all[1]");

    let matrix = |bits: u32| Value::new(vec![floats(bits, 4)]);
    assert_eq!(intern("Matrix", matrix(PAYLOAD)), Ok(matrix(QUIET)));
}
