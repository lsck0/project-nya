//! Blocks and statements: a path ends where a statement or a `noreturn` call leaves it; what `switch`, `loop` and blocks
//! used as values compute, natively, and where a passed `limit` traps.

use backend::ir::module_verify;
use backend::ir::opcode::Opcode;
use harness::sim::{Random, SeededTest, seeded_run};

use super::{database_with, exiting, module_run, program_module, program_run, root_function};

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
                        const bound := fn() -> s32 {\n    let left: s32 = exit(42);\n    return left;\n};\n\n\
                        const packed := fn() -> s32 {\n    let bits := b1[2].{ true, exit(42) };\n    return 7;\n};\n";
    for name in ["called", "added", "field", "bound", "packed"] {
        let source = exiting(declarations, &format!("    exit({name}());\n"));
        let module = program_module(&database_with(source.as_bytes()), &format!("lower_ended_{name}"));
        assert_eq!(module_verify(&module), Ok(()), "{name}");
        let function = root_function(&module, name);
        let opcodes: Vec<Opcode> = function.instructions.iter().map(|instruction| instruction.opcode).collect();
        assert!(opcodes.ends_with(&[Opcode::CallC, Opcode::Trap]), "{name}: {opcodes:?}");
        assert_eq!(module_run(module).code, Some(42), "{name}");
    }
}

/// A comparison gives a `b1` that is widened to the `b8` of its type; a branch reads the `b1` and compares no second
/// time, in a later block too, while a `b8` from elsewhere is compared with zero.
#[test]
fn a_branch_on_a_comparison_takes_the_comparisons_own_truth() {
    let declarations = "const compared := fn(value: s32) -> s32 {\n    if value < 9 {\n        return 42;\n    }\n    \
                        return 7;\n};\n\n\
                        const kept := fn(value: s32) -> s32 {\n    let less := value < 9;\n    if value == 1 {\n        \
                        return 1;\n    }\n    if less {\n        return 0;\n    }\n    return 7;\n};\n\n\
                        const held := fn(value: b8) -> s32 {\n    if value {\n        return 0;\n    }\n    \
                        return 7;\n};\n";
    let source = exiting(declarations, "    exit(compared(3) + kept(3) + held(true));\n");
    let module = program_module(&database_with(source.as_bytes()), "lower_branch_on_comparison");
    assert_eq!(module_verify(&module), Ok(()));
    for (name, compares) in [
        ("compared", vec![Opcode::CompareLess]),
        ("kept", vec![Opcode::CompareLess, Opcode::Equal]),
        ("held", vec![Opcode::NotEqual]),
    ] {
        let function = root_function(&module, name);
        let is_compare = |opcode: &Opcode| matches!(opcode, Opcode::CompareLess | Opcode::Equal | Opcode::NotEqual);
        let opcodes = function.instructions.iter().map(|instruction| instruction.opcode);
        assert_eq!(opcodes.filter(is_compare).collect::<Vec<Opcode>>(), compares, "{name}");
    }
    assert_eq!(module_run(module).code, Some(42));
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
        "const LAST: s32 = 9;\n\nconst pick := fn(value: s32) -> s32 {\n    return switch value {\n        case 0, 7: { 1 };\n        \
         case -2: { 2 };\n        case n if n < 0: { 3 };\n        case LAST: { 4 };\n        case _: { 0 };\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    return pick(7) + (pick(-2) * 5) + (pick(-3) * 25) + pick(9) + pick(3) + (pick(0) * 125);\n};\n",
        1 + 10 + 75 + 4 + 125,
    );
    answers(
        "lower_switch_truth",
        "const pick := fn(value: b8) -> s32 {\n    return switch value {\n        case true: { 40 };\n        case false: { 2 };\n    };\n};\n\n\
         const last := fn(value: b8) -> s32 {\n    switch value {\n        case false: { return 0; };\n        case _: { return 100; };\n    }\n};\n\n\
         const answer := fn() -> s32 {\n    return pick(true) + pick(false) + last(true) + last(false);\n};\n",
        142,
    );
}

#[test]
fn a_switch_binds_a_variant_s_payload_and_a_guard_reads_it() {
    answers(
        "lower_switch_union",
        "const total := fn(reading: Reading) -> s32 {\n    return switch reading {\n        case .counted(n) if n > 10 and let half := n - 10 and half < 5: { half };\n        \
         case .scaled(pair) if let .counted(n) := Reading.counted(pair.left) and n == 3: { n * pair.right };\n        \
         case .counted(n): { n * 10 };\n        case .scaled(_): { 100 };\n        case .missing: { 1 };\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    return total(.counted(12)) + total(.counted(4)) + total(.scaled(.{ left = 3, right = 7 }))\n        \
         + total(.scaled(.{ left = 4, right = 7 })) + total(.missing);\n};\n"
            .replace("Reading.counted(pair.left)", "wrapped(pair.left)")
            .replace("const total", "const wrapped := fn(value: s32) -> Reading {\n    return .counted(value);\n};\n\nconst total")
            .as_str(),
        2 + 40 + 21 + 100 + 1,
    );
}

