//! Calls: a result, an aggregate's bytes included, reaches its caller.

use backend::ir::opcode::Opcode;
use backend::ir::{IrFunction, module_verify};
use harness::sim::{Random, SeededTest, seeded_run};

use super::{
    HELLO_OUTPUT, STACK_KIB, assert_traps, database_with, executable_run, exiting, module_run, printing, program_build,
    program_module, root_function, source_run,
};

#[test]
fn a_string_result_reaches_its_caller_through_its_slot() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\n\
        const greeting := fn() -> String {\n    return \"hello, world\";\n};\n\n\
        const same := fn(text: String) -> String {\n    return text;\n};\n\n\
        const main := fn() {\n    io.println(same(greeting()));\n};\n";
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
    let opcodes: Vec<Opcode> = pick.instructions.iter().map(|instruction| instruction.opcode).collect();
    assert_eq!(opcodes, [Opcode::TailCall], "the call of itself takes its frame, R-390");
}

fn holds_tail_call(function: &IrFunction) -> bool {
    function.instructions.iter().any(|instruction| instruction.opcode == Opcode::TailCall)
}

const FRAMES_TAKEN: &str = "const Pair := struct {
    left: u64;
    right: u64;
};

const triangle := fn(count: u64, total: u64) -> u64 {
    if count == 0 {
        return total;
    }
    return triangle(count - 1, total + count);
};

const swapped := fn(count: u64, first: Pair, second: Pair) -> Pair {
    if count == 0 {
        return first;
    }
    return swapped(count - 1, second, first);
};

const summed := fn(items: Slice(*u64), rounds: u64, total: u64) -> u64 {
    if rounds == 0 {
        return total;
    }
    return summed(items[0..], rounds - 1, total + items[1]);
};

const Pair.moved := fn(pair: Pair, count: u64) -> u64 {
    if count == 0 {
        return pair.left;
    }
    return Pair.{ left = pair.left + 1, right = pair.right }.moved(count - 1);
};

const same := fn(value: $T, count: u64) -> T {
    switch count {
        case 0: return value;
        case _: return same(value, count - 1);
    }
};

const deferred_before := fn(count: u64) -> u64 {
    {
        defer triangle(1, 0);
    }
    if count == 0 {
        return 0;
    }
    return deferred_before(count - 1);
};

const stopped := fn(count: s32) -> s32 {
    return stopped(exit(42));
};
";

/// Each function calls itself a million times on a stack of 64 KiB, R-390.
#[test]
fn a_self_call_that_a_return_gives_takes_its_callers_frame() {
    let body = "    let many: u64[2] = u64[2].{ 1, 2 };
    let pair := swapped(1000001, Pair.{ left = 1, right = 2 }, Pair.{ left = 3, right = 4 });
    let nine: u8 = 9;
    if triangle(1000000, 0) != 500000500000 { exit(1); }
    if pair.left != 3 or pair.right != 4 { exit(2); }
    if summed(many[..], 1000000, 0) != 2000000 { exit(3); }
    if pair.moved(1000000) != 1000003 { exit(4); }
    if same(nine, 1000000) != 9 { exit(5); }
    if deferred_before(1000000) != 0 { exit(6); }
    if counted != 500000500000 { exit(7); }
    exit(stopped(1));
";
    let constant = "\nconst counted := triangle(1000000, 0);\n";
    let source = exiting(&format!("{FRAMES_TAKEN}{constant}"), body);
    let module = program_module(&database_with(source.as_bytes()), "lower_frames_taken");
    assert_eq!(module_verify(&module), Ok(()));
    for name in ["triangle", "swapped", "summed", "Pair.moved", "deferred_before"] {
        assert!(holds_tail_call(&root_function(&module, name)), "{name}");
    }
    for mode in ["debug", "release"] {
        let program = program_build(&format!("lower_frames_taken_{mode}"), source.as_bytes(), mode);
        assert_eq!(executable_run(&program, Some(STACK_KIB)).code, Some(42), "{mode}");
    }
}

