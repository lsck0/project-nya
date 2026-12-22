//! `crates/backend/src/lower.rs`: checked bodies to nya IR, held by the programs it lowers, run as built executables:
//! function constants as values and `return`, evaluation order, `meta.element`, places and the pointer read, labelled
//! blocks and their values, and each operator's check lowered to a trap of its own kind and site.

use crate::lines::line_of;
use crate::{ProgramRun, program_run, source_run};

/// The status a trap ends the process with, which no `exit_code` uses, R-121.
const EXIT_TRAP: u8 = 101;

/// Prints a digit and a newline through C's `putchar`, the one output the programs below need.
const DIGIT_PRINT: &str = "@c_import const putchar: fn(character: s32) -> s32;

const digit_print := fn(value: s32) {
    let printed := putchar(48 + value);
};
";

/// `source` with the scope line `scope main;` and `DIGIT_PRINT` before it.
fn printing(source: &str) -> Vec<u8> {
    format!("scope main;\n\n{DIGIT_PRINT}\n{source}").into_bytes()
}

/// Asserts `run` exited 0 through `nya run` and printed exactly `stdout` and nothing on standard error.
fn assert_prints(run: &ProgramRun, stdout: &str) {
    assert_eq!(run.stderr, "", "nothing on standard error");
    assert_eq!((run.code, run.summary_exit_code), (0, Some(0)), "the program exits 0");
    assert_eq!(run.stdout, stdout);
}

/// Asserts `run` trapped: exit status 101 through `nya run`, nothing on standard output, and standard error opening
/// with `trap: <kind> at <path>:<line>:<column>`, the path the program was run by, the line of `source` holding
/// `needle` and the byte column, from 1, of the first `operator` on that line, the operator whose check failed.
fn assert_traps(run: &ProgramRun, source: &[u8], kind: &str, needle: &str, operator: &str) {
    assert_eq!((run.code, run.summary_exit_code), (EXIT_TRAP, Some(u64::from(EXIT_TRAP))), "{}", run.stderr);
    assert_eq!(run.stdout, "", "no value continues past the trap");
    let line = line_of(source, needle);
    let text = std::str::from_utf8(source).expect("a test program is UTF-8");
    let held = text.lines().nth(usize::try_from(line - 1).expect("a line fits")).expect("the needle's line exists");
    let column = held.find(operator).expect("the operator stands on the needle's line") + 1;
    let first = run.stderr.lines().next().unwrap_or_default();
    assert_eq!(first, format!("trap: {kind} at {}:{line}:{column}", run.path), "{}", run.stderr);
}

#[test]
fn r050_function_constants_return_only_through_return() {
    let source = "scope main;

const parity := fn(value: u64) -> u64 {
    return switch (value % 2) == 0 {
        case true { 0 }
        case false { 1 }
    };
};

const apply := fn(function: fn(input: u64) -> u64, value: u64) -> u64 {
    return function(value);
};

const main := fn() {
    const double := fn(input: u64) -> u64 {
        return input * 2;
    };
    decimal_put(double(21));
    byte_put(32);
    decimal_put(parity(7));
    byte_put(32);
    decimal_put(parity(8));
    byte_put(32);
    let chosen := double;
    decimal_put(chosen(4));
    byte_put(32);
    decimal_put(apply(double, 5));
    byte_put(32);
    decimal_put(apply(parity, 9));
    byte_put(10);
};
";
    let (code, output) = program_run("r050_function_constants", source);
    assert_eq!(code, 0, "the program builds and runs: {output:?}");
    assert_eq!(
        output, "42 1 0 8 10 1\n",
        "a body-local function, return switch, a function held by a local and one passed as a parameter give their values"
    );
}

