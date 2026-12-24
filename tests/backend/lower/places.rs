//! Locals and places: what has storage and how it is read, and an aggregate read from storage as a value of its own.

use std::path::Path;
use std::sync::Arc;

use backend::ir::module_verify;
use backend::ir::opcode::Opcode;
use backend::lower::module_lower;
use frontend::check::{Expression, Place};

use super::{ROOT_PATH, database_with, exiting, module_run, program_module, root_function, source_run};

#[test]
fn a_mutable_local_lives_in_a_slot_and_a_reading_one_does_not() {
    let source = exiting("", "    let mut value: s32 = 40;\n    let two: s32 = 2;\n    exit(value + two);\n");
    let module = program_module(&database_with(source.as_bytes()), "lower_mutable_local");
    assert_eq!(module_verify(&module), Ok(()));
    let main = root_function(&module, "main");
    let slots = main.instructions.iter().filter(|instruction| instruction.opcode == Opcode::Local).count();
    assert_eq!(slots, 1, "only the local that may be written has storage");
    assert_eq!(module_run(module).code, Some(42));
}

#[test]
fn an_aggregate_read_from_storage_is_returned_passed_and_bound() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\n\
        const Named := struct {\n    count: u8;\n    text: String;\n};\n\n\
        const slot := fn(text: String) -> String {\n    let mut held := text;\n    return held;\n};\n\n\
        const passed := fn(text: String) -> String {\n    let mut held := text;\n    return slot(held);\n};\n\n\
        const bound := fn(text: String) -> String {\n    let mut held := text;\n    let copy := held;\n    \
        let mut again := copy;\n    return again;\n};\n\n\
        const field := fn(named: Named) -> String {\n    return named.text;\n};\n\n\
        const field_of_slot := fn(named: Named) -> String {\n    let mut held := named;\n    \
        let text := held.text;\n    return slot(held.text);\n};\n\n\
        const main := fn() {\n    io.println(slot(\"slot\"));\n    io.println(passed(\"passed\"));\n    \
        io.println(bound(\"bound\"));\n};\n";
    let module = program_module(&database_with(source), "lower_aggregate_reads");
    assert_eq!(module_verify(&module), Ok(()));
    let output = module_run(module);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "slot\npassed\nbound\n");
}

/// Fields of unlike sizes written out of order, a struct in a struct, a struct as a payload and a struct without
/// fields, each read back.
#[test]
fn literals_build_structs_and_unions_whose_fields_read_back() {
    let source = exiting(
        "const Nothing := struct {};\n\nconst Point := struct {\n    x: s32;\n    narrow: u8;\n    y: s32;\n};\n\n\
         const Line := struct {\n    nothing: Nothing;\n    start: Point;\n    end: Point;\n};\n\n\
         const Sample := union {\n    idle;\n    counted: s32;\n    located: Line;\n};\n\n\
         const kept := fn(sample: Sample, value: s32) -> s32 {\n    return value;\n};\n",
        "    let start: Point = .{ y = 2, narrow = 255, x = 1 };\n    \
         let line: Line = .{ end = .{ x = 30, y = 9, narrow = 7 }, nothing = .{}, start = start };\n    \
         let first := kept(.idle, line.start.x + line.start.y);\n    \
         let second := kept(.counted(5), line.end.x + line.end.y);\n    \
         let third := kept(.located(line), Point.{ x = 0, narrow = 0, y = 0 }.y);\n    \
         exit((first + second) + third);\n",
    );
    let module = program_module(&database_with(source.as_bytes()), "lower_literals");
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module_run(module).code, Some(42));
}

/// A constant's place, which `&CONSTANT` names once the checker takes it: read here in place of a local.
#[test]
fn a_constant_s_place_is_read_only_memory_holding_its_bytes() {
    let source = exiting(
        "const answer := fn() -> s32 {\n    let value: s32 = 42;\n    return value;\n};\n",
        "    exit(answer());\n",
    );
    let database = database_with(source.as_bytes());
    let root = database.file(Path::new(ROOT_PATH)).expect("the root file is loaded");
    let mut inputs = Vec::new();
    let mut entry = None;
    for &declaration in &database.file_summary(root).declarations {
        let Some(mut input) = database.function_input(declaration) else { continue };
        let body = Arc::make_mut(&mut input.body);
        if database.declaration_key(declaration).name == "answer" {
            assert_eq!((body.places.as_slice(), body.integers.as_slice()), (&[Place::Local(0)][..], &[42][..]));
            assert!(body.expressions.contains(&Expression::Read(0)));
            body.places[0] = Place::Constant(0);
        } else {
            entry = Some(inputs.len() as u32);
        }
        inputs.push(input);
    }
    let module = module_lower("lower_constant_place", &inputs, entry);
    assert_eq!(module_verify(&module), Ok(()));
    let answer = root_function(&module, "answer");
    let opcodes: Vec<Opcode> = answer.instructions.iter().map(|instruction| instruction.opcode).collect();
    assert_eq!(opcodes, [Opcode::Const, Opcode::Const, Opcode::Field, Opcode::Load, Opcode::Return]);
    assert_eq!(module_run(module).code, Some(42));
}