/// The variants of a generic union are its declaration's, whatever its arguments.
#[test]
fn a_switch_matches_the_variants_of_an_option() {
    answers(
        "lower_switch_option",
        "const doubled := fn(found: ?s32) -> s32 {\n    return switch found {\n        case .some(value): { value * 2 };\n        \
         case .none: { 1 };\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    let mut total: s32 = 0;\n    if let .some(value) := wrapped(5) { total = value; }\n    \
         return total + doubled(.some(20)) + doubled(.none);\n};\n\n\
         const wrapped := fn(value: s32) -> ?s32 {\n    return .some(value);\n};\n",
        5 + 40 + 1,
    );
}

/// An aggregate cannot cross an edge between blocks, so each arm writes it into one slot.
#[test]
fn a_switch_and_a_labelled_block_give_aggregates() {
    answers(
        "lower_switch_aggregate",
        "const build := fn(value: s32) -> Pair {\n    return block:found {\n        switch value {\n            \
         case 0: { break found .{ left = 1, right = 2 }; };\n            case _: {};\n        }\n        \
         switch value {\n            case 1: { .{ left = 10, right = 20 } };\n            case _: { .{ left = value, right = value } };\n        }\n    };\n};\n\n\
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
         switch column > 3 {\n                case true: { break; };\n                case false: {};\n            }\n            \
         switch row == 2 {\n                case true: { continue rows; };\n                case false: {};\n            }\n            \
         switch row == 4 {\n                case true: { break rows; };\n                case false: {};\n            }\n            \
         total = total + column;\n        }\n        total = total + 10;\n    }\n    return (total * 4) + row;\n};\n",
        // Rows 1 and 3 add 1 + 2 + 3 and 10 each, rows 2 and 4 nothing.
        32 * 4 + 4,
    );
}

/// A type without a value holds its parts' effects and ends its path where a value of it would be, R-060.
#[test]
fn a_value_of_an_empty_type_runs_its_parts_and_ends_the_path() {
    let declarations = "const Dead := struct {\n    left: s32;\n    right: noreturn;\n};\n\n\
        const Only := union {\n    never: noreturn;\n};\n\n\
        const leave := fn(status: s32) -> noreturn {\n    exit(status);\n};\n\n\
        const pointed := fn(dead: *Dead) -> s32 {\n    return dead.left;\n};\n\n\
        const field := fn(dead: Dead) -> s32 {\n    return dead.left;\n};\n\n";
    let bodies = [
        "    let dead: Dead = .{ left = 1, right = leave(3) };\n    return field(dead);\n",
        "    let only: Only = .never(leave(3));\n    return 1;\n",
        "    switch true {\n        case true if leave(3): {};\n        case _: { return 1; };\n    }\n",
    ];
    for (index, body) in bodies.into_iter().enumerate() {
        let program = format!("{declarations}const answer := fn() -> s32 {{\n{body}}};\n");
        answers(&format!("lower_empty_{index}"), &program, 3);
    }
}

/// The operand of a call ends the path before the value a `break` hands on is made, and no path joins there.
#[test]
fn a_break_whose_value_never_arrives_leaves_nothing_to_join() {
    let program = "const same := fn(x: u32) -> u32 {\n    return x;\n};\n\n\
                   const kept := fn(done: b8) -> u32 {\n    let x: u32 = block:a {\n        \
                   switch done {\n            case true: { break a 3; };\n            case false: { break a same({ exit(7); }); };\n        \
                   }\n    };\n    return x;\n};\n\nconst never := fn() -> u32 {\n    \
                   let x: u32 = block:a { break a same({ exit(7); }); };\n};\n\n";
    let answer =
        |call: &str| format!("{program}const answer := fn() -> s32 {{\n    let x := {call};\n    return 1;\n}};\n");
    assert_eq!(answer_run(&answer("kept(true)"), "lower_break_kept"), Some(1));
    assert_eq!(answer_run(&answer("kept(false)"), "lower_break_dies"), Some(7));
    assert_eq!(answer_run(&answer("never()"), "lower_break_never"), Some(7));
}

/// `return`, `break` and `continue` in a capture block are the enclosing function's and loop's, R-066, and a `mut`
/// capture writes the caller's local itself.
#[test]
fn a_capture_block_writes_its_captures_and_jumps_in_the_function_around_it() {
    let source = exiting(
        "const answer := fn(stop: s32) -> s32 {
    let mut total: s32 = 0;
    let mut index: s32 = 0;
    loop {
        [stop, mut index, mut total] {
            index = index + 1;
            switch index == 2 {
                case true: { continue; };
                case false: {};
            }
            switch index == stop {
                case true: { break; };
                case false: {};
            }
            total = total + index;
        }
    }
    let raised := [total] { let one: s32 = 1; total + one };
    [raised] {
        switch raised == 9 {
            case true: { return raised * 4; };
            case false: {};
        }
    }
    return raised;
};
",
        "    exit(answer(5) + answer(4));\n",
    );
    let module = program_module(&database_with(source.as_bytes()), "lower_capture_block");
    assert_eq!(module_verify(&module), Ok(()));
    // 1 + 3 + 4 and one is 9, times 4; 1 + 3 and one is 5.
    assert_eq!(module_run(module).code, Some(41));
}