/// What R-390 names as a reason to keep the frame: a `defer` that waits, an argument that points into the frame, and a
/// call that is a part of the operand alone.
#[test]
fn a_self_call_that_needs_its_callers_frame_keeps_it() {
    let declarations = "const deferred := fn(count: s32) -> s32 {
    defer added(0);
    if count == 0 {
        return 2;
    }
    return deferred(count - 1);
};

const pointed := fn(value: *s32, count: s32) -> s32 {
    let next: s32 = value + 1;
    if count == 0 {
        return next;
    }
    return pointed(&next, count - 1);
};

const sliced := fn(items: Slice(*s32), count: s32) -> s32 {
    let next: s32[1] = s32[1].{ items[0] + 1 };
    if count == 0 {
        return next[0];
    }
    return sliced(next[..], count - 1);
};

const added := fn(count: s32) -> s32 {
    if count == 0 {
        return 0;
    }
    return added(count - 1) + 1;
};

const nothing := fn(value: s32) { };

const passed := fn(count: s32) -> s32 {
    defer nothing(added(count));
    if count == 0 {
        return 0;
    }
    return passed(count - 1);
};

const kept := fn() -> s32 {
    let one: s32 = 1;
    let ones: s32[1] = s32[1].{ 1 };
    return deferred(3) + pointed(&one, 9) + sliced(ones[..], 9) + added(18) + passed(3);
};

const evaluated := kept();
";
    let body = "    if evaluated != kept() { exit(1); }
    exit(kept());
";
    let source = exiting(declarations, body);
    let module = program_module(&database_with(source.as_bytes()), "lower_frames_kept");
    assert_eq!(module_verify(&module), Ok(()));
    for name in ["deferred", "pointed", "sliced", "added", "passed"] {
        assert!(!holds_tail_call(&root_function(&module, name)), "{name}");
    }
    for mode in ["debug", "release"] {
        let program = program_build(&format!("lower_frames_kept_{mode}"), source.as_bytes(), mode);
        assert_eq!(executable_run(&program, None).code, Some(42), "{mode}");
    }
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
        digit_print(next(twice(2)));\n    }\n    {\n        const next := fn(other: s32) -> s32 {\n            \
        return other + 2;\n        };\n        digit_print(next(twice(2)));\n    }\n};\n";
    assert_eq!(printed("calls_body_functions", source), "56");
    let module = program_module(&database_with(&printing(source)), "lower_body_functions");
    assert_eq!(module_verify(&module), Ok(()));
    let holder = "main.main() -> void";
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

/// The types of a generated function's parameters, the first two its result's: a digit, a text of one and a value
/// without bytes.
const GENERATED_TYPES: &[&str] = &["s32", "String", "void"];
const GENERATED_FUNCTIONS_MAX: u64 = 5;
const GENERATED_PARAMETERS_MAX: u64 = 9;
const GENERATED_DEPTH_MAX: u32 = 3;

/// Functions `f<index>` of drawn parameters and results, each printing its index and giving back its first parameter
/// of its result's type, and the calls of `main`, whose output the generator computes as it writes them.
struct CallGenerator {
    random: Random,
    functions: Vec<(Vec<usize>, usize)>,
    expected: String,
}

impl CallGenerator {
    fn draw(&mut self, limit: usize) -> usize {
        self.random.below(limit as u64) as usize
    }

    /// An expression of type `kind` as written, its output added to `expected` in evaluation order, and its value: the
    /// digit or the letter a later print of it shows.
    fn expression(&mut self, kind: usize, depth: u32) -> (String, char) {
        let candidates: Vec<usize> =
            (0..self.functions.len()).filter(|&index| self.functions[index].1 == kind).collect();
        if depth == 0 || candidates.is_empty() || self.draw(4) == 0 {
            let digit = char::from(b'0' + self.draw(10) as u8);
            return match kind {
                0 => {
                    self.expected.push(digit);
                    (format!("mark({digit})"), digit)
                }
                1 => (format!("\"{digit}\""), digit),
                _ => ("empty()".to_owned(), ' '),
            };
        }
        let callee = candidates[self.draw(candidates.len())];
        let parameters = self.functions[callee].0.clone();
        let mut arguments = Vec::new();
        let mut returned = ' ';
        for (position, &parameter) in parameters.iter().enumerate() {
            let (text, value) = self.expression(parameter, depth - 1);
            if parameters[..position].iter().all(|&earlier| earlier != parameter) && parameter == kind {
                returned = value;
            }
            arguments.push(text);
        }
        self.expected.push(char::from(b'0' + callee as u8));
        (format!("f{callee}({})", arguments.join(", ")), returned)
    }

