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
fn arguments_past_the_registers_and_aggregates_among_them_arrive_in_their_places() {
    let source = "const Nested := struct {\n    text: String;\n    kind: u8;\n};\n\n\
        const pick := fn(a: u8, first: String, b: s16, c: u64, d: u32, second: String, e: s8, f: u16, g: u8, third: \
        String) -> String {\n    return middle(second, first, third);\n};\n\n\
        const middle := fn(left: String, center: String, right: String) -> String {\n    return center;\n};\n\n\
        const last := fn(a: u8, b: u8, c: u8, d: u8, e: u8, f: u8, g: u8, h: s32) -> s32 {\n    return h;\n};\n\n\
        const main := fn() {\n    digit_print(last(1, 2, 3, 4, 5, 6, 7, 8));\n    \
        put(pick(1, \"one\\n\", 2, 3, 4, \"two\\n\", 5, 6, 7, \"three\\n\"));\n};\n\n\
        @c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\n\
        const put := fn(text: String) {\n    write(1, text.start, text.count);\n};\n";
    // `write` is unbuffered and C's `putchar` is written out at exit.
    assert_eq!(printed("calls_registers", source), "one\n8");
}

#[test]
fn a_value_without_bytes_is_evaluated_and_passes_nothing() {
    let source = "const Empty := struct {};\n\nconst quiet := fn(value: s32) -> Empty {\n    digit_print(value);\n    \
        return quiet_again();\n};\n\nconst quiet_again := fn() -> Empty {\n    return same(nothing(3), 4);\n};\n\n\
        const nothing := fn(value: s32) -> void {\n    digit_print(value);\n};\n\n\
        const same := fn(unit: void, value: s32) -> Empty {\n    digit_print(value);\n    let kept := unit;\n    \
        return stop();\n};\n\n@c_import const exit: fn(status: s32) -> noreturn;\n\n\
        const stop := fn() -> Empty {\n    exit(0);\n};\n\n\
        const main := fn() {\n    take(5, quiet(1), 6);\n};\n\nconst take := fn(left: s32, unit: Empty, right: s32) {};\n";
    assert_eq!(printed("calls_empty", source), "134");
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

#[test]
fn arguments_evaluate_in_written_order_through_nested_calls() {
    let source = "const mark := fn(value: s32) -> s32 {\n    digit_print(value);\n    return value;\n};\n\n\
        const three := fn(first: s32, second: s32, third: s32) -> s32 {\n    return first;\n};\n\n\
        const main := fn() {\n    let result := three(mark(1), three(mark(2), mark(3), mark(4)), mark(5) + mark(6));\n};\n";
    assert_eq!(printed("calls_order", source), "123456");
}
