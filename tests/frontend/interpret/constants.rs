//! Constants whose value a body gives, R-070: what each evaluates to, one read by another, and what an
//! edit evaluates again, R-381.

use std::path::Path;
use std::sync::Arc;

use frontend::database::{Database, SourceText, name_text};
use frontend::diagnostic::{Code, Diagnostic};
use frontend::interpret::{Cause, Evaluation, Pointer, Value};
use fuzz::generate_body::{database_with, declared};
use harness::sim::{FileSystem, RealFileSystem};

pub(crate) const TYPES: &str = "scope main;\n\nconst Point := struct { x: u32; y: u8; };\n\n\
                     const Line := struct { from: Point; to: Point; };\n\n\
                     const Link := struct { value: u32; to: *Point; };\n\n";

pub(crate) fn program(constants: &str) -> Database {
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("the prelude reads");
    let meta = RealFileSystem::new().read(Path::new("lib/std/meta.nl")).expect("std/meta reads");
    database_with(&format!("{TYPES}{constants}"), &[("core.nl", &core), ("meta.nl", &meta)])
}

pub(crate) fn evaluated(database: &Database, name: &str) -> Evaluation {
    database.constant_value(declared(database, name)).as_ref().clone()
}

pub(crate) fn value(database: &Database, name: &str) -> Value {
    evaluated(database, name).outcome.unwrap_or_else(|failure| panic!("`{name}`: {failure:?}"))
}

pub(crate) fn cause(database: &Database, name: &str) -> Cause {
    evaluated(database, name).outcome.expect_err("the constant has no value").cause
}

/// The diagnostics of the program's own file, once it is known to parse.
pub(crate) fn reported(database: &Database) -> Vec<Diagnostic> {
    let file = database.files()[0];
    assert_eq!(database.file_diagnostics(file).as_slice(), []);
    database.file_check_diagnostics(file)
}

/// Each label's text and what it covers in the program's own file, the primary one first.
pub(crate) fn labels(database: &Database, diagnostic: &Diagnostic) -> Vec<(String, String)> {
    let source = database.text(database.files()[0]).bytes();
    let covered = |start: u32, end: u32| String::from_utf8_lossy(&source[start as usize..end as usize]).into_owned();
    diagnostic.labels.iter().map(|label| (label.text.clone(), covered(label.span.start, label.span.end))).collect()
}

pub(crate) fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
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
    assert_eq!(link.objects()[0].pointers, [Pointer { offset: 8, target: 0, object: 1, bytes: 8 }]);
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

/// A `?*T` is built, matched and bound while compiling, R-254, through each value that holds one.
#[test]
fn an_optional_pointer_is_its_pointer_while_compiling() {
    let database = program(
        "const Chain := struct { value: u32; next: ?*Chain; };\n\n\
         const last: Chain = .{ value = 3, next = .none };\n\n\
         const head: Chain = .{ value = 4, next = &last };\n\n\
         const next_value := fn(chain: *Chain) -> u32 {\n    \
         return switch chain.next {\n        case .some(next): { next.value };\n        case .none: { 0 };\n    };\n};\n\n\
         const depth := fn(target: ??*u32) -> u32 {\n    return switch target {\n        case .none: { 7 };\n        \
         case .some(inner): { switch inner { case .none: { 8 }; case .some(pointer): { *pointer }; } };\n    };\n};\n\n\
         const nine: u32 = 9;\n\n\
         const found: u32[5] = .{\n    next_value(&head), next_value(&last), depth(.none), depth(.some(.none)),\n    \
         depth(.some(&nine)),\n};\n",
    );
    assert_eq!(reported(&database), []);
    assert_eq!(value(&database, "found").bytes(), [3u32, 0, 7, 8, 9].map(u32::to_le_bytes).concat());
    assert_eq!(value(&database, "head").objects()[0].pointers, [Pointer { offset: 8, target: 0, object: 1, bytes: 8 }]);
}

/// `meta.zero` of a `?*T` is `.none`, R-117, R-266, and one value has one encoding, R-289, also as a field.
#[test]
fn the_zero_of_an_optional_pointer_is_its_none() {
    let database = program(
        "const meta := scope \"std/meta\";\n\nconst Walk := struct { pending: ?*u32; count: u64; };\n\n\
         const zeroed: ?*u32 = meta.zero(?*u32);\n\nconst absent: ?*u32 = .none;\n\n\
         const zeroed_walk: Walk = meta.zero(Walk);\n\n\
         const absent_walk: Walk = .{ pending = .none, count = 0 };\n",
    );
    assert_eq!(reported(&database), []);
    let encoded = |name: &str| value(&database, name).encode(|_| panic!("no value here holds a function"));
    assert_eq!(encoded("zeroed"), encoded("absent"));
    assert_eq!(encoded("zeroed_walk"), encoded("absent_walk"));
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

/// A function value in a constant is its code's address and no environment, R-053. One of a literal with captures would
/// outlive the locals it captures, so no constant keeps it, wherever the value holds it.
#[test]
fn a_constant_keeps_a_function_and_no_environment() {
    let database = program(
        "const Step := struct { count: u32; run: fn(n: u32) -> u32; };\n\n\
         const doubled := fn(n: u32) -> u32 {\n    return n * 2;\n};\n\n\
         const kept := fn(run: fn(n: u32) -> u32) -> fn(n: u32) -> u32 {\n    return run;\n};\n\n\
         const NAMED := Step.{ count = 1, run = doubled };\n\n\
         const CALLED: u32 = NAMED.run(21);\n\n\
         const CAPTURING: Step[2] = {\n    let base: u32 = 3;\n    \
         .{ NAMED, .{ count = 2, run = kept(fn[base](n: u32) -> u32 { return n + base; }) } }\n};\n",
    );

    let named = value(&database, "NAMED");
    let holder = &named.objects()[0];
    let [code] = holder.pointers.as_slice() else { panic!("one address: {:?}", holder.pointers) };
    assert_eq!((code.offset, code.target), (8, 0));
    assert_eq!(named.objects()[code.object as usize].function, Some(declared(&database, "doubled")));
    assert_eq!(holder.bytes[16..24], [0; 8], "no environment");
    assert_eq!(value(&database, "CALLED").bytes(), 42u32.to_le_bytes());

    let Cause::Dangling(Some(path)) = cause(&database, "CAPTURING") else {
        panic!("the environment ended with the call it was made for")
    };
    assert_eq!(name_text(&database, path), ".items[1].run");
}

/// The constant a list makes is no declaration of the file, so only the body of the literal leads to it.
#[test]
fn a_constant_that_a_capturing_literal_alone_names_is_evaluated() {
    let database = program(
        "const halved := fn(n: u32) -> u32 {\n    return 8 / n;\n};\n\n\
         const first_of := fn(values: Slice(*u32)) -> u32 {\n    return *values.start;\n};\n\n\
         const called := fn(run: fn() -> u32) -> u32 {\n    return run();\n};\n\n\
         const f := fn(x: u32) -> u32 {\n    \
         return called(fn[x]() -> u32 { return x + first_of(.{ halved(0) }); });\n};\n",
    );
    let codes: Vec<Code> = reported(&database).iter().map(|diagnostic| diagnostic.code).collect();
    assert_eq!(codes, [Code::EvaluationFailed]);
}