    fn program(&mut self) -> String {
        let mut source = "@c_import const fflush: fn(stream: u64) -> s32;\n\n\
             @c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\n\
             const mark := fn(value: s32) -> s32 {\n    digit_print(value);\n    return value;\n};\n\n\
             const empty := fn() -> void {};\n\n\
             const text_print := fn(text: String) {\n    fflush(0);\n    write(1, text.start, text.count);\n};\n\n"
            .to_owned();
        for index in 0..1 + self.draw(GENERATED_FUNCTIONS_MAX as usize) {
            let result = self.draw(2);
            let mut parameters: Vec<usize> =
                (0..self.draw(GENERATED_PARAMETERS_MAX as usize)).map(|_| self.draw(GENERATED_TYPES.len())).collect();
            parameters.insert(self.draw(parameters.len() + 1), result);
            let list: Vec<String> = parameters
                .iter()
                .enumerate()
                .map(|(position, &kind)| format!("p{position}: {}", GENERATED_TYPES[kind]))
                .collect();
            let first = parameters.iter().position(|&kind| kind == result).expect("the result's type is a parameter's");
            source.push_str(&format!(
                "const f{index} := fn({}) -> {} {{\n    digit_print({index});\n    return p{first};\n}};\n\n",
                list.join(", "),
                GENERATED_TYPES[result]
            ));
            self.functions.push((parameters, result));
        }
        source.push_str("const main := fn() {\n");
        for _ in 0..4 {
            let kind = self.draw(2);
            let (text, value) = self.expression(kind, GENERATED_DEPTH_MAX);
            let print = if kind == 0 { "digit_print" } else { "text_print" };
            source.push_str(&format!("    {print}({text});\n"));
            self.expected.push(value);
        }
        source.push_str("};\n");
        source
    }
}

/// Generated nested calls print in the order R-326 states and hand every argument, aggregates and arguments past the
/// registers among them, to its parameter, against the output the generator computes.
#[test]
fn generated_calls_evaluate_in_order_and_pass_every_argument() {
    let test =
        SeededTest::new("backend", "lower::calls::generated_calls_evaluate_in_order_and_pass_every_argument", 200);
    seeded_run(&test, |seed| {
        let mut generator =
            CallGenerator { random: Random::from_seed(seed), functions: Vec::new(), expected: String::new() };
        let source = generator.program();
        let run = source_run("calls_generated", &printing(&source));
        if (run.code, run.stdout.as_str()) != (0, generator.expected.as_str()) {
            return Err(format!("{source}\nprints {:?}, {:?} expected", run.stdout, generator.expected));
        }
        Ok(())
    });
}

/// Recursion, mutual recursion, aggregates of three words and with a string and another aggregate inside, passed and
/// given back through calls of calls, and C calls taking a pointer and giving a scalar.
const RECURSION_SOURCE: &str = r#"scope main;

@c_import(.{ symbol = "write" }) const code_write: fn(descriptor: s32, code: *u64, count: u64) -> s64;
@c_import(.{ symbol = "labs" }) const magnitude: fn(value: s64) -> u64;
@c_import const strlen: fn(bytes: *u8) -> u64;

const Vector := struct { x: s64; y: s64; z: s64; };
const Named := struct { name: String; at: Vector; tag: u8; };

const code_put := fn(code: u64) {
    let written := code_write(1, &code, 1);
};

const decimal_put := fn(value: u64) {
    switch value < 10 { case true: {}; case false: { decimal_put(value / 10); }; }
    code_put((value % 10) + 48);
};

const line_put := fn(value: s64) {
    switch value < 0 { case true: { code_put(45); }; case false: {}; }
    decimal_put(magnitude(value));
    code_put(10);
};