#[test]
fn r326_evaluation_order_golden() {
    let source = "scope main;

const Cell := struct {
    value: u64;
};

const Point := struct {
    x: u64;
    y: u64;
};

@c_import const calloc: fn(count: u64, size: u64) -> *mut Cell;

const mark := fn(order: u64) -> u64 {
    decimal_put(order);
    byte_put(32);
    return order;
};

const pair := fn(first: u64, second: u64) -> u64 {
    return first + second;
};

const cell_at := fn(cell: *mut Cell, order: u64) -> *mut Cell {
    let marked := mark(order);
    return cell;
};

const order_double := fn(input: u64) -> u64 {
    return input * 2;
};

const order_triple := fn(input: u64) -> u64 {
    return input * 3;
};

const function_pick := fn(order: u64) -> fn(input: u64) -> u64 {
    return switch order == 12 {
        case true { order_double }
        case false { order_triple }
    };
};

const main := fn() {
    let sum := pair(mark(1), mark(2));
    let total := mark(3) + mark(4);
    let cell := calloc(1, 8);
    cell_at(cell, 5).value = mark(6);
    let point: Point = .{ y = mark(7), x = mark(8) };
    let nested := pair(mark(9), pair(mark(10), mark(11)));
    let picked := function_pick(mark(12))(mark(13));
    byte_put(10);
    decimal_put(sum);
    byte_put(32);
    decimal_put(total);
    byte_put(32);
    decimal_put(cell.value);
    byte_put(32);
    decimal_put(point.x);
    byte_put(32);
    decimal_put(point.y);
    byte_put(32);
    decimal_put(nested);
    byte_put(32);
    decimal_put(picked);
    byte_put(10);
};
";
    let (code, output) = program_run("r326_evaluation_order", source);
    assert_eq!(code, 0, "the program builds and runs: {output:?}");
    assert_eq!(
        output, "1 2 3 4 5 6 7 8 9 10 11 12 13 \n3 7 6 8 7 30 26\n",
        "a callee before its arguments, arguments, operands, a place before its value and literal fields evaluate left \
         to right as written"
    );
}

#[test]
fn r247_meta_element_steps_whole_elements() {
    let source = "scope main;

const meta := scope \"std/meta\";

const Reading := struct {
    sensor: u32;
    value: u64;
};

@c_import const calloc: fn(count: u64, size: u64) -> *mut Reading;

const total := fn(readings: *Reading, count: u64) -> u64 {
    let mut sum: u64 = 0;
    let mut index: u64 = 0;
    loop limit iterations count {
        switch index == count {
            case true { break; }
            case false {}
        }
        sum = sum + meta.element(readings, index).value;
        index = index + 1;
    }
    return sum;
};

const main := fn() {
    let readings := calloc(4, 16);
    meta.element(readings, 0).value = 5;
    meta.element(readings, 1).value = 7;
    meta.element(readings, 2).sensor = 9;
    meta.element(readings, 2).value = 11;
    meta.element(readings, 3).value = 13;
    decimal_put(total(readings, 4));
    byte_put(32);
    decimal_put(u64.(meta.element(readings, 2).sensor));
    byte_put(32);
    decimal_put(meta.element(readings, 1).value);
    byte_put(10);
};
";
    let (code, output) = program_run("r247_meta_element", source);
    assert_eq!(code, 0, "the program builds and runs: {output:?}");
    assert_eq!(output, "36 9 7\n", "meta.element reads and writes each element apart");
}