/// Writes through a local, a field of a field, a pointer to each, a pointer held in a struct and a union's place, each
/// read back, with a copy taken before a write keeping what it read.
#[test]
fn writes_reach_every_place_and_no_copy_taken_before() {
    let source = exiting(
        "const Inner := struct {\n    narrow: u8;\n    wide: s32;\n};\n\n\
         const Outer := struct {\n    first: Inner;\n    second: Inner;\n    link: *mut s32;\n};\n\n\
         const set := fn(inner: *mut Inner, value: s32) {\n    inner.wide = value;\n};\n\n\
         const read := fn(outer: *Outer) -> s32 {\n    return outer.second.wide;\n};\n",
        "    let mut target: s32 = 0;\n    \
         let mut outer: Outer = .{ first = .{ narrow = 1, wide = 1 }, second = .{ narrow = 2, wide = 2 }, link = &mut target };\n    \
         let before := outer;\n    \
         outer.first.wide = 10;\n    \
         set(&mut outer.second, 20);\n    \
         let pointer := &mut outer;\n    \
         let link := pointer.link;\n    \
         *link = 9;\n    \
         pointer.first = pointer.second;\n    \
         let sum := (outer.first.wide + read(pointer)) + target;\n    \
         let kept := (before.first.wide + before.second.wide) - 10;\n    \
         exit(sum + kept);\n",
    );
    let module = program_module(&database_with(source.as_bytes()), "lower_writes");
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module_run(module).code, Some(42), "20 + 20 + 9, 1 + 2 - 10");
}

/// `meta.element` over a struct of 8 bytes and over one without bytes, and the address of a value without bytes.
#[test]
fn an_element_steps_by_its_type_s_size() {
    let source = exiting(
        "const meta := scope \"std/meta\";\n\n@c_import const calloc: fn(count: u64, size: u64) -> *mut Pair;\n\n\
         const Nothing := struct {};\n\nconst Pair := struct {\n    first: u8;\n    second: s32;\n};\n",
        "    let pairs := calloc(3, 8);\n    \
         meta.element(pairs, 1).second = 2;\n    \
         let last := meta.element(pairs, 2);\n    \
         *last = .{ second = 40, first = 1 };\n    \
         let nothing: Nothing = .{};\n    \
         let same := meta.element(&nothing, 7);\n    \
         let empty: Nothing = *same;\n    \
         let sum := meta.element(meta.element(pairs, 1), 1).second + meta.element(pairs, 1).second;\n    \
         exit(sum + pairs.second);\n",
    );
    let module = program_module(&database_with(source.as_bytes()), "lower_element");
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module_run(module).code, Some(42));
}

/// A field and an element past 4 GiB keep their own bytes, where an offset cut to 32 bits would meet another's, and a
/// step over a type of 2^60 bytes generates; nothing calls its function, since no memory holds two.
#[test]
fn a_type_past_4_gib_steps_by_its_size() {
    let mut types = String::from("const Block4 := struct {\n    low: u64;\n    high: u64;\n};\n\n");
    for level in 5..=60 {
        let half = level - 1;
        types.push_str(&format!(
            "const Block{level} := struct {{\n    left: Block{half};\n    right: Block{half};\n}};\n\n"
        ));
    }
    let source = exiting(
        &format!(
            "const meta := scope \"std/meta\";\n\n{types}\
             const Far := struct {{\n    head: s32;\n    body: Block32;\n    last: s32;\n}};\n\n\
             @c_import const calloc: fn(count: u64, size: u64) -> *mut Far;\n\n\
             const stepped := fn(target: *mut Block60) -> *mut Block59 {{\n    \
             return &mut meta.element(target, 1).right;\n}};\n"
        ),
        "    let far := calloc(2, 4294967312);\n    \
         far.head = 1;\n    \
         far.last = 10;\n    \
         meta.element(far, 1).head = 31;\n    \
         let first := far.head + far.last;\n    \
         let second := meta.element(far, 1).head + meta.element(far, 1).last;\n    \
         exit(first + second);\n",
    );
    let module = program_module(&database_with(source.as_bytes()), "lower_far");
    assert_eq!(module_verify(&module), Ok(()));
    assert_eq!(module_run(module).code, Some(42));
}

const LISTS: &str = r#"scope main;

const io := scope "std/io";

const Corner := struct {
    at: f32[2];
    weight: u32 = 7;
};

const sum := fn(values: *u32[3]) -> u32 {
    let mut total: u32 = 0;
    for value in values { total += *value; }
    return total;
};

const main := fn() {
    let first: u32 = 4;
    let items: u32[3] = .{ first, 5, 6 };
    let grid: u32[2][2] = .{ .{ 1, 2 }, .{ 3, first } };
    let corners: Corner[2] = .{ .{ at = .{ -1.0, 2.5 } }, .{ at = .{ 0.5, 0.25 }, weight = 1 } };
    if sum(&items) == 15 and grid[1][1] == 4 and grid[0][1] == 2 { io.println("lists"); }
    if corners[0].at[0] == -1.0 and corners[1].at[1] == 0.25 and corners[0].weight == 7 { io.println("corners"); }
};
"#;

#[test]
fn list_literals_fill_arrays_in_order_nested_ones_too() {
    let run = source_run("list_literals", LISTS.as_bytes());
    assert_eq!((run.code, run.stdout.as_str()), (0, "lists\ncorners\n"), "{}", run.stderr);
}