const factorial := fn(n: s64) -> s64 {
    return switch n < 2 { case true: { 1 }; case false: { n * factorial(n - 1) }; };
};

const fibonacci := fn(n: s64) -> s64 {
    return switch n < 2 { case true: { n }; case false: { fibonacci(n - 1) + fibonacci(n - 2) }; };
};

const is_even := fn(n: u64) -> b8 {
    return switch n == 0 { case true: { true }; case false: { is_odd(n - 1) }; };
};

const is_odd := fn(n: u64) -> b8 {
    return switch n == 0 { case true: { false }; case false: { is_even(n - 1) }; };
};

const add := fn(left: Vector, right: Vector) -> Vector {
    return .{ x = left.x + right.x, y = left.y + right.y, z = left.z + right.z };
};

const times := fn(vector: Vector, count: u64) -> Vector {
    return switch count == 0 {
        case true: { Vector.{ x = 0, y = 0, z = 0 } };
        case false: { add(vector, times(vector, count - 1)) };
    };
};

const moved := fn(named: Named, by: Vector) -> Named {
    return .{ name = named.name, at = add(named.at, by), tag = named.tag + 1 };
};

const main := fn() {
    line_put(factorial(20));
    line_put(fibonacci(20));
    line_put(switch is_even(1001) { case true: { 1 }; case false: { 0 }; });
    let zero: s64 = 0;
    let start: Named = .{ name = "origin", at = .{ x = 1, y = 2, z = zero - 3 }, tag = 7 };
    let end := moved(moved(start, .{ x = 10, y = 20, z = 30 }), times(start.at, 5));
    line_put(end.at.x);
    line_put(end.at.y);
    line_put(end.at.z);
    line_put(start.at.x);
    line_put(s64.(end.tag));
    line_put(switch strlen("counted by c") == 12 { case true: { 12 }; case false: { 0 }; });
};
"#;

#[test]
fn recursive_functions_and_aggregates_through_calls_give_their_values() {
    let run = source_run("calls_recursion", RECURSION_SOURCE.as_bytes());
    assert_eq!((run.code, run.stderr.as_str()), (0, ""), "{}", run.stdout);
    assert_eq!(run.stdout, "2432902008176640000\n6765\n0\n16\n32\n12\n1\n9\n12\n");
}

/// Defaults, R-063: `told` prints what it is given, so the output is the order of evaluation.
const DEFAULTS_SOURCE: &str = "const told := fn(value: s32) -> s32 {
    digit_print(value);
    return value;
};

const sum := fn(first: s32, second: s32 = told(first + 1), third: s32 = told(second + 1)) -> s32 {
    return first + second + third;
};

const bump := fn(count: *mut s32) -> s32 {
    *count = *count + 1;
    return *count;
};

const kept := fn(first: s32, second: s32, third: s32 = first, fourth: s32 = first + third) -> s32 {
    return third + fourth;
};

const Bag := struct {
    size: s32;
};

const SIZE_MAX: s32 = 9;

const Bag.fill := fn(bag: *mut Bag, by: s32 = SIZE_MAX - bag.size) -> s32 {
    bag.size = bag.size + by;
    return by;
};

const same := fn(value: $T, other: T = value) -> T {
    return other;
};

const line_end := fn() {
    let printed := putchar(10);
};

const main := fn() {
    digit_print(sum(told(1)));
    line_end();
    digit_print(sum(told(0), told(3)));
    line_end();
    digit_print(sum(told(1), 2, 3));
    line_end();
    let mut count: s32 = 1;
    digit_print(kept(count, bump(&mut count)));
    digit_print(count);
    line_end();
    let mut bag: Bag = .{ size = 2 };
    digit_print(bag.fill(3));
    digit_print(bag.fill());
    digit_print(bag.fill());
    digit_print(bag.size);
    line_end();
    let wide: s16 = 5;
    digit_print(same(told(4)));
    digit_print(same(told(4), 6));
    let widened := same(wide);
    digit_print(s32.(widened - 5));
    line_end();
};
";

#[test]
fn r063_a_default_is_evaluated_after_the_arguments_and_reads_each_once() {
    assert_eq!(printed("calls_defaults", DEFAULTS_SOURCE), "1236\n0347\n16\n32\n3409\n44460\n");
}

