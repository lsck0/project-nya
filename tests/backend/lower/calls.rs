//! Calls: a result, an aggregate's bytes included, reaches its caller.

use backend::ir::module_verify;

use super::{HELLO_OUTPUT, database_with, exiting, module_run, program_module, root_function};

#[test]
fn a_string_result_reaches_its_caller_through_its_slot() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\n\
        const greeting := fn() -> String {\n    return \"hello, world\";\n};\n\n\
        const same := fn(text: String) -> String {\n    return text;\n};\n\n\
        const main := fn() {\n    io.print_line(same(greeting()));\n};\n";
    let module = program_module(&database_with(source), "lower_string_result");
    assert_eq!(module_verify(&module), Ok(()));
    let output = module_run(module);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, HELLO_OUTPUT);
}

#[test]
fn a_function_returning_a_function_type_has_its_body() {
    let declarations = "const pick := fn(pointer: *u32) -> fn(value: u32) -> u32 {\n    return pick(pointer);\n};\n";
    let source = exiting(declarations, "    exit(0);\n");
    let module = program_module(&database_with(source.as_bytes()), "lower_function_result");
    assert_eq!(module_verify(&module), Ok(()));
    let pick = root_function(&module, "pick");
    assert_eq!(pick.instructions.len(), 2, "the call of itself and its `return`");
}
