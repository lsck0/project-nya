//! Locals and places: what has storage and how it is read, and an aggregate read from storage as a value of its own.

use std::path::Path;
use std::sync::Arc;

use backend::ir::module_verify;
use backend::ir::opcode::Opcode;
use backend::lower::module_lower;
use frontend::check::{Expression, Place};

use super::{ROOT_PATH, database_with, exiting, module_run, program_module, root_function};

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
        const main := fn() {\n    io.print_line(slot(\"slot\"));\n    io.print_line(passed(\"passed\"));\n    \
        io.print_line(bound(\"bound\"));\n};\n";
    let module = program_module(&database_with(source), "lower_aggregate_reads");
    assert_eq!(module_verify(&module), Ok(()));
    let output = module_run(module);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(String::from_utf8_lossy(&output.stdout), "slot\npassed\nbound\n");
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