#[test]
fn r063_a_trap_in_a_default_names_the_call() {
    let source = "const share := fn(count: u32, each: u32 = 9 / count) -> u32 {\n    return each;\n};\n\n\
        const main := fn() {\n    let none: u32 = 0;\n    let each := share(none);\n};\n";
    let source = printing(source);
    let run = source_run("calls_default_trap", &source);
    assert_traps(&run, &source, "division", "let each := share(none);", "share(none)");
}

const VALUE_FUNCTIONS: &str = "
const double := fn(value: s32) -> s32 {
    return value + value;
};

const triple := fn(value: s32) -> s32 {
    return value + value + value;
};

const Operation := struct {
    kind: u8;
    function: fn(value: s32) -> s32 = triple;
};
";

#[test]
fn a_function_value_is_held_passed_returned_and_called() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const apply := fn(function: fn(s32) -> s32, value: s32) -> s32 {{
    return function(value);
}};

const pick := fn(first: b8) -> fn(value: s32) -> s32 {{
    if first {{ return double; }}
    return triple;
}};

const through := fn(operation: *Operation) -> s32 {{
    return operation.function(2);
}};

const main := fn() {{
    let mut chosen := double;
    digit_print(chosen(1));
    chosen = triple;
    digit_print(chosen(1));
    digit_print(apply(double, 2));
    digit_print(pick(true)(3));
    digit_print((pick(false))(3));
    let mut operation: Operation = .{{ kind = 1 }};
    digit_print(through(&operation));
    operation.function = double;
    digit_print(operation.function(4));
    let functions: (fn(value: s32) -> s32)[2] = .{{ triple, double }};
    digit_print(functions[0](1));
    digit_print(functions[1](1));
    const local := fn(value: s32) -> s32 {{ return value + 5; }};
    digit_print(apply(local, 0));
    let optional: ?fn(value: s32) -> s32 = .some(double);
    switch optional {{
        case .some(function): {{ digit_print(function(1)); }};
        case .none: {{ digit_print(0); }};
    }}
}};
"
    );
    assert_eq!(printed("calls_values", &source), "23469683252");
}

#[test]
fn a_call_through_a_value_reads_the_value_before_its_arguments() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const Function := fn(value: s32) -> s32;

const change := fn(function: *mut Function) -> s32 {{
    *function = triple;
    return 2;
}};

const main := fn() {{
    let mut chosen := double;
    digit_print(chosen(change(&mut chosen)));
    digit_print(chosen(2));
}};
"
    );
    assert_eq!(printed("calls_value_order", &source), "46", "the callee is evaluated first, R-326");
}

#[test]
fn a_call_through_a_value_passes_aggregates_and_values_without_bytes() {
    let source = "const Wide := struct {\n    a: s32;\n    b: u64;\n    c: u64;\n    d: s32;\n};\n\n\
        const turned := fn(wide: Wide, unit: void, add: s32) -> Wide {\n    \
        return .{ a = wide.d, b = wide.c, c = wide.b, d = wide.a + add };\n};\n\n\
        const quiet := fn(value: s32) {\n    digit_print(value);\n};\n\n\
        const main := fn() {\n    let function := turned;\n    \
        let wide := function(.{ a = 1, b = 2, c = 3, d = 4 }, .{}, 5);\n    digit_print(wide.a);\n    \
        digit_print(wide.d);\n    let nothing := quiet;\n    nothing(7);\n};\n";
    assert_eq!(printed("calls_value_aggregates", source), "467");
}

#[test]
fn a_c_function_is_a_value_by_nyas_convention() {
    let source = "const apply := fn(function: fn(value: s32) -> s32, value: s32) -> s32 {\n    \
        return function(value);\n};\n\n@c_import const abs: fn(value: s32) -> s32;\n\n\
        const main := fn() {\n    digit_print(apply(abs, -4));\n    let kept := abs;\n    digit_print(kept(-5));\n};\n";
    assert_eq!(printed("calls_value_c", source), "45");
    let module = program_module(&database_with(&printing(source)), "lower_value_c");
    assert_eq!(module_verify(&module), Ok(()));
}

