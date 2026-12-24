//! Calls: a result, an aggregate's bytes included, reaches its caller.

use backend::ir::module_verify;
use harness::sim::{Random, SeededTest, seeded_run};

use super::{
    HELLO_OUTPUT, assert_traps, database_with, exiting, module_run, printing, program_module, root_function, source_run,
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
    switch value < 10 { case true {} case false { decimal_put(value / 10); } }
    code_put((value % 10) + 48);
};

const line_put := fn(value: s64) {
    switch value < 0 { case true { code_put(45); } case false {} }
    decimal_put(magnitude(value));
    code_put(10);
};

const factorial := fn(n: s64) -> s64 {
    return switch n < 2 { case true { 1 } case false { n * factorial(n - 1) } };
};

const fibonacci := fn(n: s64) -> s64 {
    return switch n < 2 { case true { n } case false { fibonacci(n - 1) + fibonacci(n - 2) } };
};

const is_even := fn(n: u64) -> b8 {
    return switch n == 0 { case true { true } case false { is_odd(n - 1) } };
};

const is_odd := fn(n: u64) -> b8 {
    return switch n == 0 { case true { false } case false { is_even(n - 1) } };
};

const add := fn(left: Vector, right: Vector) -> Vector {
    return .{ x = left.x + right.x, y = left.y + right.y, z = left.z + right.z };
};

const times := fn(vector: Vector, count: u64) -> Vector {
    return switch count == 0 {
        case true { Vector.{ x = 0, y = 0, z = 0 } }
        case false { add(vector, times(vector, count - 1)) }
    };
};

const moved := fn(named: Named, by: Vector) -> Named {
    return .{ name = named.name, at = add(named.at, by), tag = named.tag + 1 };
};

const main := fn() {
    line_put(factorial(20));
    line_put(fibonacci(20));
    line_put(switch is_even(1001) { case true { 1 } case false { 0 } });
    let zero: s64 = 0;
    let start: Named = .{ name = "origin", at = .{ x = 1, y = 2, z = zero - 3 }, tag = 7 };
    let end := moved(moved(start, .{ x = 10, y = 20, z = 30 }), times(start.at, 5));
    line_put(end.at.x);
    line_put(end.at.y);
    line_put(end.at.z);
    line_put(start.at.x);
    line_put(s64.(end.tag));
    line_put(switch strlen("counted by c") == 12 { case true { 12 } case false { 0 } });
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
