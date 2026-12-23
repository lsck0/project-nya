//! Calls: a result, an aggregate's bytes included, reaches its caller.

use backend::ir::module_verify;

use super::{HELLO_OUTPUT, database_with, exiting, module_run, printing, program_module, root_function, source_run};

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

/// Runs a program of `printing` and gives what it printed.
fn printed(name: &str, source: &str) -> String {
    let run = source_run(name, &printing(source));
    assert_eq!((run.code, run.stderr.as_str()), (0, ""), "{name} exits 0: {}", run.stdout);
    run.stdout
}

#[test]
fn functions_of_a_body_run_and_have_symbols_of_their_own() {
    let source = "const main := fn() {\n    const Pair := struct {\n        text: String;\n    };\n    \
        const twice := fn(value: s32) -> s32 {\n        const add := fn(left: s32, right: s32) -> s32 {\n            \
        return left + right;\n        };\n        return add(value, value);\n    };\n    {\n        \
        const next := fn(value: s32) -> s32 {\n            return value + 1;\n        };\n        \
        digit_print(next(twice(2)));\n    }\n    {\n        const next := fn(value: s32) -> s32 {\n            \
        return value + 2;\n        };\n        digit_print(next(twice(2)));\n    }\n};\n";
    assert_eq!(printed("calls_body_functions", source), "56");
    let module = program_module(&database_with(&printing(source)), "lower_body_functions");
    assert_eq!(module_verify(&module), Ok(()));
    let holder = "main.main() -> std.core.void";
    let symbols: Vec<String> = module.functions.iter().map(|function| module.symbols.text(function.symbol)).collect();
    for symbol in [
        format!("{holder}.twice(s32) -> s32"),
        format!("{holder}.twice(s32) -> s32.add(s32, s32) -> s32"),
        format!("{holder}.next(s32) -> s32"),
        format!("{holder}.next#1(s32) -> s32"),
    ] {
        assert!(symbols.contains(&symbol), "R-065: `{symbol}` among {symbols:?}");
    }
}