#[test]
fn r113_writes_through_pointers_reach_locals_and_fields() {
    let source = printing(
        "const LIMIT: s32 = 3;

const Point := struct {
    x: s32;
    y: s32;
};

const bump := fn(counter: *mut s32) {
    *counter = *counter + 1;
};

const shifted := fn(point: *mut Point) {
    point.x = point.x + 2;
};

const main := fn() {
    let mut count: s32 = 4;
    bump(&mut count);
    bump(&mut count);
    digit_print(count);
    let mut point: Point = .{ x = 1, y = 2 };
    let y := &mut point.y;
    *y = 7;
    digit_print(point.y);
    shifted(&mut point);
    let view := &point;
    digit_print(view.x);
    let whole: Point = *view;
    digit_print(whole.y);
    let target := &mut point;
    *target = .{ x = 5, y = 1 };
    digit_print(point.x);
    let limit: *s32 = &LIMIT;
    digit_print(*limit);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r113_writes_through_pointers_reach_locals_and_fields", &source);
    assert_prints(&run, "673753\n");
}

#[test]
fn r283_pointer_read_copies_the_pointee() {
    let source = printing(
        "const doubled := fn(value: s32) -> s32 {
    return value + value;
};

const pointee := fn(pointer: *s32) -> s32 {
    return pointer;
};

const main := fn() {
    let mut count: s32 = 3;
    let pointer := &count;
    let held: s32 = pointer;
    count = 4;
    digit_print(held);
    digit_print(pointer);
    digit_print(doubled(pointer));
    digit_print(pointee(&count));
    let ended := putchar(10);
};
",
    );
    let run = source_run("r283_pointer_read_copies_the_pointee", &source);
    assert_prints(&run, "3484\n");
}

#[test]
fn r284_labelled_block_yields_its_break_or_last_value() {
    let source = printing(
        "const search := fn(target: s32) -> s32 {
    let found := block:scan {
        let mut index: s32 = 0;
        loop limit iterations 10 {
            switch index == target {
                case true { break scan index; }
                case false {}
            }
            switch index == 6 {
                case true { break; }
                case false {}
            }
            index = index + 1;
        }
        9
    };
    return found;
};

const main := fn() {
    digit_print(search(4));
    digit_print(search(8));
    let mut count: s32 = 1;
    block:skip {
        count = 2;
        {
            switch count == 2 {
                case true { break skip; }
                case false {}
            }
        }
        count = 5;
    }
    digit_print(count);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r284_labelled_block_yields_its_break_or_last_value", &source);
    assert_prints(&run, "492\n");
}

/// A program whose `main` calls `function`, declared with two parameters of type `type_name`, with `arguments`, then
/// writes a line that a trap must keep from printing.
fn trapping(function: &str, body: &str, type_name: &str, arguments: &str) -> Vec<u8> {
    format!(
        "scope main;

@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;

const {function} := fn(left: {type_name}, right: {type_name}) -> {type_name} {{
{body}
}};

const main := fn() {{
    let result := {function}({arguments});
    let written := write(1, \"after\\n\", 6);
}};
"
    )
    .into_bytes()
}

#[test]
fn r121_overflow_traps_with_kind_and_site_and_exits_101() {
    let cases = [
        ("add", "    return left + right;", "+", "u8", "200, 100"),
        ("add", "    return left + right;", "+", "s32", "2147483647, 1"),
        ("subtract", "    return left - right;", "-", "u32", "3, 5"),
        ("multiply", "    return left * right;", "*", "u16", "300, 300"),
    ];
    for (function, body, operator, type_name, arguments) in cases {
        let source = trapping(function, body, type_name, arguments);
        let name = format!("r121_overflow_{function}_{type_name}");
        assert_traps(&source_run(&name, &source), &source, "overflow", body.trim(), operator);
    }
}

#[test]
fn r121_each_check_site_traps_at_its_own_line() {
    let body = "    let partial := left + right;\n    return partial + right;";
    let first = trapping("add_twice", body, "u8", "250, 10");
    assert_traps(&source_run("r121_site_first", &first), &first, "overflow", "let partial := left + right;", "+");
    let second = trapping("add_twice", body, "u8", "100, 100");
    assert_traps(&source_run("r121_site_second", &second), &second, "overflow", "return partial + right;", "+");
}

#[test]
fn r121_division_and_shift_trap_with_their_kinds() {
    let cases = [
        ("divide", "    return left / right;", "/", "7, 0", "division"),
        ("remainder", "    return left % right;", "%", "7, 0", "division"),
        ("shift", "    return left << right;", "<<", "1, 32", "shift"),
    ];
    for (function, body, operator, arguments, kind) in cases {
        let source = trapping(function, body, "u32", arguments);
        let name = format!("r121_{kind}_{function}");
        assert_traps(&source_run(&name, &source), &source, kind, body.trim(), operator);
    }
}