#[test]
fn an_overloads_value_is_the_one_its_place_wants() {
    let source = "const size := fn(value: u8) -> s32 {\n    return 1;\n};\n\n\
        const size := fn(value: u64) -> s32 {\n    return 8;\n};\n\n\
        const of_byte := fn(function: fn(value: u8) -> s32) -> s32 {\n    return function(0);\n};\n\n\
        const main := fn() {\n    let wide: fn(value: u64) -> s32 = size;\n    digit_print(wide(0));\n    \
        digit_print(of_byte(size));\n};\n";
    assert_eq!(printed("calls_value_overload", source), "81");
}

#[test]
fn an_intrinsic_and_functions_giving_nothing_are_called_through_their_values() {
    let source = "@c_import const srand: fn(seed: u32);\n\n@c_import const exit: fn(status: s32) -> noreturn;\n\n\
        const main := fn() {\n    let offset: fn(value: u8) -> u64 = u8.offset;\n    \
        if offset(200) == 200 { digit_print(1); }\n    let seeding := srand;\n    seeding(1);\n    \
        digit_print(2);\n    let leaving := exit;\n    leaving(0);\n    digit_print(3);\n};\n";
    assert_eq!(printed("calls_value_intrinsic", source), "12");
}

#[test]
fn arguments_of_method_and_generic_calls_widen_to_their_parameters() {
    let source = "const Hero := struct { health: s32; };\n\n\
        const Hero.plus := fn(hero: *Hero, value: s32) -> s32 {\n    return hero.health + value;\n};\n\n\
        const second := fn(kept: $T, value: s32) -> s32 {\n    return value;\n};\n\n\
        const main := fn() {\n    let hero: Hero = .{ health = 2 };\n    let small: s8 = 3;\n    \
        digit_print(hero.plus(small));\n    digit_print(Hero.plus(&hero, small));\n    \
        digit_print(second(true, small));\n};\n";
    assert_eq!(printed("calls_widened_arguments", source), "553");
}

#[test]
fn function_literals_are_called_through_their_values() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const apply := fn(function: fn(value: s32) -> s32, value: s32) -> s32 {{
    return function(value);
}};

const pick := fn() -> fn(value: s32) -> s32 {{
    return fn(value: s32) -> s32 {{ return value + 7; }};
}};

const main := fn() {{
    const offset: s32 = 3;
    let mut step := fn(value: s32) -> s32 {{ return value + 1; }};
    digit_print(step(1));
    step = fn(value: s32) -> s32 {{ return value + offset; }};
    digit_print(step(1));
    digit_print(apply(fn(value: s32) -> s32 {{ return value * 2; }}, 4));
    digit_print(pick()(2));
    let operation: Operation = .{{ kind = 1, function = fn(value: s32) -> s32 {{ return value - 1; }} }};
    digit_print(operation.function(6));
    let outer := fn(value: s32) -> s32 {{
        let inner := fn(value: s32) -> s32 {{ return value + 5; }};
        return inner(value) + 1;
    }};
    digit_print(outer(1));
}};
"
    );
    assert_eq!(printed("calls_literals", &source), "248957");
    let module = program_module(&database_with(&printing(&source)), "lower_literals");
    assert_eq!(module_verify(&module), Ok(()));
    let symbols: Vec<String> = module.functions.iter().map(|function| module.symbols.text(function.symbol)).collect();
    for symbol in [
        "main.main() -> void.fn(s32) -> s32",
        "main.main() -> void.fn#1(s32) -> s32",
        "main.main() -> void.fn#4(s32) -> s32.fn(s32) -> s32",
    ] {
        assert!(symbols.iter().any(|known| known == symbol), "`{symbol}` among {symbols:?}");
    }
}

#[test]
fn functions_known_at_compile_time_are_called_directly() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const apply := fn($step: fn(value: s32) -> s32, value: s32) -> s32 {{
    return step(value);
}};

const twice := fn(value: s32, $step: fn(value: s32) -> s32) -> s32 {{
    return apply(step, apply(step, value));
}};

const mapped := fn(value: $T, $step: fn(item: T) -> $U) -> U {{
    return step(value);
}};

