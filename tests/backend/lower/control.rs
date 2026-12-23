//! Blocks and statements: a path ends where a statement or a `noreturn` call leaves it.

use backend::ir::module_verify;
use backend::ir::opcode::Opcode;

use super::{database_with, exiting, module_run, program_module, root_function};

#[test]
fn a_block_that_leaves_the_function_ends_it_and_what_follows_is_not_lowered() {
    let declarations = "const answer := fn(value: s32) -> s32 {\n    {\n        let inner := value + 1;\n        \
                        return inner;\n    }\n    return 7;\n};\n\n\
                        const last := fn(value: s32) -> s32 {\n    { return value; }\n};\n";
    let source = exiting(declarations, "    exit(answer(last(41)));\n");
    let module = program_module(&database_with(source.as_bytes()), "lower_nested_block");
    assert_eq!(module_verify(&module), Ok(()));
    let answer = root_function(&module, "answer");
    let returns = answer.instructions.iter().filter(|instruction| instruction.opcode == Opcode::Return).count();
    assert_eq!(returns, 1, "the second `return` never runs");
    assert_eq!(module_run(module).code, Some(42));
}

#[test]
fn a_call_of_noreturn_ends_its_function_in_an_unreachable_trap() {
    let source = exiting("const leave := fn() -> noreturn {\n    exit(42);\n};\n", "    leave();\n");
    let module = program_module(&database_with(source.as_bytes()), "lower_noreturn");
    assert_eq!(module_verify(&module), Ok(()));
    for (name, call) in [("leave", "exit(42)"), ("main", "leave()")] {
        let function = root_function(&module, name);
        let last = function.instructions.last().map(|instruction| instruction.opcode);
        assert_eq!(last, Some(Opcode::Trap), "{name} ends where the call does");
        let declared = source.find(&format!("const {name} :=")).expect("the function is declared");
        let site = source[declared..].find(call).expect("the call stands in the function") as u32;
        let sites: Vec<(u32, u32)> = function.sites.iter().map(|site| (site.instruction, site.offset)).collect();
        assert_eq!(sites, [(function.instructions.len() as u32 - 1, site)], "R-121: the trap's site is the call");
    }
    assert_eq!(module_run(module).code, Some(42));
}

/// Every row with operands stops where one of them ended the path, so nothing follows the block's terminator.
#[test]
fn an_operand_that_never_returns_ends_the_path_before_the_row_that_takes_it() {
    let declarations = "const Pair := struct {\n    left: s32;\n};\n\n\
                        const pick := fn(left: s32, right: s32) -> s32 {\n    return right;\n};\n\n\
                        const same := fn(pair: Pair) -> Pair {\n    return pair;\n};\n\n\
                        const called := fn() -> s32 {\n    return pick(1, exit(42));\n};\n\n\
                        const added := fn() -> s32 {\n    return 1 + pick(exit(42), 2);\n};\n\n\
                        const field := fn() -> s32 {\n    return same(exit(42)).left;\n};\n\n\
                        const bound := fn() -> s32 {\n    let left: s32 = exit(42);\n    return left;\n};\n";
    for name in ["called", "added", "field", "bound"] {
        let source = exiting(declarations, &format!("    exit({name}());\n"));
        let module = program_module(&database_with(source.as_bytes()), &format!("lower_ended_{name}"));
        assert_eq!(module_verify(&module), Ok(()), "{name}");
        let function = root_function(&module, name);
        let opcodes: Vec<Opcode> = function.instructions.iter().map(|instruction| instruction.opcode).collect();
        assert!(opcodes.ends_with(&[Opcode::CallC, Opcode::Trap]), "{name}: {opcodes:?}");
        assert_eq!(module_run(module).code, Some(42), "{name}");
    }
}
