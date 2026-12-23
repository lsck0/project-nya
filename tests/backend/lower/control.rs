//! Blocks and statements: a path ends where a statement or a `noreturn` call leaves it; what `switch`, `loop` and blocks
//! used as values compute, natively, and where a passed `limit` traps.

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

const NUMBERS: &str = "const Reading := union {
    counted: s32;
    scaled: Pair;
    missing;
};

const Pair := struct {
    left: s32;
    right: s32;
};

";

/// The exit code of a program whose `main` exits with `answer()`, or `None` when a signal ends it.
fn answer_run(declarations: &str, name: &str) -> Option<i32> {
    let source = exiting(&format!("{NUMBERS}{declarations}"), "    exit(answer());\n");
    let module = program_module(&database_with(source.as_bytes()), name);
    assert_eq!(module_verify(&module), Ok(()), "{declarations}");
    module_run(module).code
}

fn answers(name: &str, declarations: &str, expected: i32) {
    assert_eq!(answer_run(declarations, name), Some(expected), "{declarations}");
}

#[test]
fn a_switch_takes_the_first_arm_that_matches() {
    answers(
        "lower_switch_integers",
        "const LAST: s32 = 9;\n\nconst pick := fn(value: s32) -> s32 {\n    return switch value {\n        case 0, 7 { 1 }\n        \
         case -2 { 2 }\n        case n if n < 0 { 3 }\n        case LAST { 4 }\n        case _ { 0 }\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    return pick(7) + (pick(-2) * 5) + (pick(-3) * 25) + pick(9) + pick(3) + (pick(0) * 125);\n};\n",
        1 + 10 + 75 + 4 + 125,
    );
    answers(
        "lower_switch_truth",
        "const pick := fn(value: b8) -> s32 {\n    return switch value {\n        case true { 40 }\n        case false { 2 }\n    };\n};\n\n\
         const last := fn(value: b8) -> s32 {\n    switch value {\n        case false { return 0; }\n        case _ { return 100; }\n    }\n};\n\n\
         const answer := fn() -> s32 {\n    return pick(true) + pick(false) + last(true) + last(false);\n};\n",
        142,
    );
}

#[test]
fn a_switch_binds_a_variant_s_payload_and_a_guard_reads_it() {
    answers(
        "lower_switch_union",
        "const total := fn(reading: Reading) -> s32 {\n    return switch reading {\n        case .counted(n) if n > 10 and let half := n - 10 and half < 5 { half }\n        \
         case .scaled(pair) if let .counted(n) := Reading.counted(pair.left) and n == 3 { n * pair.right }\n        \
         case .counted(n) { n * 10 }\n        case .scaled(_) { 100 }\n        case .missing { 1 }\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    return total(.counted(12)) + total(.counted(4)) + total(.scaled(.{ left = 3, right = 7 }))\n        \
         + total(.scaled(.{ left = 4, right = 7 })) + total(.missing);\n};\n"
            .replace("Reading.counted(pair.left)", "wrapped(pair.left)")
            .replace("const total", "const wrapped := fn(value: s32) -> Reading {\n    return .counted(value);\n};\n\nconst total")
            .as_str(),
        2 + 40 + 21 + 100 + 1,
    );
}

/// An aggregate cannot cross an edge between blocks, so each arm writes it into one slot.
#[test]
fn a_switch_and_a_labelled_block_give_aggregates() {
    answers(
        "lower_switch_aggregate",
        "const build := fn(value: s32) -> Pair {\n    return block:found {\n        switch value {\n            \
         case 0 { break found .{ left = 1, right = 2 }; }\n            case _ {}\n        }\n        \
         switch value {\n            case 1 { .{ left = 10, right = 20 } }\n            case n { .{ left = n, right = n } }\n        }\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    let none := build(0);\n    let one := build(1);\n    let more := build(50);\n    \
         return none.left + none.right + one.left + one.right + more.left + more.right;\n};\n",
        133,
    );
}

#[test]
fn nested_loops_leave_and_repeat_the_one_they_name() {
    answers(
        "lower_loop_labels",
        "const answer := fn() -> s32 {\n    let mut total: s32 = 0;\n    let mut row: s32 = 0;\n    loop:rows {\n        \
         row = row + 1;\n        let mut column: s32 = 0;\n        loop {\n            column = column + 1;\n            \
         switch column > 3 {\n                case true { break; }\n                case false {}\n            }\n            \
         switch row == 2 {\n                case true { continue rows; }\n                case false {}\n            }\n            \
         switch row == 4 {\n                case true { break rows; }\n                case false {}\n            }\n            \
         total = total + column;\n        }\n        total = total + 10;\n    }\n    return (total * 4) + row;\n};\n",
        // Rows 1 and 3 add 1 + 2 + 3 and 10 each, rows 2 and 4 nothing.
        32 * 4 + 4,
    );
}

/// The bound is the count of back edges, so `limit iterations 3` runs its block at most four times, R-067.
#[test]
fn a_loop_past_its_limit_traps_at_its_word() {
    let program = |bound: &str, last: u32| {
        format!(
            "const LIMIT: u32 = 3;\n\nconst counted := fn(bound: u8) -> s32 {{\n    let mut count: s32 = 0;\n    \
             loop limit iterations {bound} {{\n        count = count + 1;\n        switch count == {last} {{\n            \
             case true {{ return count; }}\n            case false {{ continue; }}\n        }}\n    }}\n}};\n\n\
             const answer := fn() -> s32 {{\n    return counted(3);\n}};\n"
        )
    };
    for (index, bound) in ["3", "bound", "LIMIT"].into_iter().enumerate() {
        let name = format!("lower_loop_limit_{index}");
        assert_eq!(answer_run(&program(bound, 4), &format!("{name}_kept")), Some(4), "{bound}");
        assert_eq!(
            answer_run(&program(bound, 5), &format!("{name}_passed")),
            None,
            "{bound}: the trap ends the process"
        );
    }
    let source = exiting(&program("3", 5), "    exit(answer());\n");
    let module = program_module(&database_with(source.as_bytes()), "lower_loop_limit_site");
    let counted = root_function(&module, "counted");
    let declared = source.find("const counted").expect("the function is declared");
    let word = source[declared..].find("loop").expect("the loop stands in it") as u32;
    assert!(counted.sites.iter().any(|site| site.offset == word), "R-121: at the `loop` word: {:?}", counted.sites);
}