const kept := fn($step: fn(value: s32) -> s32) -> s32 {{
    let step_value := step;
    return step_value(1) + (step)(1);
}};

const same := fn(value: $T) -> T {{
    return value;
}};

const main := fn() {{
    const add := fn(value: s32) -> s32 {{ return value + 3; }};
    digit_print(apply(add, 1));
    digit_print(twice(1, fn(value: s32) -> s32 {{ return value * 2; }}));
    digit_print(mapped(true, fn(item: b8) -> s32 {{ if item {{ return 5; }} return 6; }}));
    digit_print(kept(add));
    digit_print(apply(same, 9));
}};
"
    );
    assert_eq!(printed("calls_known", &source), "44589");
    let database = database_with(&printing(&source));
    let module = program_module(&database, "lower_known");
    assert_eq!(module_verify(&module), Ok(()));
    let instances = database.program_instances();
    let symbols: Vec<String> =
        instances.reached.iter().map(|&(_, instance)| database.instance_symbol(instance)).collect();
    for symbol in [
        "main.apply[main.main() -> void.add(s32) -> s32](fn(s32) -> s32, s32) -> s32",
        "main.apply[main.main() -> void.fn(s32) -> s32](fn(s32) -> s32, s32) -> s32",
        "main.twice[main.main() -> void.fn(s32) -> s32](s32, fn(s32) -> s32) -> s32",
    ] {
        assert_eq!(symbols.iter().filter(|known| *known == symbol).count(), 1, "`{symbol}` among {symbols:?}");
    }
    let applied = symbols.iter().filter(|symbol| symbol.starts_with("main.apply[")).count();
    assert_eq!(applied, 3, "one instance for each function passed, R-053: {symbols:?}");
}

/// A generic function that only a literal or a function of a body calls has its instances lowered as any other.
#[test]
fn an_instance_called_only_inside_a_body_is_lowered() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const same := fn(value: $T) -> T {{
    return value;
}};

const apply := fn($step: fn(value: s32) -> s32, value: s32) -> s32 {{
    return step(value);
}};

const main := fn() {{
    const inner := fn(value: u8) -> u8 {{ return same(value); }};
    digit_print(apply(fn(value: s32) -> s32 {{ return same(value); }}, 4));
    if inner(7) == 7 {{ digit_print(7); }}
}};
"
    );
    assert_eq!(printed("calls_instance_inside", &source), "47");
}

/// A literal's captures are read and written as the caller's own locals, through a `$` parameter and through a function
/// value of the run, R-053.
#[test]
fn a_literal_with_captures_reads_and_writes_the_callers_locals() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const Pair := struct {{
    left: s32;
    right: s32;
}};

const each_known := fn($visit: fn(item: s32)) {{
    visit(1);
    visit(2);
}};

const passed_on := fn($visit: fn(item: s32)) {{
    each_known(visit);
}};

const each := fn(visit: fn(item: s32)) {{
    visit(1);
    visit(2);
}};

const each_through := fn($visit: fn(item: s32)) {{
    each(visit);
}};

const main := fn() {{
    let step: s32 = 1;
    let mut total: s32 = 0;
    each_known(fn[step, mut total](item: s32) {{ total += item * step; }});
    digit_print(total);
    passed_on(fn[mut total](item: s32) {{ total += item; }});
    digit_print(total);
    each(fn[mut total](item: s32) {{ total -= item; }});
    digit_print(total);
    let pair: Pair = .{{ left = 4, right = 5 }};
    each_through(fn[pair, mut total](item: s32) {{ total = pair.left + item; }});
    digit_print(total);
    each(fn[pair](item: s32) {{ digit_print(pair.right + item); }});
    each_known(fn[mut total](item: s32) {{
        each(fn[item, mut total](inner: s32) {{ total -= item * inner - inner; }});
    }});
    digit_print(total);
}};
"
    );
    assert_eq!(printed("calls_captures", &source), "3636673");
}

/// R-197: a side that never runs takes its functions with it, and a literal on the other side keeps its own code.
#[test]
fn a_literal_beside_a_side_that_never_runs_keeps_its_code() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const answer := fn() -> b8 {{
    return true;
}};