/// The bound is the count of back edges, so `limit iterations 3` runs its block at most four times, R-067.
#[test]
fn a_loop_past_its_limit_traps_at_its_word() {
    let program = |bound: &str, last: u32| {
        format!(
            "const LIMIT: u32 = 3;\n\nconst counted := fn(bound: u8) -> s32 {{\n    let mut count: s32 = 0;\n    \
             loop limit iterations {bound} {{\n        count = count + 1;\n        switch count == {last} {{\n            \
             case true: {{ return count; }};\n            case false: {{ continue; }};\n        }}\n    }}\n}};\n\n\
             const answer := fn() -> s32 {{\n    return counted(3);\n}};\n"
        )
    };
    for (index, bound) in ["3", "bound", "LIMIT"].into_iter().enumerate() {
        let name = format!("lower_loop_limit_{index}");
        assert_eq!(answer_run(&program(bound, 4), &format!("{name}_kept")), Some(4), "{bound}");
        assert_eq!(
            answer_run(&program(bound, 5), &format!("{name}_passed")),
            Some(101),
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

/// The prelude's forms as a program writes them, R-275: a `break` and a `continue` in a form's body act on the loop
/// around it as written, and a `let ... else` whose pattern takes every value runs its block for none.
#[test]
fn the_prelude_s_forms_run_natively() {
    let source = "scope main;

const Found := union { some: u64; none; };
const One := union { only: u64; };

const next := fn(at: u64) -> Found {
    if at > 4 { return .none; }
    return .some(at + 10);
};

const wrap := fn(value: u64) -> One { return .only(value); };

const pick := fn(flag: b8, other: b8, found: Found) -> u64 {
    let mut at: u64 = 0;
    let mut total: u64 = 0;
    while let .some(n) := next(at) { total = total + n; at = at + 1; }
    let .some(v) := found else { return total; };
    if let .some(w) := found and w > 3 { total = total + w; } else { total = total + 100; }
    if flag and other { total = total + v; }
    if flag or other { total = total + 1; }
    let both := flag and not other;
    let small: u64 = if both { v } else if flag { 7 } else { return 9; };
    return total + small;
};

const always := fn(value: u64) -> u64 {
    let kept := value else { return 900; };
    let .only(inner) := wrap(kept) else { return 901; };
    return inner;
};

const rows := fn(bound: u64) -> u64 {
    let mut total: u64 = 0;
    let mut row: u64 = 0;
    while:rows row < bound {
        row = row + 1;
        let mut column: u64 = 0;
        while true limit iterations 50 {
            column = column + 1;
            if column == 3 { continue; }
            if column > row { continue rows; }
            if row == 6 { break rows; }
            total = total + column;
        }
    }
    return total * 10 + row;
};

const show := fn(value: u64) { decimal_put(value); byte_put(32); };

const main := fn() {
    show(pick(true, true, .some(5)));
    show(pick(true, false, .some(3)));
    show(pick(false, true, .some(3)));
    show(pick(true, true, .none));
    show(always(42));
    show(rows(10));
    for:outer x in u64.(0)..5 {
        for y in u64.(0)..5 {
            if y > x { continue outer; }
            if x == 3 { break outer; }
            byte_put(97 + y);
        }
    }
};
";
    assert_eq!(program_run("lower_prelude_forms", source), (0, "78 164 9 60 42 266 aababc".to_owned()));
}

/// A pointer read as its pointee, R-283, is a condition, and an eager operand is of the type its parameter declares, so
/// what a quote keeps of it is the value and not the pointer.
#[test]
fn an_operand_read_through_a_pointer_has_the_type_its_template_asks() {
    let source = "scope main;

const meta := scope \"std/meta\";

const (two _ also _ after _) := fn(first: u64, second: u64, $then: meta.Code) -> meta.Code {
    return quote { { let saved := $first; let other := $second; $then; saved * 10 + other } };
};

const kept := fn() -> u64 {
    let mut count: u64 = 3;
    let pointer := &mut count;
    return two pointer also count after { count = 7; };
};

const conditions := fn(flag: b8) -> u64 {
    let pointer := &flag;
    let mut total: u64 = 0;
    if pointer { total = total + 1; }
    if not pointer { total = total + 10; }
    if pointer and flag { total = total + 100; }
    while pointer { total = total + 1000; break; }
    return total;
};

const show := fn(value: u64) { decimal_put(value); byte_put(32); };

const main := fn() {
    show(kept());
    show(conditions(true));
    show(conditions(false));
};
";
    assert_eq!(program_run("lower_converted_operands", source), (0, "33 1101 10 ".to_owned()));
}

const GENERATED_DEPTH_MAX: u32 = 4;
const GENERATED_STEPS_MAX: u32 = 20_000;

/// What the generated programs share: numbers of their type without a context, and a union made from a number.
const GENERATED_HEAD: &str = "scope main;

const N0: u64 = 0;
const N1: u64 = 1;
const N2: u64 = 2;
const N3: u64 = 3;
const N4: u64 = 4;
const N5: u64 = 5;

const Pair := struct {
    left: u64;
    right: u64;
};

const Kind := union {
    one: u64;
    pair: Pair;
    none;
};

const kind_of := fn(value: u64) -> Kind {
    return switch value {
        case 0: { .none };
        case n if n < 4: { .one(n) };
        case _: { .pair(.{ left = value, right = value + 1 }) };
    };
};

const mark := fn(value: u64) -> u64 {
    decimal_put(value);
    byte_put(32);
    return value;
};

";

/// A number of a generated program.
enum Number {
    Literal(u64),
    /// A variable, by its index and how it is written.
    Variable(usize, String),
    Marked(Box<Number>),
    Sum(Box<Number>, Box<Number>),
    Switch(Box<Choice>),
    Block {
        label: Option<usize>,
        steps: Vec<Step>,
        value: Box<Number>,
    },
}

enum Step {
    Set(usize, Number),
    Switch(Choice),
    /// A loop that leaves itself once its counter passes `turns`, with the back edges its `limit` allows.
    Loop {
        label: usize,
        turns: u64,
        limit: Option<u64>,
        steps: Vec<Step>,
    },
    Block {
        label: usize,
        steps: Vec<Step>,
    },
    /// `break`, by the target it leaves, whether it names it, and the value it hands on.
    Break {
        label: usize,
        named: bool,
        value: Option<Number>,
    },
    Continue {
        label: usize,
        named: bool,
    },
    /// `defer` over a block.
    Defer(Vec<Step>),
    Return,
}

enum Scrutinee {
    Number(Number),
    Less(Number, Number),
    Kind(Number),
}

/// A `switch`: each arm's patterns, as numbers of its scrutinee's own order or `None` for any, the variable it binds,
/// its guard's two sides, its statements and, where the `switch` is a number, its value.
struct Choice {
    scrutinee: Scrutinee,
    arms: Vec<ChoiceArm>,
}

struct ChoiceArm {
    patterns: Vec<Option<u64>>,
    binding: Option<usize>,
    guard: Option<(Number, Number)>,
    steps: Vec<Step>,
    value: Option<Number>,
}

/// Why a step does not go on to the next one.
enum Leave {
    Break(usize, u64),
    Continue(usize),
    Return,
    Trap,
    /// Past the steps or the numbers a program may take: the generator draws another.
    Discard,
}

/// What a jump may name where it stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Around {
    Loop,
    Block,
    Value,
}

struct ControlGenerator {
    random: Random,
    names: usize,
    /// The variables in scope, by their index and how a number reads them; the first three are written too.
    variables: Vec<(usize, String)>,
    around: Vec<(usize, Around)>,
    /// Inside a `defer`, which nothing leaves, R-056.
    is_deferred: bool,
}

impl ControlGenerator {
    fn draw(&mut self, limit: usize) -> usize {
        self.random.below(limit as u64) as usize
    }

    fn name(&mut self) -> usize {
        self.names += 1;
        self.names
    }

    fn number(&mut self, depth: u32) -> Number {
        let kinds = if depth == 0 { 3 } else { 8 };
        match self.draw(kinds) {
            0 => Number::Literal(self.draw(6) as u64),
            1 | 2 => {
                let index = self.draw(self.variables.len());
                let (variable, text) = self.variables[index].clone();
                Number::Variable(variable, text)
            }
            3 => Number::Marked(Box::new(self.number(depth - 1))),
            4 => Number::Sum(Box::new(self.number(depth - 1)), Box::new(self.number(depth - 1))),
            5 | 6 => Number::Switch(Box::new(self.choice(depth - 1, true))),
            _ => {
                let label = (self.draw(3) > 0).then(|| self.name());
                self.around.extend(label.map(|label| (label, Around::Value)));
                let scope = self.variables.len();
                let steps = self.steps(depth - 1);
                let value = Box::new(self.number(depth - 1));
                self.variables.truncate(scope);
                self.around.truncate(self.around.len() - usize::from(label.is_some()));
                Number::Block { label, steps, value }
            }
        }
    }

    fn steps(&mut self, depth: u32) -> Vec<Step> {
        (0..1 + self.draw(3)).map(|_| self.step(depth)).collect()
    }

    fn step(&mut self, depth: u32) -> Step {
        match self.draw(if depth == 0 { 1 } else { 7 }) {
            0 | 1 => Step::Set(self.draw(3), self.number(depth)),
            2 | 3 => Step::Switch(self.choice(depth - 1, false)),
            6 => {
                let around = std::mem::take(&mut self.around);
                let outer = std::mem::replace(&mut self.is_deferred, true);
                let steps = self.steps(depth - 1);
                (self.around, self.is_deferred) = (around, outer);
                Step::Defer(steps)
            }
            4 => {
                let label = self.name();
                let turns = 1 + self.draw(3) as u64;
                let limit = [None, Some(turns - 1), Some(turns), Some(turns + 1)][self.draw(4)];
                Step::Loop { label, turns, limit, steps: self.target_steps(label, Around::Loop, depth) }
            }
            _ => {
                let label = self.name();
                Step::Block { label, steps: self.target_steps(label, Around::Block, depth) }
            }
        }
    }

    fn target_steps(&mut self, label: usize, around: Around, depth: u32) -> Vec<Step> {
        self.around.push((label, around));
        let steps = self.steps(depth - 1);
        self.around.pop();
        steps
    }

    /// A statement that leaves what is around it, when anything is.
    fn jump(&mut self, depth: u32) -> Option<Step> {
        if !self.is_deferred && self.draw(8) == 0 {
            return Some(Step::Return);
        }
        if self.around.is_empty() {
            return None;
        }
        let index = self.draw(self.around.len());
        let (label, around) = self.around[index];
        let innermost = self.around[index + 1..].iter().all(|&(_, inner)| inner != Around::Loop);
        let named = around != Around::Loop || !innermost || self.draw(2) == 0;
        Some(match around {
            Around::Loop if self.draw(2) == 0 => Step::Continue { label, named },
            Around::Value => Step::Break { label, named, value: Some(self.number(depth)) },
            _ => Step::Break { label, named, value: None },
        })
    }

    /// A `switch` whose arms cover its scrutinee, each reached, the last of which goes on after it.
    fn choice(&mut self, depth: u32, gives: bool) -> Choice {
        let scrutinee = match self.draw(3) {
            0 => Scrutinee::Number(self.number(depth)),
            1 => Scrutinee::Less(self.number(depth), self.number(depth)),
            _ => Scrutinee::Kind(self.number(depth)),
        };
        let count = match scrutinee {
            Scrutinee::Number(_) => None,
            Scrutinee::Less(..) => Some(2),
            Scrutinee::Kind(_) => Some(3),
        };
        let mut left: Vec<u64> = (0..count.unwrap_or(6)).collect();
        let mut arms = Vec::new();
        while !left.is_empty() && self.draw(5) > 0 {
            let value = left[self.draw(left.len())];
            if self.draw(3) == 0 {
                let patterns = vec![[None, Some(value)][self.draw(2)]];
                arms.push(self.choice_arm(&scrutinee, patterns, true));
                continue;
            }
            left.retain(|&other| other != value);
            let mut patterns = vec![Some(value)];
            if left.len() > 1 && self.draw(4) == 0 {
                patterns.push(left.pop());
            }
            arms.push(self.choice_arm(&scrutinee, patterns, false));
        }
        if count.is_none() || !left.is_empty() {
            arms.push(self.choice_arm(&scrutinee, vec![None], false));
        }
        let last = arms.len() - 1;
        for (index, (arm, bound)) in arms.iter_mut().enumerate() {
            let scope = self.variables.len();
            self.variables.extend(bound.take());
            if arm.guard.is_some() {
                arm.guard = Some((self.number(depth.min(1)), self.number(depth.min(1))));
            }
            if self.draw(2) == 0 {
                arm.steps = self.steps(depth);
            }
            let jump = if index < last && self.draw(3) == 0 { self.jump(depth) } else { None };
            if jump.is_none() && gives {
                arm.value = Some(self.number(depth));
            }
            arm.steps.extend(jump);
            self.variables.truncate(scope);
        }
        Choice { scrutinee, arms: arms.into_iter().map(|(arm, _)| arm).collect() }
    }

    /// An arm before its guard, statements and value are drawn, with the variable they read.
    fn choice_arm(
        &mut self,
        scrutinee: &Scrutinee,
        patterns: Vec<Option<u64>>,
        guarded: bool,
    ) -> (ChoiceArm, Option<(usize, String)>) {
        let name = self.name();
        let text = match (scrutinee, patterns.as_slice()) {
            (Scrutinee::Number(_), [None]) if guarded => Some(format!("v{name}")),
            (Scrutinee::Kind(_), [Some(0)]) => Some(format!("v{name}")),
            (Scrutinee::Kind(_), [Some(1)]) => Some(format!("(v{name}.left + v{name}.right)")),
            _ => None,
        };
        let text = text.filter(|_| self.draw(3) > 0);
        let arm = ChoiceArm {
            patterns,
            binding: text.is_some().then_some(name),
            guard: guarded.then_some((Number::Literal(0), Number::Literal(0))),
            steps: Vec::new(),
            value: None,
        };
        (arm, text.map(|text| (name, text)))
    }
}

/// A variant's pattern, by its index in `Kind`, and the variable it binds.
fn variant_pattern(variant: u64, binding: Option<usize>) -> String {
    let bound = binding.map_or(String::new(), |binding| format!("(v{binding})"));
    format!("{}{bound}", [".one", ".pair", ".none"][variant as usize])
}

/// A generated program as nya writes it, in the core's forms and the prelude's, R-275.
struct ControlPrinter(String);

impl ControlPrinter {
    fn number(&mut self, number: &Number) {
        match number {
            Number::Literal(value) => self.0.push_str(&format!("N{value}")),
            Number::Variable(_, text) => self.0.push_str(text),
            Number::Marked(inner) => {
                self.0.push_str("mark(");
                self.number(inner);
                self.0.push(')');
            }
            Number::Sum(left, right) => self.pair(left, " + ", right),
            Number::Switch(choice) => {
                self.0.push('(');
                self.choice(choice);
                self.0.push(')');
            }
            Number::Block { label, steps, value } => {
                self.0.push('(');
                if let Some(label) = label {
                    self.0.push_str(&format!("block:l{label} "));
                }
                self.block(steps, Some(value));
                self.0.push(')');
            }
        }
    }

    fn pair(&mut self, left: &Number, operator: &str, right: &Number) {
        self.0.push('(');
        self.number(left);
        self.0.push_str(operator);
        self.number(right);
        self.0.push(')');
    }

    fn block(&mut self, steps: &[Step], value: Option<&Number>) {
        self.0.push_str("{\n");
        for step in steps {
            self.step(step);
            self.0.push('\n');
        }
        if let Some(value) = value {
            self.number(value);
        }
        self.0.push('}');
    }

    fn step(&mut self, step: &Step) {
        match step {
            Step::Set(variable, value) => {
                self.0.push_str(&format!("v{variable} = "));
                self.number(value);
                self.0.push(';');
            }
            Step::Switch(choice) => self.choice(choice),
            Step::Loop { label, turns, limit, steps } => {
                let limit = limit.map_or("none".to_owned(), |limit| format!("iterations {limit}"));
                let head = if label % 2 == 0 {
                    format!("while:l{label} c{label} < {turns} limit {limit} {{\nc{label} = c{label} + 1;\n")
                } else {
                    format!(
                        "loop:l{label} limit {limit} {{\nc{label} = c{label} + 1;\n\
                         switch c{label} > {turns} {{ case true: {{ break; }}; case false: {{}}; }}\n"
                    )
                };
                self.0.push_str(&format!("let mut c{label}: u64 = 0;\n{head}"));
                self.block(steps, None);
                self.0.push('}');
            }
            Step::Block { label, steps } => {
                self.0.push_str(&format!("block:l{label} "));
                self.block(steps, None);
            }
            Step::Break { label, named, value } => {
                self.0.push_str(&if *named { format!("break l{label}") } else { "break".to_owned() });
                if let Some(value) = value {
                    self.0.push(' ');
                    self.number(value);
                }
                self.0.push(';');
            }
            Step::Continue { label, named } => {
                self.0.push_str(&if *named { format!("continue l{label};") } else { "continue;".to_owned() });
            }
            Step::Defer(steps) => {
                self.0.push_str("defer ");
                self.block(steps, None);
            }
            Step::Return => self.0.push_str("return;"),
        }
    }

    /// A choice of two arms as the prelude's `if` or `if let` where one says it, whether it did.
    fn condition(&mut self, choice: &Choice) -> bool {
        let [first, second] = choice.arms.as_slice() else { return false };
        if second.guard.is_some() || second.binding.is_some() {
            return false;
        }
        match (&choice.scrutinee, first.patterns.as_slice(), second.patterns.as_slice()) {
            (Scrutinee::Less(left, right), [Some(1)], _) if first.guard.is_none() => {
                self.0.push_str("if ");
                self.pair(left, " < ", right);
            }
            (Scrutinee::Kind(number), [Some(variant)], [None]) => {
                self.0.push_str(&format!("if let {} := kind_of(", variant_pattern(*variant, first.binding)));
                self.number(number);
                self.0.push(')');
                if let Some((left, right)) = &first.guard {
                    self.0.push_str(" and ");
                    self.pair(left, " < ", right);
                }
            }
            _ => return false,
        }
        self.0.push(' ');
        self.block(&first.steps, first.value.as_ref());
        self.0.push_str(" else ");
        self.block(&second.steps, second.value.as_ref());
        true
    }

    fn choice(&mut self, choice: &Choice) {
        if self.condition(choice) {
            return;
        }
        self.0.push_str("switch ");
        match &choice.scrutinee {
            Scrutinee::Number(number) => self.number(number),
            Scrutinee::Less(left, right) => self.pair(left, " < ", right),
            Scrutinee::Kind(number) => {
                self.0.push_str("kind_of(");
                self.number(number);
                self.0.push(')');
            }
        }
        self.0.push_str(" {\n");
        for arm in &choice.arms {
            let bound = arm.binding.map(|binding| format!("v{binding}"));
            let patterns: Vec<String> = arm
                .patterns
                .iter()
                .map(|pattern| match (&choice.scrutinee, pattern) {
                    (_, None) => bound.clone().unwrap_or("_".to_owned()),
                    (Scrutinee::Number(_), Some(value)) => value.to_string(),
                    (Scrutinee::Less(..), Some(value)) => (*value == 1).to_string(),
                    (Scrutinee::Kind(_), Some(variant)) => variant_pattern(*variant, arm.binding),
                })
                .collect();
            self.0.push_str(&format!("case {}", patterns.join(", ")));
            if let Some((left, right)) = &arm.guard {
                self.0.push_str(" if ");
                self.pair(left, " < ", right);
            }
            self.0.push_str(": ");
            self.block(&arm.steps, arm.value.as_ref());
            self.0.push_str(";\n");
        }
        self.0.push('}');
    }
}

/// A generated program run here, statement by statement as the specs state each, the reference of its native run.
struct ControlEvaluator {
    values: Vec<u64>,
    output: String,
    steps: u32,
}

impl ControlEvaluator {
    fn number(&mut self, number: &Number) -> Result<u64, Leave> {
        Ok(match number {
            Number::Literal(value) => *value,
            Number::Variable(variable, _) => self.values[*variable],
            Number::Marked(inner) => {
                let value = self.number(inner)?;
                self.output.push_str(&format!("{value} "));
                value
            }
            Number::Sum(left, right) => {
                let left = self.number(left)?;
                left.checked_add(self.number(right)?).ok_or(Leave::Discard)?
            }
            Number::Switch(choice) => self.choice(choice)?,
            Number::Block { label, steps, value } => match self.block(steps, Some(value)) {
                Err(Leave::Break(target, value)) if Some(target) == *label => value,
                run => run?,
            },
        })
    }

    fn less(&mut self, left: &Number, right: &Number) -> Result<bool, Leave> {
        let left = self.number(left)?;
        Ok(left < self.number(right)?)
    }

    fn choice(&mut self, choice: &Choice) -> Result<u64, Leave> {
        // A scrutinee's order in its patterns, and what a pattern of it binds.
        let (order, bound) = match &choice.scrutinee {
            Scrutinee::Number(number) => {
                let value = self.number(number)?;
                (value, value)
            }
            Scrutinee::Less(left, right) => (u64::from(self.less(left, right)?), 0),
            Scrutinee::Kind(number) => match self.number(number)? {
                0 => (2, 0),
                value @ 1..=3 => (0, value),
                value => (1, value.checked_mul(2).and_then(|twice| twice.checked_add(1)).ok_or(Leave::Discard)?),
            },
        };
        for arm in &choice.arms {
            if !arm.patterns.iter().any(|pattern| pattern.is_none_or(|value| value == order)) {
                continue;
            }
            if let Some(binding) = arm.binding {
                self.values[binding] = bound;
            }
            if let Some((left, right)) = &arm.guard
                && !self.less(left, right)?
            {
                continue;
            }
            return self.block(&arm.steps, arm.value.as_ref());
        }
        panic!("a generated `switch` covers every value")
    }

    /// A block and its value, whose defers run once it has one or a jump leaves it, but no trap, R-056.
    fn block(&mut self, steps: &[Step], value: Option<&Number>) -> Result<u64, Leave> {
        let mut deferred = Vec::new();
        let run = self.statements(steps, &mut deferred);
        let left = run.and_then(|()| value.map_or(Ok(0), |value| self.number(value)));
        if !matches!(left, Err(Leave::Trap | Leave::Discard)) {
            for steps in deferred.into_iter().rev() {
                self.block(steps, None)?;
            }
        }
        left
    }

    fn statements<'steps>(&mut self, steps: &'steps [Step], deferred: &mut Vec<&'steps [Step]>) -> Result<(), Leave> {
        for step in steps {
            self.steps += 1;
            if self.steps > GENERATED_STEPS_MAX {
                return Err(Leave::Discard);
            }
            match step {
                Step::Set(variable, value) => self.values[*variable] = self.number(value)?,
                Step::Switch(choice) => {
                    self.choice(choice)?;
                }
                Step::Loop { label, turns, limit, steps } => {
                    for turn in 0..*turns {
                        match self.block(steps, None) {
                            Err(Leave::Break(target, _)) if target == *label => break,
                            Err(Leave::Continue(target)) if target == *label => {}
                            run => _ = run?,
                        }
                        if *limit == Some(turn) {
                            return Err(Leave::Trap);
                        }
                    }
                }
                Step::Block { label, steps } => match self.block(steps, None) {
                    Err(Leave::Break(target, _)) if target == *label => {}
                    run => _ = run?,
                },
                Step::Break { label, value, .. } => {
                    let value = value.as_ref().map_or(Ok(0), |value| self.number(value))?;
                    return Err(Leave::Break(*label, value));
                }
                Step::Continue { label, .. } => return Err(Leave::Continue(*label)),
                Step::Defer(steps) => deferred.push(steps),
                Step::Return => return Err(Leave::Return),
            }
        }
        Ok(())
    }
}

/// Generated programs of nested `switch`es, loops, labelled blocks, `defer`s and returns, as statements and as values,
/// print natively what the reference evaluator prints, and trap where a `limit` is passed.
#[test]
fn generated_control_flow_runs_as_the_reference_evaluator_does() {
    let name = "lower::control::generated_control_flow_runs_as_the_reference_evaluator_does";
    seeded_run(&SeededTest::new("backend", name, 200), |seed| {
        let variables = (0..3).map(|index| (index, format!("v{index}"))).collect();
        let mut generator = ControlGenerator {
            random: Random::from_seed(seed),
            names: 2,
            variables,
            around: Vec::new(),
            is_deferred: false,
        };
        let (steps, output, trapped) = loop {
            let mut steps = generator.steps(GENERATED_DEPTH_MAX);
            let last = |index: usize| Number::Marked(Box::new(Number::Variable(index, format!("v{index}"))));
            steps.extend((0..3).map(|index| Step::Set(index, last(index))));
            let values = vec![0; generator.names + 1];
            let mut evaluator = ControlEvaluator { values, output: String::new(), steps: 0 };
            match evaluator.block(&steps, None) {
                Ok(_) | Err(Leave::Return) => break (steps, evaluator.output, false),
                Err(Leave::Trap) => break (steps, evaluator.output, true),
                Err(Leave::Discard) => {}
                Err(Leave::Break(..) | Leave::Continue(_)) => panic!("a generated jump leaves what is around it"),
            }
        };
        let mut printer = ControlPrinter(GENERATED_HEAD.to_owned());
        printer.0.push_str("const main := fn() {\nlet mut v0: u64 = 0;\nlet mut v1: u64 = 0;\nlet mut v2: u64 = 0;\n");
        printer.block(&steps, None);
        printer.0.push_str("\n};\n");
        let (code, printed) = program_run("control_generated", &printer.0);
        if (code != 0, printed.as_str()) != (trapped, output.as_str()) {
            let expected = if trapped { "a trap" } else { "0" };
            return Err(format!("{}\ngives {code}, {printed:?}; {expected}, {output:?} expected", printer.0));
        }
        Ok(())
    });
}

/// The body of an arm is one expression or one statement, and its `;` drops no value, R-046, R-061.
#[test]
fn r046_an_arm_without_braces_gives_its_value_or_runs_its_statement() {
    answers(
        "lower_short_arms",
        "const pick := fn(value: s32) -> s32 {\n    return switch value {\n        case 0: 1;\n        case 1: { 2 };\n        \
         case n if n < 5: if n == 2 { 3 } else { 4 };\n        case _: switch value { case 5: 5; case _: 6; };\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    let mut total: s32 = 0;\n    let mut index: s32 = 0;\n    loop limit none {\n        \
         index += 1;\n        switch index {\n            case 1: continue;\n            case 2: total += 10;\n            \
         case 4: break;\n            case _: {};\n        }\n    }\n    \
         return total + index + pick(0) + pick(1) + pick(2) + pick(3) + pick(5) + pick(9);\n};\n",
        10 + 4 + 1 + 2 + 3 + 4 + 5 + 6,
    );
}

/// `name @ pattern` binds a copy of the value the pattern matches, R-212.
#[test]
fn r212_a_name_for_the_whole_holds_the_matched_value() {
    answers(
        "lower_whole_by_value",
        "const kept := fn(reading: Reading) -> Reading {\n    return switch reading {\n        \
         case whole @ .counted(n) if n > 10: whole;\n        case .scaled(both): .counted(both.left);\n        \
         case whole @ .counted(_), whole @ .missing: whole;\n    };\n};\n\n\
         const total := fn(reading: Reading) -> s32 {\n    return switch kept(reading) {\n        \
         case .counted(few @ 3): few * 10;\n        case .counted(n): n;\n        case .scaled(_): 1000;\n        \
         case .missing: 100;\n    };\n};\n\n\
         const answer := fn() -> s32 {\n    return total(.counted(12)) + total(.counted(3)) \
         + total(.scaled(.{ left = 7, right = 1 })) + total(.missing);\n};\n",
        12 + 30 + 7 + 100,
    );
}

/// Through a pointer the name for the whole is a pointer to it, of the same mutability, R-212.
#[test]
fn r212_a_name_for_the_whole_behind_a_pointer_writes_through() {
    answers(
        "lower_whole_by_pointer",
        "const change := fn(reading: *mut Reading) {\n    switch reading {\n        case whole @ .counted(n): {\n            \
         *n += 1;\n            *whole = .scaled(.{ left = *n, right = 2 });\n        };\n        \
         case .scaled(pair): pair.left = 50;\n        case .missing: {};\n    }\n};\n\n\
         const answer := fn() -> s32 {\n    let mut reading: Reading = .counted(4);\n    change(&mut reading);\n    \
         let first := left(reading);\n    change(&mut reading);\n    return first + left(reading);\n};\n\n\
         const left := fn(reading: Reading) -> s32 {\n    return switch reading {\n        case .scaled(pair): pair.left;\n        \
         case _: 0;\n    };\n};\n",
        5 + 50,
    );
}

#[test]
fn r275_a_short_if_leaves_at_run_time() {
    answers(
        "lower_short_if",
        "const counted := fn(reading: Reading) -> s32 {\n    if let .counted(n) := reading: return n;\n    \
         if let .scaled(pair) := reading and pair.left > 5: return pair.left;\n    return 100;\n};\n\n\
         const answer := fn() -> s32 {\n    let mut total: s32 = 0;\n    let mut index: s32 = 0;\n    loop limit none {\n        \
         index += 1;\n        if index == 2: continue;\n        if index > 4: break;\n        total += index;\n    }\n    \
         return total + counted(.counted(20)) + counted(.scaled(.{ left = 7, right = 1 })) \
         + counted(.scaled(.{ left = 2, right = 1 })) + counted(.missing);\n};\n",
        1 + 3 + 4 + 20 + 7 + 100 + 100,
    );
}

#[test]
fn r270_a_word_behind_a_limit_goes_on_with_a_form_at_run_time() {
    let source = r#"scope main;

const meta := scope "std/meta";

const (retry _ limit _ otherwise _) := fn($value: meta.Code, $bound: meta.Limit, $other: meta.Code) -> meta.Code {
    return quote {
        block:tried {
            let mut passes: u32 = 0;
            loop limit $bound {
                if passes == 2 {
                    break tried $other;
                }
                passes += 1;
                if let .some(reading) := $value {
                    break tried reading;
                }
            }
        }
    };
};

const found := fn(value: u64) -> ?u64 {
    if value > 9 {
        return .none;
    }
    return .some(value);
};

const main := fn() {
    let kept: u64 = retry found(2) limit iterations 3 otherwise 70;
    let replaced: u64 = retry found(12) limit iterations 3 otherwise 70;
    decimal_put(kept);
    byte_put(32);
    decimal_put(replaced);
};
"#;
    assert_eq!(program_run("lower_limit_word", source), (0, "2 70".to_owned()));
}