const READY: b8 = answer();

const each := fn(visit: fn(item: s32)) {{
    visit(1);
    visit(2);
}};

const main := fn() {{
    let mut total: s32 = 1;
    if READY {{
        each(fn[mut total](item: s32) {{ total += item; }});
    }} else {{
        digit_print(triple(1));
        each(fn[mut total](item: s32) {{ total -= item; }});
    }}
    if READY == false {{
        each(fn[mut total](item: s32) {{ total -= item; }});
    }} else {{
        each(fn[mut total](item: s32) {{ total += double(item); }});
    }}
    digit_print(total - 1);
}};
"
    );
    assert_eq!(printed("calls_dead_side", &source), "9");
}

/// What a literal captures may be a function itself, of the callers' types, and other each time a loop reaches it.
#[test]
fn captures_are_taken_anew_where_the_literal_stands() {
    let source = format!(
        "{VALUE_FUNCTIONS}
const each := fn(visit: fn(item: s32)) {{
    visit(1);
    visit(2);
}};

const each_known := fn($visit: fn(item: s32)) {{
    visit(1);
    visit(2);
}};

const forwarded := fn($visit: fn(item: s32)) {{
    each_known(fn[visit](item: s32) {{ visit(item + 1); }});
    each(fn[visit](item: s32) {{ visit(item + 2); }});
    let kept := visit;
    kept(5);
}};

const held := fn(value: $T) -> T {{
    let mut last := value;
    each_known(fn[value, mut last](item: s32) {{ last = value; }});
    return last;
}};

const computed := fn($first: fn(a: s32, b: u8) -> s32, second: fn(n: s32) -> s32) -> s32 {{
    return first(1, 2) + second(2);
}};

const main := fn() {{
    forwarded(digit_print);
    let mut total: s32 = 0;
    forwarded(fn[mut total](item: s32) {{ total += 1; }});
    digit_print(total);
    digit_print(held(7));
    if held(true) {{ digit_print(8); }}
    let mut count: s32 = 0;
    let mut seen: s32 = 0;
    while count < 3 {{
        digit_print(computed(
            fn[mut seen](a: s32, b: u8) -> s32 {{ seen += a; return seen; }},
            fn[count](n: s32) -> s32 {{ return n * count; }}
        ));
        count += 1;
    }}
    let chosen: fn(item: s32) = digit_print;
    each(fn[chosen](item: s32) {{ chosen(item + item); }});
}};
"
    );
    assert_eq!(printed("calls_captures_anew", &source), "2334557814724");
}

/// A function wraps into the optional its place wants, R-120, and a `?` in a literal returns from the literal, R-236.
#[test]
fn a_function_value_wraps_and_a_literal_returns_early() {
    let source = "const one := fn(value: s32) -> s32 { return value; };
const ONE: ?fn(value: s32) -> s32 = one;

const optional := fn(step: ?fn(value: s32) -> s32) -> s32 {
    switch step {
        case .some(chosen): { return chosen(1); };
        case .none: { return 0; };
    }
};

const known := fn($step: fn(value: s32) -> ?s32) -> ?s32 {
    let value := step(2)?;
    return value + 1;
};

const through := fn(step: fn(value: s32) -> ?s32) -> ?s32 {
    let value := step(2)?;
    return value;
};

const shown := fn(value: ?s32) {
    switch value {
        case .some(held): { digit_print(held); };
        case .none: { digit_print(9); };
    }
};

const main := fn() {
    let added: s32 = 3;
    let some: ?s32 = 4;
    let none: ?s32 = .none;
    digit_print(optional(one));
    digit_print(optional(ONE));
    digit_print(optional(fn[added](value: s32) -> s32 { return added + value; }));
    shown(known(fn[some](value: s32) -> ?s32 { return some? + value; }));
    shown(known(fn[none](value: s32) -> ?s32 { return none? + value; }));
    shown(through(fn[some](value: s32) -> ?s32 { return some? + value; }));
    shown(through(fn[none](value: s32) -> ?s32 { return none? + value; }));
};
";
    assert_eq!(printed("calls_wrapped", source), "1147969");
}
