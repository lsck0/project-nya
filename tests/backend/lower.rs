//! `crates/backend/src/lower.rs`: checked bodies to nya IR, held by the programs it lowers, run as built executables:
//! function constants as values and `return`, evaluation order, `meta.element`, places and the pointer read, labelled
//! blocks and their values, and each operator's check lowered to a trap of its own kind and site; arrays and slices of
//! `language/core`, indexing and slicing as places, the bounds trap of `std`'s index operators and
//! `meta.storage_literal`, a few of their clauses running from the later phase that makes them reachable, each saying
//! which.
//!
//! What lowered programs do at run time over memory: the null address as `.none`, R-254, R-266; pointer order across
//! provenances, R-327; arena fills, R-328; the `tag` check on a value crossing in from C or read from an unwritten
//! `push_uninitialized` slot, R-329. Each program builds and runs through `nya run` on the real platform. The LLVM
//! modules the backend hands to LLVM's pass manager, before any pass runs, read through `nya build -compiler_dump
//! llvm`, carry no attribute or metadata whose violation is off R-325's closed list, intrinsic declarations skipped.
//!
//! `crates/backend/src/lower.rs`: checked bodies to nya IR, each `defer` expanded into cleanup edges, R-056, and
//! `tail` and a self call as a `return` operand lowered to frames that replace their callers', R-390; every program
//! built through `cli::run` and run as an executable.
//!
//! `crates/backend/src/lower.rs`: numeric programs built by `nya run` in each build mode give the values and traps of
//! R-032, R-042, R-045 and R-199, compile time constants equal to the run time values, each vector trap naming its
//! first failing lane, and a `wasm64-web` build uses no relaxed SIMD.
//!
//! Function values at run time come from naming a function: `std/registry`'s entries in a constant slice, an
//! overloaded name resolved from the entry's type, a call through an entry taking every argument, and none made by a
//! conversion or a zero, R-263.
//!
//! P5's instances and symbols the lowering emits and the clause, predicate and bound checks it places.
//!
//! Over checked programs, hello and the checkout's `std/` lower to modules the verifier accepts, and their one module
//! links and prints hello; a function's hash is its IR's, so moving its file's lines keeps it and changing its body
//! does not; an integer program lowers to the exit code it computes, and a `String` result reaches its caller.

mod calls;
mod characters;
mod constants;
mod control;
mod control_forms;
mod defer;
mod enums;
mod indexing;
mod matching;
mod number_operators;
mod operands;
mod places;
mod program;
mod scalars;
mod scope_parameters;
pub mod shader;
mod test_root;
mod twins;
mod values;
mod vectors;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use backend::ir::opcode::Opcode;
use backend::ir::{IrFunction, module_verify};
use backend::lower::{function_hash, module_lower};
use frontend::database::{Database, SourceText};
use frontend::loader::{Layout, Library};
use fuzz::checkout::std_reached;
use harness::sim::{Platform, ProcessCommand, ProcessOutput, Random, Seed, SeededTest, SimulatedConsole, seeded_run};
use harness::target::Target;
use serde_json::Value;

use crate::lines::line_of;
use crate::{
    BUILD_DIRECTORY, HELLO_OUTPUT, PROGRAM_DIRECTORY, ProgramRun, arguments, console_events, executable_run,
    module_run, platform_real_captured, program_build, program_run, program_source, project_run, source_run,
    source_run_with, source_write,
};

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
fn r050_named_functions_at_file_scope_and_in_a_body_return_only_through_return() {
    let source = "scope main;

const parity := fn(value: u64) -> u64 {
    return switch (value % 2) == 0 {
        case true: { 0 };
        case false: { 1 };
    };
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
    byte_put(10);
};
";
    let (code, output) = program_run("r050_named_functions", source);
    assert_eq!(code, 0, "the program builds and runs: {output:?}");
    assert_eq!(
        output, "42 1 0\n",
        "a function named in a body and one whose `return` takes a `switch` give their values"
    );
}

#[test]
fn r326_core_evaluation_order_golden() {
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

const main := fn() {
    let sum := pair(mark(1), mark(2));
    let total := mark(3) + mark(4);
    let cell := calloc(1, 8);
    cell_at(cell, 5).value = mark(6);
    let point: Point = .{ y = mark(7), x = mark(8) };
    let nested := pair(mark(9), pair(mark(10), mark(11)));
    let height := Point.{ y = mark(12), x = mark(13) }.y;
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
    decimal_put(height);
    byte_put(10);
};
";
    let (code, output) = program_run("r326_core_evaluation_order", source);
    assert_eq!(code, 0, "the program builds and runs: {output:?}");
    assert_eq!(
        output, "1 2 3 4 5 6 7 8 9 10 11 12 13 \n3 7 6 8 7 30 12\n",
        "arguments, operands, a place before its value and a literal's fields, its type expected or written, evaluate left to right as \
         written"
    );
}

#[test]
fn r050_function_constants_return_only_through_return() {
    let source = "scope main;

const parity := fn(value: u64) -> u64 {
    return switch (value % 2) == 0 {
        case true: { 0 };
        case false: { 1 };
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
        case true: { order_double };
        case false: { order_triple };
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
            case true: { break; };
            case false: {};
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
    let bound: *s32 = &LIMIT;
    digit_print(*bound);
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
                case true: { break scan index; };
                case false: {};
            }
            switch index == 6 {
                case true: { break; };
                case false: {};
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
                case true: { break skip; };
                case false: {};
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

#[test]
fn r284_break_and_continue_of_a_labelled_loop_act_on_the_loop_they_name() {
    let source = printing(
        "const main := fn() {
    let mut total: s32 = 0;
    let mut row: s32 = 0;
    loop:outer limit iterations 3 {
        row = row + 1;
        switch row == 4 {
            case true: { break; };
            case false: {};
        }
        let mut cell: s32 = 0;
        loop limit iterations 10 {
            cell = cell + 1;
            switch cell == 2 {
                case true: { continue outer; };
                case false: {};
            }
            switch cell == 5 {
                case true: { break; };
                case false: {};
            }
            total = total + row;
        }
        total = 0;
    }
    digit_print(total);
    digit_print(row);
    let mut count: s32 = 0;
    loop:outer limit iterations 1 {
        loop limit iterations 10 {
            count = count + 1;
            switch count == 7 {
                case true: { break outer; };
                case false: {};
            }
        }
    }
    digit_print(count);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r284_break_and_continue_of_a_labelled_loop_act_on_the_loop_they_name", &source);
    assert_prints(&run, "647\n");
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
fn r121_division_traps_with_its_kind() {
    let cases = [("divide", "    return left / right;", "/"), ("remainder", "    return left % right;", "%")];
    for (function, body, operator) in cases {
        let source = trapping(function, body, "u32", "7, 0");
        let name = format!("r121_division_{function}");
        assert_traps(&source_run(&name, &source), &source, "division", body.trim(), operator);
    }
}

/// What one `nya run <mode>` gave: its exit code and the program's standard output and standard error.
struct ModeRun {
    code: u8,
    stdout: String,
    stderr: String,
}

/// Writes `source` as `BUILD_DIRECTORY/lower/<name>/main.nl` and runs it with `nya run <mode> -format json`; the
/// program's `out/`, `profile`'s traces and the crash reports of its trap among them, sits beside it under `target/`,
/// as hello's does beside `examples/hello/main.nl`.
fn mode_run(name: &str, source: &str, mode: &str) -> ModeRun {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path = format!("{BUILD_DIRECTORY}/lower/{name}/main.nl");
    platform.files.write(Path::new(&path), source.as_bytes()).expect("the program writes");
    let arguments = ["run", path.as_str(), mode, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let events: Vec<serde_json::Value> = String::from_utf8(console.output())
        .expect("json lines are UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON event"))
        .collect();
    let stream = |name: &str| -> String {
        let outputs = events.iter().filter(|event| event["event"] == "output" && event["stream"] == name);
        outputs.map(|event| event["text"].as_str().unwrap_or_default()).collect()
    };
    let summary = events.last().expect("a summary closes the output");
    assert_eq!(summary["event"], "summary", "{name} in {mode}: {events:?}");
    let exit_code = summary["exit_code"].as_u64().expect("the summary carries the exit code");
    assert_eq!(u64::from(code), exit_code, "{name} in {mode}: nya run exits with the program's code");
    ModeRun { code, stdout: stream("stdout"), stderr: stream("stderr") }
}

/// Writes `source` to `BUILD_DIRECTORY/lower/<name>/main.nl` and builds it with `nya build <mode>
/// -compiler_dump llvm -format json`: the exit code and the `text` of each `llvm` dump event, one per LLVM module.
fn llvm_texts(name: &str, source: &str, mode: &str) -> (u8, Vec<String>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path = format!("{BUILD_DIRECTORY}/lower/{name}/main.nl");
    platform.files.write(Path::new(&path), source.as_bytes()).expect("the program writes");
    let arguments = ["build", path.as_str(), mode, "-compiler_dump", "llvm", "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    let texts = output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "dump" && event["stage"] == "llvm")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    (code, texts)
}

/// The lines of the body of the function whose `define` line names `function`, across `texts`.
fn function_body<'text>(texts: &'text [String], function: &str) -> Vec<&'text str> {
    let mut body = Vec::new();
    for text in texts {
        let mut inside = false;
        for line in text.lines() {
            if line.starts_with("define ") && line.contains(function) {
                inside = true;
            } else if inside && line.starts_with('}') {
                inside = false;
            } else if inside {
                body.push(line);
            }
        }
    }
    body
}

/// The 1-based line and column of the first `needle` in `source`.
fn site_of(source: &str, needle: &str) -> (usize, usize) {
    source
        .lines()
        .enumerate()
        .find_map(|(index, line)| line.find(needle).map(|column| (index + 1, column + 1)))
        .expect("the needle is in the source")
}

const NULL_FROM_C: &str = "\
scope main;

const io := scope \"std/io\";

@c_import(.{ library = \"c\" })
const strchr: fn(text: *u8, character: s32) -> ?*u8;

const found_print := fn(found: ?*u8) {
    switch found {
        case .some(character): {
            if *character == 98 {
                io.println(\"b\");
            }
        };
        case .none: { io.println(\"none\"); };
    }
};

const main := fn() {
    found_print(strchr(\"abc\", 98));
    found_print(strchr(\"abc\", 122));
};
";

#[test]
fn r254_null_from_c_reads_as_none() {
    for mode in ["debug", "release"] {
        let run = mode_run("null_from_c", NULL_FROM_C, mode);
        assert_eq!((run.code, run.stdout.as_str()), (0, "b\nnone\n"), "C's null is `.none` in {mode}: {}", run.stderr);
    }
}

const NULL_FUNCTION_FROM_C: &str = "\
scope main;

const io := scope \"std/io\";

@c_import(.{ library = \"c\" })
const dlsym: fn(handle: ?*u8, name: *u8) -> ?c_fn(value: s32) -> s32;

const found_print := fn(found: ?c_fn(value: s32) -> s32) {
    switch found {
        case .some(_): { io.println(\"some\"); };
        case .none: { io.println(\"none\"); };
    }
};

const main := fn() {
    found_print(dlsym(.none, \"abs\"));
    found_print(dlsym(.none, \"nya_no_such_symbol\"));
};
";

#[test]
fn r254_null_c_function_from_c_reads_as_none() {
    for mode in ["debug", "release"] {
        let run = mode_run("null_function_from_c", NULL_FUNCTION_FROM_C, mode);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "some\nnone\n"),
            "a null C function pointer is `.none` of ?c_fn(...) in {mode}: {}",
            run.stderr
        );
    }
}

const ZERO_POINTER: &str = "\
scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const Walk := struct {
    pending: (?*u32)[4] = .{};
    count: u64 = 0;
};

const COMPILED: ?*u32 = meta.zero(?*u32);
const COMPILED_WALK: Walk = meta.zero(Walk);

const none_print := fn(target: ?*u32) {
    switch target {
        case .some(_): { io.println(\"some\"); };
        case .none: { io.println(\"none\"); };
    }
};

const main := fn() {
    none_print(COMPILED);
    none_print(meta.zero(?*u32));
    none_print(COMPILED_WALK.pending[3]);
    let walk: Walk = .{};
    none_print(walk.pending[0]);
    let zeroed := meta.zero(Walk);
    none_print(zeroed.pending[2]);
    let value: u32 = 1;
    none_print(&value);
};
";

#[test]
fn r266_zero_optional_pointer_is_none_in_both_executors() {
    for mode in ["debug", "release"] {
        let run = mode_run("zero_pointer", ZERO_POINTER, mode);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "none\nnone\nnone\nnone\nnone\nsome\n"),
            "compile time and run time zeros of ?*u32 agree in {mode}: {}",
            run.stderr
        );
    }
}

const ADDRESS_ORDER: &str = "\
scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const order_code := fn(order: Order) -> u8 {
    return switch order {
        case .less: { 1 };
        case .equal: { 2 };
        case .greater: { 3 };
    };
};

const main := fn() {
    let first: u32 = 1;
    let second: u32 = 2;
    let before := order_code(meta.address_order(&first, &second));
    let again := order_code(meta.address_order(&first, &second));
    if before == again {
        io.println(\"fixed\");
    }
    if before != 2 {
        io.println(\"ordered\");
    }
    if meta.same(&first, &second) == false {
        io.println(\"distinct\");
    }
};
";

#[test]
fn r327_address_order_across_provenances_is_fixed_for_the_run_and_never_traps() {
    for mode in ["debug", "dev", "release"] {
        let run = mode_run("address_order", ADDRESS_ORDER, mode);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "fixed\nordered\ndistinct\n"),
            "two locals order less or greater, fixed for the run, in {mode}: {}",
            run.stderr
        );
    }
}

const ARENA_FILL: &str = "\
scope main;

const io := scope \"std/io\";
const arena := scope \"std/arena\";

const Settings := struct {
    volume: u32 = 7;
    muted: b8 = true;
};

const limit_print := fn(bound: ?u32) {
    switch bound {
        case .some(_): { io.println(\"some\"); };
        case .none: { io.println(\"none\"); };
    }
};

const fill := fn(memory: *mut arena.Arena) -> Result(void, arena.OutOfMemory) {
    let settings := memory.push_slice(Settings, 2)!;
    if settings[1].volume == 7 {
        io.println(\"volume 7\");
    }
    if settings[1].muted {
        io.println(\"muted\");
    }
    let limits := memory.push_slice(?u32, 3)!;
    limit_print(limits[2]);
    let counts := memory.push_slice(u64, 4)!;
    if counts[3] == 0 {
        io.println(\"zero\");
    }
};

const main := fn() {
    switch arena.Arena.create(.{ capacity_bytes = 65536 }) {
        case .value(created): {
            let mut memory := created;
            defer memory.destroy();
            switch fill(&mut memory) {
                case .value(_): { io.println(\"filled\"); };
                case .error(_): { io.println(\"out of memory\"); };
            }
        };
        case .error(_): { io.println(\"no reservation\"); };
    }
};
";

#[test]
fn r328_arena_push_is_filled_with_the_default() {
    for mode in ["debug", "release"] {
        let run = mode_run("arena_fill", ARENA_FILL, mode);
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "volume 7\nmuted\nnone\nzero\nfilled\n"),
            "each pushed slot holds meta.default of its type in {mode}: {}",
            run.stderr
        );
    }
}

const UNINITIALIZED_PATTERN: &str = "\
scope main;

const io := scope \"std/io\";
const arena := scope \"std/arena\";

@c_import(.{ library = \"c\" })
const memcmp: fn(left: *u8, right: *u8, count: u64) -> s32;

const PATTERN: u8[4] = .{ 0xaa, 0xaa, 0xaa, 0xaa };

const compare := fn(memory: *mut arena.Arena) -> Result(void, arena.OutOfMemory) {
    let slots := memory.push_uninitialized(u8, 4)!;
    if memcmp(slots.start, &PATTERN[0], 4) == 0 {
        io.println(\"0xaa\");
    }
};

const main := fn() {
    switch arena.Arena.create(.{ capacity_bytes = 65536 }) {
        case .value(created): {
            let mut memory := created;
            defer memory.destroy();
            switch compare(&mut memory) {
                case .value(_): { io.println(\"compared\"); };
                case .error(_): { io.println(\"out of memory\"); };
            }
        };
        case .error(_): { io.println(\"no reservation\"); };
    }
};
";

#[test]
fn r328_push_uninitialized_bytes_are_0xaa_in_debug() {
    let run = mode_run("uninitialized_pattern", UNINITIALIZED_PATTERN, "debug");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "0xaa\ncompared\n"),
        "an unwritten push_uninitialized slot holds 0xaa in debug, never zero: {}",
        run.stderr
    );
}

const C_BOOL_OF_TWO: &str = "\
scope main;

const io := scope \"std/io\";

@c_import(.{ library = \"c\" })
const memset: fn(target: *mut b8, value: s32, count: u64) -> *mut b8;

const main := fn() {
    let mut ready: b8 = false;
    let filled := memset(&mut ready, 2, 1);
    if *filled {
        io.println(\"read\");
    }
};
";

#[test]
fn r329_c_bool_of_2_traps_with_tag_in_every_build() {
    let (line, column) = site_of(C_BOOL_OF_TWO, "*filled");
    let site = format!("main.nl:{line}:{column}");
    for mode in ["debug", "dev", "release"] {
        let run = mode_run("c_bool_of_two", C_BOOL_OF_TWO, mode);
        assert_eq!((run.code, run.stdout.as_str()), (EXIT_TRAP, ""), "a b8 of 2 from C traps in {mode}");
        let first = run.stderr.lines().next().unwrap_or_default();
        assert!(
            first.starts_with("trap: tag at ") && first.ends_with(&site),
            "the trap line names `tag` and the read at {site} in {mode}: {first:?}"
        );
    }
}

const ENUM_FROM_C: &str = "\
scope main;

const io := scope \"std/io\";

const Mode := enum u8 {
    idle;
    running;
};

@c_import(.{ library = \"c\" })
const memset: fn(target: *mut Mode, value: s32, count: u64) -> *mut Mode;

const main := fn() {
    let mut mode: Mode = .idle;
    let filled := memset(&mut mode, 7, 1);
    switch *filled {
        case .idle: { io.println(\"idle\"); };
        case .running: { io.println(\"running\"); };
    }
};
";

const UNION_TAG_FROM_C: &str = "\
scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const Shape := union {
    circle: u32;
    square: u32;
};

@c_import(.{ library = \"c\" })
const memset: fn(target: *mut Shape, value: s32, count: u64) -> *mut Shape;

const main := fn() {
    let mut shape: Shape = .circle(1);
    let filled := memset(&mut shape, 255, meta.size_of(Shape));
    switch *filled {
        case .circle(_): { io.println(\"circle\"); };
        case .square(_): { io.println(\"square\"); };
    }
};
";

const CHAR_FROM_C: &str = "\
scope main;

const io := scope \"std/io\";

const SURROGATE: u32 = 0xd800;

@c_import(.{ library = \"c\" })
const memcpy: fn(target: *mut char, source: *u32, count: u64) -> *mut char;

const main := fn() {
    let mut letter: char = 'a';
    let copied := memcpy(&mut letter, &SURROGATE, 4);
    if *copied == 'a' {
        io.println(\"a\");
    }
};
";

const NICHE_FROM_C: &str = "\
scope main;

const io := scope \"std/io\";

@niche(0)
const Slot := struct {
    index: u32;
};

@c_import(.{ library = \"c\" })
const memset: fn(target: *mut Slot, value: s32, count: u64) -> *mut Slot;

const main := fn() {
    let mut slot: Slot = .{ index = 3 };
    let filled := memset(&mut slot, 0, 4);
    let read := *filled;
    if read.index == 3 {
        io.println(\"3\");
    }
};
";

/// The programs reading a value C wrote outside its type's patterns, each with the read that first sees it.
const VALUES_FROM_C: &[(&str, &str, &str)] = &[
    ("c_bool_of_two", C_BOOL_OF_TWO, "*filled"),
    ("enum_from_c", ENUM_FROM_C, "*filled"),
    ("union_tag_from_c", UNION_TAG_FROM_C, "*filled"),
    ("char_from_c", CHAR_FROM_C, "*copied"),
    ("niche_from_c", NICHE_FROM_C, "*filled"),
];

#[test]
fn r329_closed_enum_union_tag_char_and_niche_from_c_trap_with_tag_in_every_build() {
    for (name, source, read) in &VALUES_FROM_C[1..] {
        let (line, column) = site_of(source, read);
        let site = format!("main.nl:{line}:{column}");
        for mode in ["debug", "dev", "release"] {
            let run = mode_run(name, source, mode);
            assert_eq!((run.code, run.stdout.as_str()), (EXIT_TRAP, ""), "{name} traps in {mode}");
            let first = run.stderr.lines().next().unwrap_or_default();
            assert!(
                first.starts_with("trap: tag at ") && first.ends_with(&site),
                "{name}'s trap line names `tag` and the read at {site} in {mode}: {first:?}"
            );
        }
    }
}

/// The lines of `texts` the scans of R-325 and R-348 read: every line but the intrinsic declarations, `declare` lines
/// naming `@llvm.`, which carry their attributes by LLVM's contract.
fn scanned_lines(texts: &[String]) -> impl Iterator<Item = &str> {
    texts.iter().flat_map(|text| text.lines()).filter(|line| !(line.starts_with("declare ") && line.contains("@llvm.")))
}

/// Every scanned line of `texts`, `declare` lines of C imports included, that puts range metadata or a `range`
/// attribute on a value.
fn range_lines(texts: &[String]) -> Vec<String> {
    scanned_lines(texts).filter(|line| line.contains("!range") || line.contains(" range(")).map(str::to_owned).collect()
}

const UNWRITTEN_B8: &str = "\
scope main;

const io := scope \"std/io\";
const arena := scope \"std/arena\";

const flag_read := fn(memory: *mut arena.Arena) -> Result(void, arena.OutOfMemory) {
    let flags := memory.push_uninitialized(b8, 1)!;
    if flags[0] {
        io.println(\"set\");
    }
};

const main := fn() {
    switch arena.Arena.create(.{ capacity_bytes = 65536 }) {
        case .value(created): {
            let mut memory := created;
            defer memory.destroy();
            switch flag_read(&mut memory) {
                case .value(_): { io.println(\"read\"); };
                case .error(_): { io.println(\"out of memory\"); };
            }
        };
        case .error(_): { io.println(\"no reservation\"); };
    }
};
";

#[test]
fn r329_unwritten_push_uninitialized_b8_traps_with_tag_at_its_first_read_in_debug() {
    let (line, column) = site_of(UNWRITTEN_B8, "flags[0]");
    let site = format!("main.nl:{line}:{column}");
    let run = mode_run("unwritten_b8", UNWRITTEN_B8, "debug");
    assert_eq!((run.code, run.stdout.as_str()), (EXIT_TRAP, ""), "a b8 slot of 0xaa traps at its first read");
    let first = run.stderr.lines().next().unwrap_or_default();
    assert!(
        first.starts_with("trap: tag at ") && first.ends_with(&site),
        "the trap line names `tag` and the read at {site}: {first:?}"
    );
}

#[test]
fn r329_loads_of_values_from_c_carry_no_range_metadata() {
    for (name, source, _) in VALUES_FROM_C {
        for mode in ["debug", "dev", "release"] {
            let (code, texts) = llvm_texts(name, source, mode);
            assert_eq!(code, 0, "{name} builds in {mode}");
            assert!(!texts.is_empty(), "{name} dumps its LLVM modules in {mode}");
            assert_eq!(range_lines(&texts), Vec::<String>::new(), "no range on a value from C in {name}, {mode}");
        }
    }
}

const ELEMENT_STEP: &str = "\
scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const element_step := fn(first: *u32, index: u64) -> u32 {
    return *meta.element(first, index);
};

const main := fn() {
    let items: u32[4] = .{ 1, 2, 3, 4 };
    if element_step(&items[0], 3) == 4 {
        io.println(\"4\");
    }
};
";

const C_POINTER_LOAD: &str = "\
scope main;

const io := scope \"std/io\";

@c_import(.{ library = \"c\" })
const calloc: fn(count: u64, size: u64) -> ?*mut *u8;

@c_import(.{ library = \"c\" })
const memcpy: fn(target: *mut *u8, source: **u8, count: u64) -> *mut *u8;

@c_import(.{ library = \"c\" })
const free: fn(memory: *mut *u8);

const NAME: u8[2] = .{ 110, 0 };

const c_pointer_read := fn(slot: *mut *u8) -> u8 {
    let name := *slot;
    return *name;
};

const main := fn() {
    switch calloc(1, 8) {
        case .some(slot): {
            let first: *u8 = &NAME[0];
            let copied := memcpy(slot, &first, 8);
            if c_pointer_read(copied) == 110 {
                io.println(\"n\");
            }
            free(slot);
        };
        case .none: { io.println(\"none\"); };
    }
};
";

/// The attributes and metadata R-325 names as adding undefinedness off its closed list, looked for on every scanned
/// line of the modules before any pass runs, `define`, `declare` of a C import, call and load alike: `noundef` as an attribute or as `!noundef` metadata, and `range` as
/// an attribute or as `!range` metadata. `inbounds` on `meta.element` and `!nonnull` on loads from C memory are looked
/// for in the functions that make them.
const OFF_THE_LIST: &[&str] = &["noundef", " range(", "!range"];

#[test]
fn r325_emitted_modules_carry_no_attribute_off_the_closed_list() {
    let mut corpus: Vec<(&str, &str)> = VALUES_FROM_C.iter().map(|(name, source, _)| (*name, *source)).collect();
    corpus.extend([
        ("null_from_c", NULL_FROM_C),
        ("null_function_from_c", NULL_FUNCTION_FROM_C),
        ("zero_pointer", ZERO_POINTER),
        ("address_order", ADDRESS_ORDER),
        ("element_step", ELEMENT_STEP),
        ("c_pointer_load", C_POINTER_LOAD),
    ]);
    let mut violations = Vec::new();
    for (name, source) in &corpus {
        for mode in ["debug", "dev", "release"] {
            let (code, texts) = llvm_texts(name, source, mode);
            assert_eq!(code, 0, "{name} builds in {mode}");
            assert!(!texts.is_empty(), "{name} dumps its LLVM modules in {mode}");
            for line in scanned_lines(&texts) {
                if OFF_THE_LIST.iter().any(|attribute| line.contains(attribute)) {
                    violations.push(format!("{name} {mode}: {line}"));
                }
            }
            if *name == "element_step" {
                for line in function_body(&texts, "element_step") {
                    if line.contains("getelementptr inbounds") {
                        violations.push(format!("{name} {mode}: inbounds on meta.element: {line}"));
                    }
                }
            }
            if *name == "c_pointer_load" {
                let body = function_body(&texts, "c_pointer_read");
                assert!(body.iter().any(|line| line.contains(" = load ")), "c_pointer_read loads in {mode}");
                for line in body {
                    if line.contains(" = load ") && line.contains("!nonnull") {
                        violations.push(format!("{name} {mode}: !nonnull on a load from C memory: {line}"));
                    }
                }
            }
        }
    }
    assert_eq!(violations, Vec::<String>::new(), "only nonnull on *T, alignment and R-087's alias scopes are emitted");
}

/// The stack the tail call programs run on, R-390.
const STACK_KIB: u32 = 64;

/// R-056's ordering cases, each run at run time and at compile time, the interpreter expanding the same cleanup edges.
const DEFERS_SOURCE: &[u8] = b"scope defers;

const io := scope \"std/io\";

const record := fn(digits: *mut u64, digit: u64) {
    *digits = *digits * 10 + digit;
};

const report := fn(passed: b8, name: String) {
    if passed {
        io.println(name);
    } else {
        io.println(\"wrong\");
    }
};

const ordered := fn() -> u64 {
    let mut digits: u64 = 0;
    {
        defer record(&mut digits, 1);
        defer record(&mut digits, 2);
        record(&mut digits, 3);
    }
    return digits;
};

const evaluated_late := fn() -> u64 {
    let mut digits: u64 = 0;
    {
        let mut digit: u64 = 1;
        defer record(&mut digits, digit);
        digit = 7;
    }
    return digits;
};

const early_into := fn(digits: *mut u64, leave: b8) {
    defer record(digits, 9);
    if leave {
        return;
    }
    record(digits, 5);
};

const early := fn() -> u64 {
    let mut digits: u64 = 0;
    early_into(&mut digits, true);
    early_into(&mut digits, false);
    return digits;
};

const returned := fn() -> u64 {
    let mut value: u64 = 1;
    defer value = 2;
    return value;
};

const looped := fn() -> u64 {
    let mut digits: u64 = 0;
    let count: u64 = 5;
    for index in 0..count {
        defer record(&mut digits, 1);
        if index == 1 {
            continue;
        }
        if index == 3 {
            break;
        }
        record(&mut digits, 2);
    }
    return digits;
};

const nested := fn() -> u64 {
    let mut digits: u64 = 0;
    {
        defer record(&mut digits, 1);
        {
            defer record(&mut digits, 2);
            record(&mut digits, 3);
        }
        record(&mut digits, 4);
    }
    return digits;
};

const ORDERED := ordered();
const EVALUATED_LATE := evaluated_late();
const EARLY := early();
const RETURNED := returned();
const LOOPED := looped();
const NESTED := nested();

const main := fn() {
    report(ordered() == 321 and ORDERED == 321, \"last in, first out\");
    report(evaluated_late() == 7 and EVALUATED_LATE == 7, \"evaluated at the exit\");
    report(early() == 959 and EARLY == 959, \"every path\");
    report(returned() == 1 and RETURNED == 1, \"value built first\");
    report(looped() == 211211 and LOOPED == 211211, \"each iteration\");
    report(nested() == 3241 and NESTED == 3241, \"innermost first\");
};
";

const DEFERS_OUTPUT: &str =
    "last in, first out\nevaluated at the exit\nevery path\nvalue built first\neach iteration\ninnermost first\n";

#[test]
fn r056_defers_run_last_in_first_out_at_every_block_exit() {
    let output = executable_run(&program_build("r056_defers", DEFERS_SOURCE, "debug"), None);
    assert_eq!(String::from_utf8_lossy(&output.stdout), DEFERS_OUTPUT);
    assert_eq!(output.code, Some(0));
}

/// Where both trap programs' `increment` overflows: the `+` of `return value + 1;`, line 6, byte column 18.
const OVERFLOW_SITE: &str = "6:18";

/// A trap in the body: the defer written before it never runs.
const BODY_TRAP_SOURCE: &[u8] = b"scope body_trap;

const io := scope \"std/io\";

const increment := fn(value: u8) -> u8 {
    return value + 1;
};

const main := fn() {
    defer io.println(\"deferred\");
    io.println(\"body\");
    let next := increment(255);
};
";

/// A deferred statement that traps: the defer written before it, which would run after it, never runs.
const DEFER_TRAP_SOURCE: &[u8] = b"scope defer_trap;

const io := scope \"std/io\";

const increment := fn(value: u8) -> u8 {
    return value + 1;
};

const overflow := fn(value: u8) {
    let next := increment(value);
};

const main := fn() {
    defer io.println(\"earlier defer\");
    defer overflow(255);
    io.println(\"body\");
};
";

#[test]
fn r056_a_trap_runs_no_defer_and_a_trapping_defer_leaves_the_later_ones_unrun() {
    for (name, source) in [("r056_body_trap", BODY_TRAP_SOURCE), ("r056_defer_trap", DEFER_TRAP_SOURCE)] {
        let output = executable_run(&program_build(name, source, "debug"), None);
        assert_eq!(String::from_utf8_lossy(&output.stdout), "body\n", "{name}: only the body prints");
        let site = format!("trap: overflow at {}:{OVERFLOW_SITE}\n", program_source(name).display());
        assert_eq!(String::from_utf8_lossy(&output.stderr), site, "{name}: the default handler's one line, R-121");
        assert_eq!(output.code, Some(i32::from(EXIT_TRAP)), "{name}: the overflow traps");
    }
}

/// `defer(.error)` and `defer(.success)` over a returned value whose type has `Fallible`'s `is_failure`.
const OUTCOME_SOURCE: &[u8] = b"scope outcomes;

const io := scope \"std/io\";

const Outcome := struct {
    failed: b8;
};

const Outcome.is_failure := fn(outcome: *Outcome) -> b8 {
    return outcome.failed;
};

const attempt := fn(fail: b8) -> Outcome {
    defer(.error) io.println(\"error defer\");
    defer(.success) io.println(\"success defer\");
    defer io.println(\"plain defer\");
    return .{ failed = fail };
};

const main := fn() {
    let failed := attempt(true);
    let succeeded := attempt(false);
};
";

#[test]
fn r056_error_and_success_defers_follow_the_returned_value() {
    let output = executable_run(&program_build("r056_outcomes", OUTCOME_SOURCE, "debug"), None);
    assert_eq!(String::from_utf8_lossy(&output.stdout), "plain defer\nerror defer\nplain defer\nsuccess defer\n");
    assert_eq!(output.code, Some(0));
}

/// A tail cycle of two functions, one over an aggregate argument, and a self call without `tail`, each 10^8 calls.
const TAILS_SOURCE: &[u8] = b"scope tails;

const io := scope \"std/io\";

const COUNT: u64 = 100_000_000;

const Walk := struct {
    count: u64;
    steps: u64;
};

const report := fn(passed: b8, name: String) {
    if passed {
        io.println(name);
    } else {
        io.println(\"wrong\");
    }
};

const even := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return tail odd(count - 1, steps + 1);
};

const odd := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return tail even(count - 1, steps + 1);
};

const walk_forth := fn(walk: Walk) -> u64 {
    if walk.count == 0 {
        return walk.steps;
    }
    return tail walk_back(.{ count = walk.count - 1, steps = walk.steps + 1 });
};

const walk_back := fn(walk: Walk) -> u64 {
    if walk.count == 0 {
        return walk.steps;
    }
    return tail walk_forth(.{ count = walk.count - 1, steps = walk.steps + 1 });
};

const countdown := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return countdown(count - 1, steps + 1);
};

const main := fn() {
    report(even(COUNT, 0) == COUNT, \"tail cycle\");
    report(walk_forth(.{ count = COUNT, steps = 0 }) == COUNT, \"aggregate tail cycle\");
    report(countdown(COUNT, 0) == COUNT, \"self call\");
};
";

const TAILS_OUTPUT: &str = "tail cycle\naggregate tail cycle\nself call\n";

/// The same cycle without `tail`: no call reuses its frame but those R-390 names, so it overflows the stack.
const FRAMES_SOURCE: &[u8] = b"scope frames;

const io := scope \"std/io\";

const COUNT: u64 = 100_000_000;

const even := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return odd(count - 1, steps + 1);
};

const odd := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return even(count - 1, steps + 1);
};

const main := fn() {
    if even(COUNT, 0) == COUNT {
        io.println(\"tail cycle\");
    }
};
";

#[test]
fn r390_tail_cycle_and_self_call_run_on_a_64_kib_stack_in_debug_and_release() {
    for mode in ["debug", "release"] {
        let tails = program_build(&format!("r390_tails_{mode}"), TAILS_SOURCE, mode);
        let output = executable_run(&tails, Some(STACK_KIB));
        assert_eq!(String::from_utf8_lossy(&output.stdout), TAILS_OUTPUT, "{mode}");
        assert_eq!(output.code, Some(0), "{mode}: {}", String::from_utf8_lossy(&output.stderr));
        let frames = program_build(&format!("r390_frames_{mode}"), FRAMES_SOURCE, mode);
        let output = executable_run(&frames, Some(STACK_KIB));
        assert_eq!(String::from_utf8_lossy(&output.stdout), "", "{mode}: a cycle of ordinary calls keeps its frames");
        // How the overflow ends, a `stack` trap through the default handler, is R-316's at P9: here only that it fails.
        assert_ne!(output.code, Some(0), "{mode}: a cycle of ordinary calls overflows {STACK_KIB} KiB");
    }
}

/// Three functions, one holding a `defer`, so lowering emits cleanup edges the verifier checks.
const VERIFIED_SOURCE: &[u8] = b"scope verified;

const io := scope \"std/io\";

const twice := fn(value: u64) -> u64 {
    return value + value;
};

const announce := fn(value: u64) {
    defer io.println(\"announced\");
    if twice(value) == 4 {
        io.println(\"four\");
    }
};

const main := fn() {
    announce(2);
};
";

/// The `B` events named `name` in the trace `events`: each one's argument and timestamp, in order.
fn span_begins(events: &[serde_json::Value], name: &str) -> Vec<(u64, f64)> {
    events
        .iter()
        .filter(|event| event["name"] == name && event["ph"] == "B")
        .map(|event| {
            let argument = event["args"]["argument"].as_u64().expect("a span's argument");
            (argument, event["ts"].as_f64().expect("a span's timestamp"))
        })
        .collect()
}

/// The backend tier runs in the compiler's debug build alone, `./ci` building no other for it, so `cli::run` here is
/// that build's.
#[test]
fn r347_verifier_runs_after_every_lowering_in_the_compilers_debug_build() {
    let platform = Platform::real();
    let source_path = program_source("r347_verified");
    let trace_path = Path::new(BUILD_DIRECTORY).join("r347_verified").join("trace.json");
    platform.files.write(&source_path, VERIFIED_SOURCE).expect("the program writes");
    let arguments = [
        "build",
        source_path.to_str().expect("a UTF-8 path"),
        "debug",
        "-compiler_trace",
        trace_path.to_str().expect("a UTF-8 path"),
    ]
    .map(str::to_owned);
    assert_eq!(cli::run(&arguments, &platform), 0, "nya build lowers, verifies and builds the program");
    let trace: serde_json::Value =
        serde_json::from_slice(&platform.files.read(&trace_path).expect("the trace is written")).expect("JSON");
    let events = trace["traceEvents"].as_array().expect("traceEvents");
    let (lowered, verified) = (span_begins(events, "lower"), span_begins(events, "ir.verify"));
    assert!(lowered.len() >= 3, "the program's three functions are lowered: {lowered:?}");
    let symbols = |spans: &[(u64, f64)]| {
        let mut symbols: Vec<u64> = spans.iter().map(|(symbol, _)| *symbol).collect();
        symbols.sort_unstable();
        symbols
    };
    assert_eq!(symbols(&verified), symbols(&lowered), "one `ir.verify` per lowered function, R-347");
    for (symbol, lowered_at) in &lowered {
        let verified_at = verified.iter().find(|(verified_symbol, _)| verified_symbol == symbol).map(|(_, at)| *at);
        assert!(verified_at.is_some_and(|at| at >= *lowered_at), "symbol {symbol} is verified after its lowering");
    }
}

/// The build modes of R-134 that `nya run` takes, each of which keeps the overflow checks and the float semantics;
/// `test`, `bench`, `fuzz` and `coverage` build through `nya test`, `nya bench` and `nya fuzz`, whose gates at P7 run
/// these programs too.
const MODES: &[&str] = &["debug", "dev", "release", "profile"];

/// The modes a program runs in when its clause names no mode.
const MODES_FIRST_AND_LAST: &[&str] = &["debug", "release"];

/// Requires `run` to have printed `stdout`, then trapped once with `kind` on the line holding `marker`: the one
/// `trap: <kind> at path:line:column` line first on standard error, and status 101.
fn trap_check(run: &ModeRun, what: &str, stdout: &str, kind: &str, source: &str, marker: &str) {
    assert_eq!(run.stdout, stdout, "{what}: the output before the trap");
    assert_eq!(run.code, EXIT_TRAP, "{what}: a trap ends the process with 101; stderr: {}", run.stderr);
    let traps: Vec<&str> = run.stderr.lines().filter(|line| line.starts_with("trap: ")).collect();
    assert_eq!(traps.len(), 1, "{what}: one trap line: {}", run.stderr);
    assert_eq!(run.stderr.lines().next(), Some(traps[0]), "{what}: the trap line comes first: {}", run.stderr);
    let site = traps[0].strip_prefix(&format!("trap: {kind} at ")).unwrap_or_else(|| {
        panic!("{what}: the trap names kind `{kind}`: {}", traps[0]);
    });
    let mut parts = site.rsplitn(3, ':');
    let column = parts.next().unwrap_or_default();
    let line = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or_default();
    assert!(path.ends_with("main.nl"), "{what}: the site names the file: {site}");
    assert_eq!(line.parse::<u64>().ok(), Some(line_of(source, marker)), "{what}: the site is `{marker}`: {site}");
    assert!(column.parse::<u64>().is_ok_and(|column| column > 0), "{what}: the site has a column: {site}");
}

const OVERFLOW_UNSIGNED: &str = "scope main;

const io := scope \"std/io\";

const add := fn(left: u8, right: u8) -> u8 {
    return left + right;
};

const main := fn() {
    let base: u8 = 200;
    let step: u8 = 55;
    let fits := add(base, step);
    assert fits == 255;
    io.println(\"fits\");
    let one: u8 = 1;
    let over := add(fits, one);
    assert over == 0;
    io.println(\"not reached\");
};
";

const OVERFLOW_SIGNED: &str = "scope main;

const io := scope \"std/io\";

const scale := fn(value: s64, factor: s64) -> s64 {
    return value * factor;
};

const main := fn() {
    let big: s64 = 4611686018427387904;
    let factor: s64 = -2;
    let fits := scale(big, factor);
    assert fits == -9223372036854775808;
    io.println(\"fits\");
    let flip: s64 = -1;
    let over := scale(fits, flip);
    assert over == fits;
    io.println(\"not reached\");
};
";

#[test]
fn r032_integer_overflow_traps_in_every_build_mode() {
    for mode in MODES {
        let run = mode_run(&format!("overflow_unsigned_{mode}"), OVERFLOW_UNSIGNED, mode);
        let what = format!("u8 255 + 1 in {mode}");
        trap_check(&run, &what, "fits\n", "overflow", OVERFLOW_UNSIGNED, "return left + right;");
        let run = mode_run(&format!("overflow_signed_{mode}"), OVERFLOW_SIGNED, mode);
        let what = format!("s64 minimum * -1 in {mode}");
        trap_check(&run, &what, "fits\n", "overflow", OVERFLOW_SIGNED, "return value * factor;");
    }
}

const WRAPPING: &str = "scope main;

const io := scope \"std/io\";

const wrapped := fn(top: u8, low: s32, lanes: u32x4) -> b8 {
    let sum := top +% 1;
    let difference := low -% 1;
    let product := top *% top;
    let twice := lanes +% lanes;
    let squared := lanes *% lanes;
    let lowered := lanes -% lanes -% lanes;
    return sum == 0 and difference == 2147483647 and product == 1 and twice == .{ 4294967294, 0, 2, 4 }
        and squared == .{ 1, 0, 1, 4 } and lowered == .{ 2147483649, 2147483648, 4294967295, 4294967294 };
};

const doubled := fn(lanes: u32x4) -> u32x4 {
    return lanes + lanes;
};

const main := fn() {
    let top: u8 = 255;
    let low: s32 = -2147483648;
    let lanes: u32x4 = .{ 2147483647, 2147483648, 1, 2 };
    assert wrapped(top, low, lanes);
    io.println(\"wrapped\");
    let fitting: u32x4 = .{ 1, 2, 3, 4 };
    assert doubled(fitting) == .{ 2, 4, 6, 8 };
    io.println(\"doubled\");
    let over: u32x4 = .{ 1, 2147483648, 4294967295, 3 };
    assert doubled(over) == fitting;
    io.println(\"not reached\");
};
";

#[test]
fn r032_wrapping_operators_wrap_and_a_vector_overflow_traps_once() {
    for mode in MODES {
        let run = mode_run(&format!("wrapping_{mode}"), WRAPPING, mode);
        let what = format!("wrapping and vector overflow in {mode}");
        trap_check(&run, &what, "wrapped\ndoubled\n", "overflow", WRAPPING, "return lanes + lanes;");
    }
}

const SUMS: &str = "scope main;

const io := scope \"std/io\";
const math := scope \"std/math\";

const checked_sum := fn(values: Slice(*u32)) -> u32 {
    let mut total: u32 = 0;
    for value in values {
        total += value;
    }
    return total;
};

const main := fn() {
    let small: u32[4] = .{ 1, 2, 3, 4 };
    assert math.sum_wrap(small[..]) == 10;
    assert checked_sum(small[..]) == 10;
    let large: u32[4] = .{ 4294967295, 2, 3, 4 };
    assert math.sum_wrap(large[..]) == 8;
    io.println(\"wrapped\");
    assert checked_sum(large[..]) == 8;
    io.println(\"not reached\");
};
";

#[test]
fn r032_sum_wrap_wraps_where_the_checked_loop_traps() {
    for mode in MODES {
        let run = mode_run(&format!("sums_{mode}"), SUMS, mode);
        let what = format!("math.sum_wrap against the checked loop in {mode}");
        trap_check(&run, &what, "wrapped\n", "overflow", SUMS, "total += value;");
    }
}

const FLOATS: &str = "scope main;

const convert := scope \"std/convert\";
const io := scope \"std/io\";
const math := scope \"std/math\";

const quotient := fn(value: f32, divisor: f32) -> f32 {
    return value / divisor;
};

const product_sum := fn(a: f64, b: f64, c: f64) -> f64 {
    return a * b + c;
};

const fused := fn(a: f64, b: f64, c: f64) -> f64 {
    return math.fma(a, b, c);
};

const not_a_number := fn(zero: f32) -> f32 {
    return zero / zero;
};

const added := fn(a: f64, b: f64) -> f64 {
    return a + b;
};

const SUBNORMAL_BITS := convert.bits(quotient(0x1p-126, 4.0));
const UNFUSED_BITS := convert.bits(product_sum(0x1.0000002p0, 0x1.0000002p0, -0x1.0000004p0));
const FUSED_BITS := convert.bits(fused(0x1.0000002p0, 0x1.0000002p0, -0x1.0000004p0));
const NAN_BITS := convert.bits(not_a_number(0.0));
const TIE_TO_EVEN_DOWN_BITS := convert.bits(added(1.0, 0x1p-53));
const TIE_TO_EVEN_UP_BITS := convert.bits(added(0x1.0000000000001p0, 0x1p-53));

const main := fn() {
    let smallest_normal: f32 = 0x1p-126;
    let four: f32 = 4.0;
    let subnormal := convert.bits(quotient(smallest_normal, four));
    assert subnormal == SUBNORMAL_BITS;
    assert subnormal == 0x200000;
    let a: f64 = 0x1.0000002p0;
    let c: f64 = -0x1.0000004p0;
    let unfused := convert.bits(product_sum(a, a, c));
    assert unfused == UNFUSED_BITS;
    assert unfused == 0;
    let fused_bits := convert.bits(fused(a, a, c));
    assert fused_bits == FUSED_BITS;
    assert fused_bits == 0x3C90000000000000;
    let one_wide: f64 = 1.0;
    let odd: f64 = 0x1.0000000000001p0;
    let half_unit: f64 = 0x1p-53;
    let down := convert.bits(added(one_wide, half_unit));
    assert down == TIE_TO_EVEN_DOWN_BITS;
    assert down == 0x3FF0000000000000;
    let up := convert.bits(added(odd, half_unit));
    assert up == TIE_TO_EVEN_UP_BITS;
    assert up == 0x3FF0000000000002;
    let zero: f32 = 0.0;
    let nan := not_a_number(zero);
    assert math.is_nan(nan);
    assert convert.bits(nan) == NAN_BITS;
    assert convert.bits(nan) == 0x7FC00000;
    assert convert.bits(-nan) == 0x7FC00000;
    let one: f32 = 1.0;
    assert one ~= 1.0000005;
    assert not (one ~= 1.000002);
    assert zero ~= 1e-10;
    assert not (zero ~= 1e-8);
    let precise: f64 = 1.0;
    assert precise ~= 1.0000000000005;
    assert not (precise ~= 1.000000000002);
    let nothing: f64 = 0.0;
    assert nothing ~= 5e-16;
    assert not (nothing ~= 2e-15);
    io.println(\"floats agree\");
};
";

#[test]
fn r042_floats_are_the_same_at_compile_time_and_in_every_build_mode() {
    for mode in MODES {
        let run = mode_run(&format!("floats_{mode}"), FLOATS, mode);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (0, "floats agree\n", ""),
            "subnormals kept, ties to even, no contraction, fma fused, NaN canonical, ~= within its defaults in {mode}"
        );
    }
}

const FLOAT_LIBRARY: &str = "scope main;

const convert := scope \"std/convert\";
const io := scope \"std/io\";
const math := scope \"std/math\";

const root := fn(value: f64) -> f64 {
    return math.sqrt(value);
};

const root_single := fn(value: f32) -> f32 {
    return math.sqrt(value);
};

const sine := fn(value: f64) -> f64 {
    return math.sin(value);
};

const cosine := fn(value: f32) -> f32 {
    return math.cos(value);
};

const tangent := fn(value: f64) -> f64 {
    return math.tan(value);
};

const halved := fn(value: f32, divisor: f32) -> f32 {
    return value / divisor;
};

const ROOT_BITS := convert.bits(root(2.0));
const ROOT_SINGLE_BITS := convert.bits(root_single(2.0));
const SINE_BITS := convert.bits(sine(0.5));
const COSINE_BITS := convert.bits(cosine(0.5));
const TANGENT_BITS := convert.bits(tangent(0.5));
const SUBNORMAL_INPUT_BITS := convert.bits(halved(0x1p-148, 2.0));

const main := fn() {
    let two: f64 = 2.0;
    let two_single: f32 = 2.0;
    let half: f64 = 0.5;
    let half_single: f32 = 0.5;
    assert convert.bits(root(two)) == ROOT_BITS;
    assert ROOT_BITS == 0x3FF6A09E667F3BCD;
    assert convert.bits(root_single(two_single)) == ROOT_SINGLE_BITS;
    assert ROOT_SINGLE_BITS == 0x3FB504F3;
    assert convert.bits(sine(half)) == SINE_BITS;
    assert sine(half) ~= 0.479425538604203;
    assert convert.bits(sine(0.5)) == SINE_BITS;
    assert convert.bits(cosine(half_single)) == COSINE_BITS;
    assert cosine(half_single) ~= 0.87758256;
    assert convert.bits(cosine(0.5)) == COSINE_BITS;
    assert convert.bits(tangent(half)) == TANGENT_BITS;
    assert tangent(half) ~= 0.546302489843790;
    assert convert.bits(tangent(0.5)) == TANGENT_BITS;
    let tiny: f32 = 0x1p-148;
    let one: f32 = 1.0;
    assert convert.bits(halved(tiny, two_single)) == SUBNORMAL_INPUT_BITS;
    assert SUBNORMAL_INPUT_BITS == 1;
    assert convert.bits(tiny * one) == 2;
    assert convert.bits(tiny + tiny) == 4;
    let a: f64 = 0x1.0000002p0;
    let c: f64 = -0x1.0000004p0;
    let fast := convert.bits(math.mul_add_fast(a, a, c));
    assert fast == 0 or fast == 0x3C90000000000000;
    let unit: f64 = 1.0;
    assert math.close(unit, 1.4, .{ absolute = 0.5, relative = 0.0 });
    assert not math.close(unit, 1.6, .{ absolute = 0.5, relative = 0.0 });
    let hundred: f64 = 100.0;
    assert math.close(hundred, 109.0, .{ absolute = 0.0, relative = 0.1 });
    assert not math.close(hundred, 112.0, .{ absolute = 0.0, relative = 0.1 });
    let nothing: f64 = 0.0;
    assert not math.close(nothing, 1e-300, .{ absolute = 0.0, relative = 0.5 });
    assert math.close(nothing, 1e-300, .{ absolute = 1e-299, relative = 0.0 });
    io.println(\"library agrees\");
};
";

#[test]
fn r042_std_math_is_one_library_at_compile_time_and_in_every_build_mode() {
    for mode in MODES {
        let run = mode_run(&format!("float_library_{mode}"), FLOAT_LIBRARY, mode);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (0, "library agrees\n", ""),
            "sqrt correctly rounded, sin, cos and tan within `~=` of the reference and the same bits at compile time and \
             run time, subnormal inputs kept, mul_add_fast fused or not, math.close within the tolerances it is given in \
             {mode}"
        );
    }
}

const VECTORS: &str = "scope main;

const io := scope \"std/io\";
const math := scope \"std/math\";

const divided := fn(values: u32x4, divisors: u32x4) -> u32x4 {
    return values / divisors;
};

const main := fn() {
    let velocity: f32x3 = .{ 3, 4, 0 };
    let ground: f32x2 = velocity.xy;
    let flipped: f32x3 = .{ ground.yx, velocity.z };
    assert flipped == .{ 4, 3, 0 };
    assert velocity * 2 == .{ 6, 8, 0 };
    assert 2 * velocity == velocity + velocity;
    let mut position: f32x4 = .{ 1, 2, 3, 4 };
    position.xy = ground;
    position[3] += 1;
    position.z -= 1;
    assert position == .{ 3, 4, 2, 5 };
    assert position.wzyx == .{ 5, 2, 4, 3 };
    assert position.xxx == .{ 3, 3, 3 };
    let numerators: u32x4 = .{ 7, 9, 10, 31 };
    let denominators: u32x4 = .{ 2, 3, 4, 5 };
    assert numerators / denominators == .{ 3, 3, 2, 6 };
    assert numerators % denominators == .{ 1, 0, 2, 1 };
    assert (numerators & denominators) == .{ 2, 1, 0, 5 };
    assert (numerators | denominators) == .{ 7, 11, 14, 31 };
    let ones: u32x4 = .{ 1, 1, 1, 1 };
    assert divided(numerators, ones) == numerators;
    let signed: s32x4 = .{ -7, 9, -10, 31 };
    let twos: s32x4 = .{ 2, 2, 2, 2 };
    assert math.div_truncate(signed, twos) == .{ -3, 4, -5, 15 };
    assert signed * twos - twos == .{ -16, 16, -22, 60 };
    let less := math.lanes_less(numerators, denominators * 3);
    assert math.any(less) and not math.all(less);
    assert less != math.lanes_less(denominators, numerators);
    assert math.all(math.lanes_less(denominators, numerators));
    let halves: f64x2 = .{ 1, 3 };
    assert halves / 2 == .{ 0.5, 1.5 };
    let byte_index: u8 = 1;
    let signed_index: s32 = 2;
    let wide_index: u64 = 3;
    assert numerators[byte_index] == 9 and numerators[signed_index] == 10 and numerators[wide_index] == 31;
    io.println(\"lanes agree\");
    let zero_lane: u32x4 = .{ 1, 0, 0, 3 };
    assert divided(ones, zero_lane) == ones;
    io.println(\"not reached\");
};
";

#[test]
fn r045_vector_arithmetic_runs_lane_by_lane_and_a_lane_traps_as_its_scalar() {
    for mode in MODES_FIRST_AND_LAST {
        let run = mode_run(&format!("vectors_{mode}"), VECTORS, mode);
        let what = format!("vector lanes in {mode}");
        trap_check(&run, &what, "lanes agree\n", "division", VECTORS, "return values / divisors;");
    }
}

/// Vector shifts, which land with the shifts at P5, R-116: a vector count shifts each lane by its own, a scalar count
/// every lane, and a count at or past the lane's width traps as the scalar shift does, with kind `shift`.
const VECTOR_SHIFTS: &str = "scope main;

const io := scope \"std/io\";

const shifted := fn(values: u32x4, counts: u32x4) -> u32x4 {
    return values << counts;
};

const main := fn() {
    let numerators: u32x4 = .{ 7, 9, 10, 31 };
    let ones: u32x4 = .{ 1, 1, 1, 1 };
    let counts: u32x4 = .{ 1, 2, 3, 31 };
    assert shifted(ones, counts) == .{ 2, 4, 8, 2147483648 };
    let count: u8 = 4;
    assert numerators << count == .{ 112, 144, 160, 496 };
    assert (numerators >> count) == .{ 0, 0, 0, 1 };
    io.println(\"shifts agree\");
    let too_far: u32x4 = .{ 1, 40, 32, 3 };
    assert shifted(ones, too_far) == ones;
    io.println(\"not reached\");
};
";

#[test]
fn r045_vector_shifts_run_lane_by_lane_and_trap_past_the_width() {
    for mode in MODES_FIRST_AND_LAST {
        let run = mode_run(&format!("vector_shifts_{mode}"), VECTOR_SHIFTS, mode);
        let what = format!("vector shifts in {mode}");
        trap_check(&run, &what, "shifts agree\n", "shift", VECTOR_SHIFTS, "return values << counts;");
    }
}

const LANE_STORES: &str = "scope main;

const io := scope \"std/io\";
const meta := scope \"std/meta\";

const Holder := struct {
    lanes: f32x3;
    scale: f32x4;
};

const zero_at := fn(bytes: Slice(*u8), start: u64) -> b8 {
    return bytes[start] == 0 and bytes[start + 1] == 0 and bytes[start + 2] == 0 and bytes[start + 3] == 0;
};

const lane := fn(lanes: f32x4, index: u64) -> f32 {
    return lanes[index];
};

const main := fn() {
    let position: f32x4 = .{ 1, 2, 3, 9 };
    let mut holder: Holder = .{ lanes = position.xyz, scale = position };
    assert meta.size_of(Holder) == 32;
    assert zero_at(meta.bytes(&holder), 12);
    holder.lanes = position.wzy;
    assert zero_at(meta.bytes(&holder), 12);
    holder.lanes.z = 7;
    holder.lanes[1] += 1;
    assert holder.lanes == .{ 9, 4, 7 };
    assert zero_at(meta.bytes(&holder), 12);
    let mut m: f32x3x3 = .{ position.xyz, position.yzw, position.wzy };
    assert zero_at(meta.bytes(&m), 12) and zero_at(meta.bytes(&m), 28) and zero_at(meta.bytes(&m), 44);
    m[1] = position.wwz;
    m[2][0] += 1;
    assert m[1] == .{ 9, 9, 3 } and m[2] == .{ 10, 3, 2 };
    assert zero_at(meta.bytes(&m), 12) and zero_at(meta.bytes(&m), 28) and zero_at(meta.bytes(&m), 44);
    let last: u64 = 3;
    assert lane(position, last) == 9;
    io.println(\"fourth lanes zero\");
    let past: u64 = 4;
    assert lane(position, past) == 9;
    io.println(\"not reached\");
};
";

#[test]
fn r045_fourth_lanes_store_zero_and_a_lane_past_the_last_traps() {
    for mode in MODES_FIRST_AND_LAST {
        let run = mode_run(&format!("lane_stores_{mode}"), LANE_STORES, mode);
        let what = format!("three-lane stores and lane indexes in {mode}");
        trap_check(&run, &what, "fourth lanes zero\n", "bounds", LANE_STORES, "return lanes[index];");
    }
}

const MATRICES: &str = "scope main;

const io := scope \"std/io\";

const column := fn(matrix: f32x2x2, index: u64) -> f32x2 {
    return matrix[index];
};

const main := fn() {
    let m: f32x2x2 = .{ .{ 1, 2 }, .{ 3, 4 } };
    let flat: f32x2x2 = .{ 1, 2, 3, 4 };
    assert m == flat;
    let v: f32x2 = .{ 5, 7 };
    assert m * v == .{ 26, 38 };
    assert v * m == .{ 19, 43 };
    let swap: f32x2x2 = .{ .{ 0, 1 }, .{ 1, 0 } };
    let identity: f32x2x2 = .{ .{ 1, 0 }, .{ 0, 1 } };
    assert swap * swap == identity;
    assert m * swap == .{ .{ 3, 4 }, .{ 1, 2 } };
    assert m + identity - swap == .{ .{ 2, 1 }, .{ 2, 5 } };
    assert m * 2 == .{ .{ 2, 4 }, .{ 6, 8 } };
    let index: u64 = 1;
    assert column(m, index) == .{ 3, 4 };
    assert m[1][0] == 3;
    let mut moved := m;
    moved[1][0] = 9;
    assert moved[1] == .{ 9, 4 };
    assert moved != m;
    io.println(\"matrices agree\");
    let past: u64 = 2;
    assert column(m, past) == v;
    io.println(\"not reached\");
};
";

#[test]
fn r045_matrices_multiply_column_major_and_trap_past_the_last_column() {
    for mode in MODES_FIRST_AND_LAST {
        let run = mode_run(&format!("matrices_{mode}"), MATRICES, mode);
        let what = format!("matrices in {mode}");
        trap_check(&run, &what, "matrices agree\n", "bounds", MATRICES, "return matrix[index];");
    }
}

const INTEGERS_128: &str = "scope main;

const convert := scope \"std/convert\";
const io := scope \"std/io\";

const square := fn(value: u128) -> u128 {
    return value * value;
};

const main := fn() {
    let large: u128 = 18446744073709551615;
    assert square(large) == 340282366920938463426481119284349108225;
    let low: u64 = 18446744073709551615;
    let widened: u128 = low;
    assert widened + 1 == 18446744073709551616;
    let smallest: s128 = -170141183460469231731687303715884105728;
    let one: s128 = 1;
    assert smallest + one == -170141183460469231731687303715884105727;
    assert smallest +% -one == 170141183460469231731687303715884105727;
    let tenth: f32 = 0.1;
    let half: f16 = convert.round_nearest(f16, tenth);
    assert convert.exact(f32, half) == 0.0999755859375;
    io.println(\"fits\");
    let over: u128 = 18446744073709551616;
    assert square(over) == 0;
    io.println(\"not reached\");
};
";

#[test]
fn r199_128_bit_integers_compute_and_trap_and_f16_round_trips() {
    for mode in MODES_FIRST_AND_LAST {
        let run = mode_run(&format!("integers_128_{mode}"), INTEGERS_128, mode);
        let what = format!("128-bit integers in {mode}");
        trap_check(&run, &what, "fits\n", "overflow", INTEGERS_128, "return value * value;");
    }
}

/// A `@crash_handler` that prints the trap's message as the program's last line of output and ends with status 101,
/// so a test reads what the trap names; appended to a program importing `std/io` and neither `std/meta` nor
/// `std/process`.
const MESSAGE_HANDLER: &str = "
const meta := scope \"std/meta\";
const process := scope \"std/process\";

@crash_handler
const crashed := fn(trap: *meta.Trap) -> noreturn {
    io.println(trap.message);
    process.exit(101);
};
";

/// Whether `message` names lane `lane` as `lane <n>`, the number not continued by another digit.
fn names_lane(message: &str, lane: u64) -> bool {
    let named = format!("lane {lane}");
    message.match_indices(named.as_str()).any(|(start, _)| {
        let after = message[start + named.len()..].chars().next();
        !after.is_some_and(|next| next.is_ascii_digit())
    })
}

/// Runs `source` with [`MESSAGE_HANDLER`] appended in `mode` and requires it to print `stdout`, then the trap's
/// message naming lane 1 and not lane 2, the two lanes of each program that fail, and to end with status 101.
fn first_lane_check(name: &str, source: &str, mode: &str, stdout: &str) {
    let program = format!("{source}{MESSAGE_HANDLER}");
    let run = mode_run(&format!("{name}_{mode}"), &program, mode);
    let what = format!("{name} in {mode}");
    assert_eq!(run.code, EXIT_TRAP, "{what}: the handler exits with 101; stderr: {}", run.stderr);
    let message = run.stdout.strip_prefix(stdout).unwrap_or_else(|| {
        panic!("{what}: the output before the trap is {stdout:?}: {:?}", run.stdout);
    });
    let message = message.strip_suffix('\n').unwrap_or(message);
    assert!(!message.is_empty() && !message.contains('\n'), "{what}: the handler prints one message line: {message:?}");
    assert!(names_lane(message, 1), "{what}: the trap names lane 1, the first that failed: {message}");
    assert!(!names_lane(message, 2), "{what}: the trap names only the first failing lane: {message}");
}

#[test]
fn r032_a_vector_overflow_trap_names_the_first_overflowing_lane() {
    for mode in MODES {
        first_lane_check("first_lane_overflow", WRAPPING, mode, "wrapped\ndoubled\n");
    }
}

#[test]
fn r045_a_vector_shift_trap_names_the_first_failing_lane() {
    for mode in MODES_FIRST_AND_LAST {
        first_lane_check("first_lane_shift", VECTORS, mode, "lanes agree\n");
    }
}

const CHECKED: &str = "scope main;

const io := scope \"std/io\";
const math := scope \"std/math\";

const area := fn(width: u32, height: u32) -> Result(u32, union { overflow; }) {
    return math.mul_checked(width, height)!;
};

const report := fn(result: Result(u32, union { overflow; }), expected: u32) {
    switch result {
        case .value(value): {
            assert value == expected;
            io.println(\"value\");
        };
        case .error(.overflow): {
            io.println(\"overflow\");
        };
    }
};

const main := fn() {
    let top: u32 = 4294967295;
    let one: u32 = 1;
    report(math.add_checked(top, one), 0);
    report(math.add_checked(one, one), 2);
    report(math.sub_checked(one, top), 0);
    report(math.sub_checked(top, one), 4294967294);
    let side: u32 = 65536;
    let shorter: u32 = 65535;
    report(math.mul_checked(side, shorter), 4294901760);
    report(area(side, shorter), 4294901760);
    report(area(side, side), 0);
};
";

#[test]
fn r032_checked_math_returns_overflow_and_propagates() {
    for mode in MODES {
        let run = mode_run(&format!("checked_{mode}"), CHECKED, mode);
        assert_eq!(
            (run.code, run.stdout.as_str(), run.stderr.as_str()),
            (0, "overflow\nvalue\noverflow\nvalue\nvalue\nvalue\noverflow\n", ""),
            "add_checked, sub_checked and mul_checked report overflow as a Result and `!` propagates it in {mode}"
        );
    }
}

const WEB_FLOATS: &str = "scope main;

const io := scope \"std/io\";
const math := scope \"std/math\";

const blended := fn(a: f32x4, b: f32x4, c: f32x4) -> f32x4 {
    return a * b + c;
};

const fast := fn(a: f64, b: f64, c: f64) -> f64 {
    return math.mul_add_fast(a, b, c);
};

const main := fn() {
    let a: f32x4 = .{ 1, 2, 3, 4 };
    let c: f32x4 = .{ 0.5, 0.5, 0.5, 0.5 };
    assert blended(a, a, c) == .{ 1.5, 4.5, 9.5, 16.5 };
    let x: f64 = 3.0;
    assert fast(x, x, 1.0) == 10.0;
    io.println(\"floats\");
};
";

/// Every file under `directory` whose bytes start with WebAssembly's magic and version 1.
fn wasm_modules(platform: &Platform, directory: &Path) -> Vec<Vec<u8>> {
    let Ok(entries) = platform.files.read_dir(directory) else {
        return Vec::new();
    };
    let mut modules = Vec::new();
    for entry in entries {
        match platform.files.read(&entry) {
            Ok(bytes) if bytes.starts_with(b"\0asm\x01\0\0\0") => modules.push(bytes),
            Ok(_) => {}
            Err(_) => modules.extend(wasm_modules(platform, &entry)),
        }
    }
    modules
}

/// One unsigned LEB128 number at `*at`, which moves past it; `None` past the end or past 64 bits.
fn leb128_read(bytes: &[u8], at: &mut usize) -> Option<u64> {
    let mut value = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *bytes.get(*at)?;
        *at += 1;
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// The names of the features a module's `target_features` custom section lists as used, `+` prefixed, which lld
/// writes from the features each object was compiled with; `None` when the module has no such section or it is
/// malformed.
fn features_used(module: &[u8]) -> Option<Vec<String>> {
    let mut at = 8;
    while at < module.len() {
        let id = module[at];
        at += 1;
        let size = usize::try_from(leb128_read(module, &mut at)?).ok()?;
        let end = at.checked_add(size)?;
        let section = module.get(at..end)?;
        at = end;
        if id != 0 {
            continue;
        }
        let mut inner = 0;
        let name_length = usize::try_from(leb128_read(section, &mut inner)?).ok()?;
        let name = section.get(inner..inner + name_length)?;
        inner += name_length;
        if name != b"target_features" {
            continue;
        }
        let count = leb128_read(section, &mut inner)?;
        let mut features = Vec::new();
        for _ in 0..count {
            let prefix = *section.get(inner)?;
            inner += 1;
            let length = usize::try_from(leb128_read(section, &mut inner)?).ok()?;
            let feature = section.get(inner..inner + length)?;
            inner += length;
            if prefix == b'+' {
                features.push(String::from_utf8_lossy(feature).into_owned());
            }
        }
        return Some(features);
    }
    None
}

#[test]
fn r042_wasm64_web_emits_no_relaxed_simd() {
    for mode in MODES_FIRST_AND_LAST {
        let platform = Platform { console: Arc::new(SimulatedConsole::new()), ..Platform::real() };
        let directory = format!("{BUILD_DIRECTORY}/lower/web_floats_{mode}");
        let path = format!("{directory}/main.nl");
        platform.files.write(Path::new(&path), WEB_FLOATS.as_bytes()).expect("the program writes");
        let arguments = ["build", path.as_str(), mode, "-target", "wasm64-web"].map(str::to_owned);
        assert_eq!(cli::run(&arguments, &platform), 0, "float vectors build for wasm64-web in {mode}");
        let modules = wasm_modules(&platform, Path::new(&directory));
        assert_eq!(modules.len(), 1, "one WebAssembly module under {directory} in {mode}");
        let features = features_used(&modules[0]);
        let features = features.unwrap_or_else(|| panic!("the module lists its target features in {mode}"));
        assert!(features.iter().any(|feature| feature == "memory64"), "a wasm64 module uses memory64: {features:?}");
        assert!(
            !features.iter().any(|feature| feature == "relaxed-simd"),
            "no relaxed SIMD feature, so no relaxed SIMD instruction, on wasm64-web in {mode}: {features:?}"
        );
    }
}

/// Writes `source` as `main.nl` under `BUILD_DIRECTORY/<name>` and runs `nya <command> <it> -format json` on the real
/// platform: the exit code and every event.
fn real_run(command: &str, name: &str, source: &[u8]) -> (u8, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let path = Path::new(BUILD_DIRECTORY).join(name).join("main.nl");
    platform.files.write(&path, source).expect("the program writes");
    let path_text = path.to_str().expect("the program's path is UTF-8").to_owned();
    let code = cli::run(&[command.to_owned(), path_text, "-format".to_owned(), "json".to_owned()], &platform);
    let events = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .collect();
    (code, events)
}

fn events_of<'a>(events: &'a [Value], kind: &str) -> Vec<&'a Value> {
    events.iter().filter(|event| event["event"] == kind).collect()
}

const OPERATIONS_SOURCE: &[u8] = b"scope main;

const io := scope \"std/io\";
const registry := scope \"std/registry\";

const double := fn(value: u64) -> u64 {
    return value * 2;
};

const double := fn(value: u32) -> u32 {
    return value * 2;
};

const square := fn(value: u64) -> u64 {
    return value * value;
};

const OPERATIONS: Slice(*registry.Entry(fn(value: u64) -> u64)) = .{
    .{ name = \"double\", function = double },
    .{ name = \"square\", function = square },
};

const main := fn() {
    if let .some(entry) := OPERATIONS.find(\"square\") {
        if entry.function(7) == 49 {
            io.println(\"square 49\");
        }
    }
    if let .some(entry) := OPERATIONS.find(\"double\") {
        if entry.function(7) == 14 {
            io.println(\"double 14\");
        }
    }
    if let .some(_) := OPERATIONS.find(\"cube\") {
        io.println(\"cube found\");
    } else {
        io.println(\"cube missing\");
    }
};
";

#[test]
fn r263_registry_entries_call_the_functions_they_name() {
    let (code, events) = real_run("run", "r263_operations", OPERATIONS_SOURCE);
    assert_eq!(code, 0, "nya run: {:?}", events_of(&events, "diagnostic"));
    let output: String = events_of(&events, "output")
        .iter()
        .filter(|event| event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    assert_eq!(output, "square 49\ndouble 14\ncube missing\n", "find picks by name, the overload by the entry's type");
}

fn scalers_source(call: &str) -> Vec<u8> {
    format!(
        "scope main;

const registry := scope \"std/registry\";

const scaled := fn(value: u64, scale: u64 = 3) -> u64 {{
    return value * scale;
}};

const SCALERS: Slice(*registry.Entry(fn(value: u64, scale: u64) -> u64)) = .{{
    .{{ name = \"scaled\", function = scaled }},
}};

const direct := fn() -> u64 {{
    return scaled(7);
}};

const through_entry := fn() -> u64 {{
    if let .some(entry) := SCALERS.find(\"scaled\") {{
        return {call};
    }}
    return 0;
}};
"
    )
    .into_bytes()
}

#[test]
fn r263_call_through_entry_takes_every_argument() {
    let (code, events) = real_run("check", "r263_scalers_every", &scalers_source("entry.function(7, 3)"));
    let diagnostics = events_of(&events, "diagnostic");
    assert_eq!((code, diagnostics.len()), (0, 0), "every argument through the entry checks: {diagnostics:?}");
    let (code, events) = real_run("check", "r263_scalers_default", &scalers_source("entry.function(7)"));
    let diagnostics = events_of(&events, "diagnostic");
    assert_eq!((code, diagnostics.len()), (1, 1), "the default stays with the declaration: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(19), "the error is at the call through the entry");
}

fn operation_source(made: &str) -> Vec<u8> {
    format!(
        "scope main;

const meta := scope \"std/meta\";

const Operation := fn(value: u64) -> u64;

const square := fn(value: u64) -> u64 {{
    return value * value;
}};

const operation_make := fn() -> Operation {{
    return {made};
}};
"
    )
    .into_bytes()
}

/// A function value of a type other than `c_fn` comes only from naming a function: neither a conversion from an
/// integer nor a zero makes one.
#[test]
fn r263_function_value_made_other_than_by_naming_is_error() {
    let cases = [
        ("named", "square", (0, 0)),
        ("converted", "Operation.(0x1000)", (1, 1)),
        ("zero", "meta.zero(Operation)", (1, 1)),
    ];
    for (name, made, expected) in cases {
        let (code, events) = real_run("check", &format!("r263_operation_{name}"), &operation_source(made));
        let diagnostics = events_of(&events, "diagnostic");
        assert_eq!((code, diagnostics.len()), expected, "an Operation from `{made}`: {diagnostics:?}");
        if expected.1 == 1 {
            assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(12), "the error is at `{made}`");
        }
    }
}

/// The prefix of the line `std`'s default handler writes first for a trap of kind `bounds`, R-121.
const BOUNDS_TRAP: &str = "trap: bounds at ";

/// The prefix of the line `std`'s default handler writes first for a trap of kind `uninitialized`, R-121, R-277.
const UNINITIALIZED_TRAP: &str = "trap: uninitialized at ";

/// The prefix of the line `std`'s default handler writes first for a trap of kind `hole`, R-121, R-216.
const HOLE_TRAP: &str = "trap: hole at ";

/// The scope line, the C calls the programs print through, the `std/meta` import, a digit and a count printer, and
/// `numbers`, the array `s32[4]` of 1, 2, 3 and 4 built through `meta.storage_literal`, R-280.
const PRELUDE: &str = "scope main;

@c_import const putchar: fn(character: s32) -> s32;
@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;
const meta := scope \"std/meta\";

const digit_print := fn(value: s32) {
    let printed := putchar(48 + value);
};

const count_print := fn(count: u64) {
    switch count {
        case 0: { digit_print(0); };
        case 1: { digit_print(1); };
        case 2: { digit_print(2); };
        case 3: { digit_print(3); };
        case 4: { digit_print(4); };
        case _: { digit_print(9); };
    }
};

const numbers := fn() -> s32[4] {
    return meta.storage_literal(s32[4], .{ items = meta.storage_literal(meta.storage(s32, 4), .{ 1, 2, 3, 4 }) });
};

const row := fn(item_0: s32, item_1: s32, item_2: s32) -> s32[3] {
    return meta.storage_literal(s32[3], .{ items = meta.storage_literal(meta.storage(s32, 3), .{ item_0, item_1, item_2 }) });
};

const pair := fn(item_0: s32, item_1: s32) -> s32[2] {
    return meta.storage_literal(s32[2], .{ items = meta.storage_literal(meta.storage(s32, 2), .{ item_0, item_1 }) });
};

";

/// `PRELUDE` and `source` after it.
fn program(source: &str) -> String {
    format!("{PRELUDE}{source}")
}

/// Asserts `run` trapped: status 101 through `nya run`, nothing on standard output and standard error opening with
/// the default handler's line for the kind, `prefix`.
fn assert_trap(run: &ProgramRun, prefix: &str) {
    assert_trap_after(run, "", prefix);
}

/// `assert_trap` for a program that printed exactly `stdout` before it trapped.
fn assert_trap_after(run: &ProgramRun, stdout: &str, prefix: &str) {
    assert_eq!((run.code, run.summary_exit_code), (EXIT_TRAP, Some(u64::from(EXIT_TRAP))), "{}", run.stderr);
    assert_eq!(run.stdout, stdout, "no line runs past the trap");
    let first = run.stderr.lines().next().unwrap_or_default();
    assert!(first.starts_with(prefix), "the handler's first line starts `{prefix}`: {}", run.stderr);
}

/// Asserts `run` trapped with kind `bounds`.
fn assert_bounds_trap(run: &ProgramRun) {
    assert_trap(run, BOUNDS_TRAP);
}

#[test]
fn r278_let_from_an_index_copies_and_mut_index_points_into_the_buffer() {
    let source = program(
        "const main := fn() {
    let mut values: s32[4] = numbers();
    let copied := values[1];
    values[1] = 7;
    digit_print(copied);
    digit_print(values[1]);
    let pointer := &mut values[2];
    *pointer = 9;
    digit_print(values[2]);
    values[2] = 5;
    digit_print(*pointer);
    let view := &values[3];
    values[3] = 6;
    digit_print(*view);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r278_let_from_an_index_copies_and_mut_index_points_into_the_buffer", source.as_bytes());
    assert_prints(&run, "27956\n");
}

#[test]
fn r113_address_of_an_indexed_element_points_into_the_array() {
    let source = program(
        "const bump := fn(counter: *mut s32) {
    *counter = *counter + 1;
};

const bump_first := fn(values: *mut s32[4]) {
    bump(&mut values[0]);
};

const main := fn() {
    let mut values: s32[4] = numbers();
    bump(&mut values[1]);
    digit_print(values[1]);
    bump_first(&mut values);
    let mut grid: s32[2][3] = meta.storage_literal(s32[2][3], .{ items = meta.storage_literal(meta.storage(s32[3], 2), .{ row(1, 2, 3), row(4, 5, 6) }) });
    let corner := &mut grid[1][2];
    *corner = 8;
    grid[0][1] = 9;
    let view := &values[1];
    values[1] = 5;
    digit_print(values[0]);
    digit_print(*view);
    digit_print(grid[1][2]);
    digit_print(grid[0][2]);
    digit_print(grid[0][1]);
    digit_print(grid[0][0]);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r113_address_of_an_indexed_element_points_into_the_array", source.as_bytes());
    assert_prints(&run, "3258391\n");
}

#[test]
fn r278_an_index_takes_any_integer_type_with_no_conversion() {
    let source = program(
        "const main := fn() {
    let values: s32[4] = numbers();
    let small: u8 = 0;
    let signed: s32 = 1;
    let wide: s64 = 2;
    let unsigned: u64 = 3;
    digit_print(values[small]);
    digit_print(values[signed]);
    digit_print(values[wide]);
    digit_print(values[unsigned]);
    let mut total: s32 = 0;
    for index in 0..4 {
        total = total + values[index];
    }
    digit_print(total - 1);
    let mut counted: s32 = 0;
    for index in 0..values.count {
        counted = counted + values[index];
    }
    digit_print(counted - 2);
    let grid: s32[2][3] = meta.storage_literal(s32[2][3], .{ items = meta.storage_literal(meta.storage(s32[3], 2), .{ row(1, 2, 3), row(4, 5, 6) }) });
    let y: s32 = 1;
    let x: s32 = 2;
    digit_print(grid[y][x]);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r278_an_index_takes_any_integer_type_with_no_conversion", source.as_bytes());
    assert_prints(&run, "1234986\n");
}

/// A program indexing `numbers()` at `index` through a function, so the bound is checked at run time, then writing a
/// line the trap must keep from printing.
fn indexing_at(index: &str) -> String {
    program(&format!(
        "const at := fn(values: *s32[4], index: s32) -> s32 {{
    return values[index];
}};

const main := fn() {{
    let values: s32[4] = numbers();
    let element := at(&values, {index});
    let written := write(1, \"after\\n\", 6);
}};
"
    ))
}

#[test]
fn r278_a_negative_index_traps_as_one_past_the_end_does() {
    let inside = source_run("r278_index_inside", indexing_at("3").as_bytes());
    assert_prints(&inside, "after\n");
    assert_bounds_trap(&source_run("r278_index_one_past_the_end", indexing_at("4").as_bytes()));
    assert_bounds_trap(&source_run("r278_index_negative", indexing_at("0 - 1").as_bytes()));
}

#[test]
fn r278_slicing_is_indexing_with_a_range() {
    let source = program(
        "const fill := fn(values: Slice(*mut s32), value: s32) {
    for index in 0..values.count {
        values[index] = value;
    }
};

const first := fn(values: Slice(*s32)) -> s32 {
    return values[0];
};

const main := fn() {
    let mut values: s32[4] = numbers();
    count_print(values[..].count);
    count_print(values[1..].count);
    count_print(values[..3].count);
    count_print(values[1..3].count);
    digit_print(first(values[2..]));
    fill(values[1..3], 7);
    digit_print(values[0]);
    digit_print(values[1]);
    digit_print(values[2]);
    digit_print(values[3]);
    for index in 3..1 {
        digit_print(index);
    }
    let mut total: s32 = 0;
    for index in 0..=3 {
        total = total + values[index];
    }
    digit_print(total - 10);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r278_slicing_is_indexing_with_a_range", source.as_bytes());
    assert_prints(&run, "4332317749\n");
}

#[test]
fn r278_a_range_whose_start_passes_its_end_slices_as_a_bounds_trap() {
    let slicing = |start: &str, end: &str| {
        program(&format!(
            "const middle := fn(values: *s32[4], start: s32, end: s32) -> u64 {{
    return values[start..end].count;
}};

const main := fn() {{
    let values: s32[4] = numbers();
    let count := middle(&values, {start}, {end});
    let written := write(1, \"after\\n\", 6);
}};
"
        ))
    };
    assert_prints(&source_run("r278_slice_inside", slicing("1", "3").as_bytes()), "after\n");
    assert_bounds_trap(&source_run("r278_slice_start_past_end", slicing("3", "1").as_bytes()));
    assert_bounds_trap(&source_run("r278_slice_past_the_end", slicing("2", "5").as_bytes()));
}

#[test]
fn r278_the_assignment_shape_takes_only_the_rightmost_index() {
    let source = program(
        "const Inner := struct {
    first: s32;
    second: s32;
};

const Inner.(_[_]) := fn(inner: *Inner, index: u64) -> s32 {
    return switch index {
        case 0: { inner.first };
        case _: { inner.second };
    };
};

const Inner.(_[_] = _) := fn(inner: *mut Inner, index: u64, value: s32) {
    switch index {
        case 0: { inner.first = value; };
        case _: { inner.second = value; };
    }
};

const Outer := struct {
    left: Inner;
    right: Inner;
};

const Outer.(_[_]) := fn(outer: *Outer, index: u64) -> *Inner {
    return switch index {
        case 0: { &outer.left };
        case _: { &outer.right };
    };
};

const Outer.(_[_]) := fn(outer: *mut Outer, index: u64) -> *mut Inner {
    return switch index {
        case 0: { &mut outer.left };
        case _: { &mut outer.right };
    };
};

const main := fn() {
    let mut outer: Outer = meta.storage_literal(Outer, .{ left = meta.storage_literal(Inner, .{ first = 1, second = 2 }), right = meta.storage_literal(Inner, .{ first = 3, second = 4 }) });
    outer[1][0] = 7;
    outer[0][1] = 5;
    digit_print(outer[0][0]);
    digit_print(outer[0][1]);
    digit_print(outer[1][0]);
    digit_print(outer[1][1]);
    let mut inner: Inner = meta.storage_literal(Inner, .{ first = 6, second = 8 });
    inner[1] = 9;
    digit_print(inner[1]);
    digit_print(inner[0]);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r278_the_assignment_shape_takes_only_the_rightmost_index", source.as_bytes());
    assert_prints(&run, "157496\n");
}

#[test]
fn r277_arrays_and_slices_are_std_types_read_by_field_and_index() {
    let source = program(
        "const sum := fn(values: Slice(*s32)) -> s32 {
    let mut total: s32 = 0;
    for index in 0..values.count {
        total = total + values[index];
    }
    return total;
};

const double := fn(values: Slice(*mut s32)) {
    for index in 0..values.count {
        values[index] = values[index] + values[index];
    }
};

const main := fn() {
    let mut values: s32[4] = numbers();
    count_print(values.count);
    double(values[..]);
    digit_print(values[3]);
    digit_print(sum(values[..2]));
    let empty: Slice(*s32) = meta.storage_literal(Slice(*s32), .{});
    count_print(empty.count);
    digit_print(sum(empty));
    let grid: s32[2][3] = meta.storage_literal(s32[2][3], .{ items = meta.storage_literal(meta.storage(s32[3], 2), .{ row(1, 2, 3), row(4, 5, 6) }) });
    count_print(grid.count);
    count_print(grid[0].count);
    digit_print(grid[1][0]);
    let columns: (s32[2])[3] = meta.storage_literal((s32[2])[3], .{ items = meta.storage_literal(meta.storage(s32[2], 3), .{ pair(1, 2), pair(3, 4), pair(5, 6) }) });
    count_print(columns.count);
    count_print(columns[0].count);
    digit_print(columns[2][1]);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r277_arrays_and_slices_are_std_types_read_by_field_and_index", source.as_bytes());
    assert_prints(&run, "48600234326\n");
}

#[test]
fn r280_storage_literal_builds_named_fields_and_a_storage_in_order() {
    let source = program(
        "const Reading := struct {
    sensor: s32;
    value: s32;
};

const main := fn() {
    let reading: Reading = meta.storage_literal(Reading, .{ sensor = 7, value = 3 });
    let items: meta.storage(s32, 3) = meta.storage_literal(meta.storage(s32, 3), .{ 5, 6, 8 });
    let values: s32[3] = meta.storage_literal(s32[3], .{ items = items });
    digit_print(values[0]);
    digit_print(values[1]);
    digit_print(values[2]);
    digit_print(reading.sensor);
    digit_print(reading.value);
    let ended := putchar(10);
};
",
    );
    let run = source_run("r280_storage_literal_builds_named_fields_and_a_storage_in_order", source.as_bytes());
    assert_prints(&run, "56873\n");
}

#[test]
fn r277_storage_start_and_element_step_through_an_array() {
    let source = program(
        "const main := fn() {
    let values: s32[4] = numbers();
    let start := meta.storage_start(&values.items);
    for index in 0..values.count {
        digit_print(*meta.element(start, index));
    }
    digit_print(*meta.element(meta.storage_start(&values.items), 3));
    let ended := putchar(10);
};
",
    );
    let run = source_run("r277_storage_start_and_element_step_through_an_array", source.as_bytes());
    assert_prints(&run, "12344\n");
}

/// A program building the empty slice `.{}` through `meta.storage_literal` and running `body` over it as `empty`.
fn over_the_empty_slice(body: &str) -> String {
    program(&format!(
        "const first := fn(values: Slice(*s32)) -> s32 {{
    return values[0];
}};

const main := fn() {{
    let empty: Slice(*s32) = meta.storage_literal(Slice(*s32), .{{}});
{body}}};
"
    ))
}

#[test]
fn r277_the_empty_slice_reading_or_writing_counts_zero_and_its_start_is_never_read() {
    let counted = over_the_empty_slice(
        "    count_print(empty.count);
    count_print(empty[..].count);
    let writing: Slice(*mut s32) = meta.storage_literal(Slice(*mut s32), .{});
    count_print(writing.count);
    count_print(writing[..].count);
    let ended := putchar(10);
",
    );
    assert_prints(&source_run("r277_the_empty_slice_counts_zero", counted.as_bytes()), "0000\n");
    let indexed = over_the_empty_slice(
        "    let element := first(empty);
    let written := write(1, \"after\\n\", 6);
",
    );
    assert_bounds_trap(&source_run("r277_the_empty_slice_index_traps", indexed.as_bytes()));
}

/// A program pushing four `s32` slots nothing has written through `memory.push_uninitialized`, which gives
/// `meta.storage` semantics, R-328, the mechanism the specs name for unwritten slots, then running `body` over them as
/// `numbers`; `std/arena`'s `Result`s unwrap with `!`, R-035, R-036, so it runs from P6.
fn over_pushed_slots(body: &str) -> String {
    program(&format!(
        "const arena := scope \"std/arena\";

const main := fn() {{
    let mut memory := arena.Arena.create(.{{ capacity_bytes = 4096 }})!;
    defer memory.destroy();
    let numbers := memory.push_uninitialized(s32, 4)!;
{body}}};
"
    ))
}

#[test]
fn r277_reading_an_unwritten_slot_traps_as_uninitialized() {
    let written = over_pushed_slots(
        "    numbers[1] = 4;
    digit_print(numbers[1]);
    let ended := putchar(10);
",
    );
    assert_prints(&source_run("r277_a_written_slot_reads", written.as_bytes()), "4\n");
    let unwritten = over_pushed_slots(
        "    numbers[1] = 4;
    let first := numbers[0];
    let written := write(1, \"after\\n\", 6);
",
    );
    assert_trap(&source_run("r277_an_unwritten_slot_traps", unwritten.as_bytes()), UNINITIALIZED_TRAP);
}

/// `bit_print`, writing 1 or 0 for a `b1` through `switch`, which reads a `b1` as it is; `if` reads one only through
/// the widening to `b8` of R-031, P2's.
const BIT_PRINT: &str = "const bit_print := fn(bit: b1) {
    switch bit {
        case true: { digit_print(1); };
        case false: { digit_print(0); };
    }
};

";

/// `meta.storage_literal` building a `b1[64]` of 64 `false`s, R-280.
fn bits_clear() -> String {
    let clear = vec!["false"; 64].join(", ");
    format!("meta.storage_literal(b1[64], .{{ items = meta.storage_literal(meta.storage(b1, 64), .{{ {clear} }}) }})")
}

#[test]
fn r277_a_bit_array_reads_back_what_was_written() {
    let clear = bits_clear();
    let source = program(&format!(
        "{BIT_PRINT}const main := fn() {{
    let mut flags: b1[64] = {clear};
    flags[0] = true;
    flags[63] = true;
    bit_print(flags[0]);
    bit_print(flags[1]);
    bit_print(flags[62]);
    bit_print(flags[63]);
    flags[0] = false;
    bit_print(flags[0]);
    bit_print(flags[63]);
    let ended := putchar(10);
}};
"
    ));
    let run = source_run("r277_a_bit_array_reads_back_what_was_written", source.as_bytes());
    assert_prints(&run, "100101\n");
}

/// A `b1[64]` is one `u64` word, slot `i` its bit `i`: C's `write` given the array's address writes its 8 bytes, and on
/// the little-endian targets the tests run on, `x86_64` and `aarch64`, bit 0 of the word is the low bit of its first
/// byte. Slots 1, 2, 3, 5 and 6 make the first byte `n`, slots 57 and 59 the last a newline; a slot a byte would
/// write `0` and `1` bytes instead, and bit 0 at the word's top would reverse each byte.
#[test]
fn r277_a_bit_array_packs_one_bit_a_slot_from_bit_0_of_its_first_word() {
    let clear = bits_clear();
    let set: String = [1, 2, 3, 5, 6, 57, 59].iter().map(|slot| format!("    flags[{slot}] = true;\n")).collect();
    let source = format!(
        "scope main;

@c_import const write: fn(descriptor: s32, bits: *b1[64], count: u64) -> s64;
const meta := scope \"std/meta\";

const main := fn() {{
    let mut flags: b1[64] = {clear};
{set}    let written := write(1, &flags, 8);
}};
"
    );
    let run = source_run("r277_a_bit_array_packs_one_bit_a_slot_from_bit_0_of_its_first_word", source.as_bytes());
    assert_prints(&run, "n\0\0\0\0\0\0\n");
}

/// The `-compiler_dump codegen` items of the one function holding a `trap` of kind `bounds`, in order:
/// `(opcode, text)`.
fn bounds_trapping_function(run: &ProgramRun) -> Vec<(String, String)> {
    let trapping: Vec<&str> = run
        .dumps
        .iter()
        .filter(|item| item["stage"] == "codegen" && item["opcode"] == "trap")
        .filter(|item| item["text"].as_str().is_some_and(|text| text.contains("bounds")))
        .filter_map(|item| item["function"].as_str())
        .collect();
    assert!(!trapping.is_empty(), "a function holds the bounds trap: {:?}", run.dumps);
    assert!(trapping.iter().all(|name| *name == trapping[0]), "one function traps with `bounds`: {trapping:?}");
    run.dumps
        .iter()
        .filter(|item| item["stage"] == "codegen" && item["function"] == trapping[0])
        .map(|item| {
            let field = |name: &str| item[name].as_str().unwrap_or_default().to_owned();
            (field("opcode"), field("text"))
        })
        .collect()
}

/// `0 <= i and i < count` over an `s32` index is one compare of two `u64`s before the trap, never two. Where the index
/// is extended, inline or in a callee such as `convert.checked`, is the lowering's choice, so only the compare is read.
#[test]
fn r278_the_bound_is_one_unsigned_compare_before_the_bounds_trap() {
    let source = program(
        "const at := fn(values: *s32[4], index: s32) -> s32 {
    return values[index];
};

const main := fn() {
    let values: s32[4] = numbers();
    digit_print(at(&values, 2));
    let ended := putchar(10);
};
",
    );
    let run = source_run_with(
        "r278_the_bound_is_one_unsigned_compare_before_the_bounds_trap",
        source.as_bytes(),
        &["-compiler_dump", "codegen"],
    );
    assert_prints(&run, "3\n");
    let items = bounds_trapping_function(&run);
    // Each value's type, from its defining line `%<n> = <opcode> <type> ...`.
    let types: BTreeMap<String, String> = items
        .iter()
        .filter_map(|(_, text)| {
            let (value, rest) = text.split_once(" = ")?;
            Some((value.to_owned(), rest.split_whitespace().nth(1)?.to_owned()))
        })
        .collect();
    let position = |wanted: &dyn Fn(&str) -> bool| -> Vec<usize> {
        items.iter().enumerate().filter(|(_, (opcode, _))| wanted(opcode)).map(|(index, _)| index).collect()
    };
    let compares = position(&|opcode| opcode.starts_with("compare_") || matches!(opcode, "equal" | "not_equal"));
    assert_eq!(compares.len(), 1, "one compare, never `0 <= i` beside `i < count`: {items:?}");
    let operands: Vec<&str> =
        items[compares[0]].1.rsplit_once(" b1 ").map_or("", |(_, operands)| operands).split(", ").collect();
    assert_eq!(operands.len(), 2, "the compare reads two values: {items:?}");
    for operand in &operands {
        let operand_type = types.get(*operand).map(String::as_str);
        assert_eq!(operand_type, Some("u64"), "the compare is unsigned, `{operand}` a `u64`: {items:?}");
    }
    let traps = position(&|opcode| opcode == "trap");
    assert!(compares[0] < traps[0], "compare, then trap: {items:?}");
}

/// The project of `r277_the_index_check_survives_checks_off`: `build.nl` turning the executable's checks off, R-121,
/// and a `main` whose false `assert` those checks remove before an index one past the end.
const CHECKS_OFF_BUILD: &str = "//! build.nl
scope build;

const .{ build } := scope \"std\";
const default := scope \"std/build/default\";

const main := fn(builder: *mut build.Builder) {
    default.line_read(builder);
    build.add_executable(builder, .{ name = \"indexing\", root = \"src/main.nl\", checks = .off });
};
";

const CHECKS_OFF_MAIN: &str = "scope main;

const io := scope \"std/io\";

const at := fn(values: Slice(*s32), index: s32) -> s32 {
    return values[index];
};

const main := fn() {
    let values: s32[4] = .{ 1, 2, 3, 4 };
    let inside := at(values[..], 3);
    assert inside == 0;
    io.println(\"inside\");
    let past := at(values[..], 4);
    io.println(\"after\");
};
";

/// `std`'s index check is `meta.trap(.bounds, ...)`, never `assert`, so a `release` build with `checks = .off`, which
/// `debug` ignores, removes the false `assert` and still traps one past the end; `build.nl` and `checks = .off` run
/// from P6.
#[test]
fn r277_the_index_check_survives_checks_off() {
    let run = project_run(
        "r277_the_index_check_survives_checks_off",
        &[("build.nl", CHECKS_OFF_BUILD), ("src/main.nl", CHECKS_OFF_MAIN)],
        &["release"],
    );
    assert_trap_after(&run, "inside\n", BOUNDS_TRAP);
}

/// `_` infers a length only in a type: `values[_]` in a body is a hole, R-216, which checks and traps with kind `hole`
/// where it is reached, from P7.
#[test]
fn r277_an_underscore_index_in_a_body_is_a_hole() {
    let source = program(
        "const main := fn() {
    let values: s32[4] = numbers();
    let element := values[_];
    let written := write(1, \"after\\n\", 6);
};
",
    );
    assert_trap(&source_run("r277_an_underscore_index_in_a_body_is_a_hole", source.as_bytes()), HOLE_TRAP);
}

/// Holds that `run` ended in the default crash handler with `kind`: status 101 and the one standard error line
/// `trap: <kind> at <path>:<line>:<column>`, the path the program's.
fn assert_trapped(run: &ProgramRun, kind: &str) {
    assert_eq!(run.code, EXIT_TRAP, "the trap ends the program with 101: {}", run.stderr);
    let lines: Vec<&str> = run.stderr.lines().collect();
    assert_eq!(lines.len(), 1, "one line on standard error: {:?}", run.stderr);
    let site = lines[0].strip_prefix(&format!("trap: {kind} at {}:", run.path)).unwrap_or_else(|| {
        panic!("the line names the kind `{kind}` and the program: {:?}", lines[0]);
    });
    let mut parts = site.splitn(2, ':');
    let number = |part: Option<&str>| {
        part.is_some_and(|text| !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
    };
    assert!(number(parts.next()) && number(parts.next()), "the site is path:line:column: {site}");
}

/// `nya <words> -format json` on the real platform: the exit code and every JSON event.
fn nya(words: &[&str]) -> (u8, Vec<serde_json::Value>) {
    let (platform, console) = platform_real_captured();
    let mut line = words.to_vec();
    line.extend(["-format", "json"]);
    let code = cli::run(&arguments(&line), &platform);
    (code, console_events(&console))
}

/// The stable symbol of each function `nya build -compiler_dump codegen -compiler_threads <threads>` generates from
/// `source`, written as the program `name`, once per dump event, in the order the events came.
fn codegen_dump(name: &str, source: &str, threads: u32) -> Vec<String> {
    let (platform, _) = platform_real_captured();
    let path = source_write(&platform, name, source.as_bytes());
    let threads = threads.to_string();
    let (code, events) = nya(&["build", &path, "-compiler_dump", "codegen", "-compiler_threads", &threads]);
    assert_eq!(code, 0, "`{name}` builds: {events:?}");
    events
        .iter()
        .filter(|event| event["event"] == "dump" && event["stage"] == "codegen")
        .filter_map(|event| event["function"].as_str().map(str::to_owned))
        .collect()
}

/// The set of stable symbols `codegen_dump` gives.
fn codegen_symbols(name: &str, source: &str, threads: u32) -> BTreeSet<String> {
    codegen_dump(name, source, threads).into_iter().collect()
}

/// The symbols of `symbols` that start with `prefix`.
fn symbols_starting(symbols: &BTreeSet<String>, prefix: &str) -> Vec<String> {
    symbols.iter().filter(|symbol| symbol.starts_with(prefix)).cloned().collect()
}

/// Writes each `(path, text)` of `files` under `PROGRAM_DIRECTORY/<name>` and returns the project's directory.
fn project_write(platform: &Platform, name: &str, files: &[(&str, &str)]) -> String {
    let project = Path::new(PROGRAM_DIRECTORY).join(name);
    for (path, text) in files {
        platform.files.write(&project.join(path), text.as_bytes()).expect("the project writes");
    }
    project.to_str().expect("the project's path is UTF-8").to_owned()
}

/// Runs the executable `out/bin/<name>` a build of `project` linked.
fn project_executable_run(platform: &Platform, project: &str, name: &str) -> ProcessOutput {
    let program = Path::new(project).join("out/bin").join(name);
    let command = ProcessCommand { program, arguments: Vec::new(), directory: None, environment: Vec::new() };
    platform.processes.run(&crate::process::core_limited(&command)).expect("the executable runs")
}

const R065_SOURCE: &str = r#"scope main;

const Stack := struct(T: type, capacity: u64) {
    count: u64;
};

const top := fn(stack: Stack(u32, 16)) -> u64 {
    return stack.count;
};

const repeat := fn($count: u64) -> u64 {
    return count;
};

const apply := fn($step: fn(value: u64) -> u64, value: u64) -> u64 {
    return step(value);
};

const main := fn() {
    const increment := fn(value: u64) -> u64 {
        return value + 1;
    };
    let stack: Stack(u32, 16) = .{ count = 3 };
    let three := top(stack);
    let four := repeat(4);
    let five := repeat(5);
    let six := apply(fn(value) value + 1, five);
    let seven := increment(six);
};
"#;

/// The symbols of `symbols` but the instances of `apply`, whose `$step` argument is a literal keyed by its source
/// location, R-071, R-289, so an edit that moves the literal may move them. Whether R-065's stability across builds
/// covers them is an open question to the designer, R-065 against R-289; they stay out until it is answered.
fn without_apply_instances(symbols: &BTreeSet<String>) -> BTreeSet<String> {
    symbols.iter().filter(|symbol| !symbol.starts_with("main.apply(")).cloned().collect()
}

#[test]
fn r065_instance_symbols_append_arguments_and_literals_are_named_by_their_holder() {
    let symbols = codegen_symbols("r065_symbols", R065_SOURCE, 1);
    assert_eq!(codegen_symbols("r065_symbols", R065_SOURCE, 1), symbols, "a second build gives the same symbols");
    assert_eq!(codegen_symbols("r065_symbols", R065_SOURCE, 8), symbols, "8 threads give the symbols of one");
    let tops = symbols_starting(&symbols, "main.top(main.Stack(u32, ");
    assert_eq!(tops.len(), 1, "a type instance is written with its arguments, `u32` first: {symbols:?}");
    let encoded = tops[0].strip_prefix("main.top(main.Stack(u32, ").and_then(|rest| rest.strip_suffix(")) -> u64"));
    assert!(
        encoded.is_some_and(|text| !text.is_empty() && !text.contains(", ")),
        "the instance's second argument, `16` by its canonical encoding, R-289, closes its two: {}",
        tops[0]
    );
    let repeats = symbols_starting(&symbols, "main.repeat(");
    assert_eq!(repeats.len(), 2, "each set of compile time arguments is its own instance and symbol: {symbols:?}");
    let literals: Vec<&String> =
        symbols.iter().filter(|symbol| symbol.contains("apply") && !symbol.starts_with("main.apply(")).collect();
    assert_eq!(literals.len(), 1, "the literal passed to `apply` is named after that call: {symbols:?}");
    assert!(!literals[0].contains(':'), "the literal's symbol holds no line or column: {}", literals[0]);
    let increments: Vec<&String> = symbols.iter().filter(|symbol| symbol.contains("increment")).collect();
    assert_eq!(increments.len(), 1, "the body's constant names its literal: {symbols:?}");
    let shifted = R065_SOURCE.replace("    let six := apply(", "\n    let six := apply(");
    assert_eq!(
        without_apply_instances(&codegen_symbols("r065_symbols_shifted", &shifted, 1)),
        without_apply_instances(&symbols),
        "a literal moved down one line keeps its symbol, named by the call and the constant that hold it"
    );
    let inserted =
        R065_SOURCE.replace("scope main;\n\n", "scope main;\n\nconst earlier := fn() -> u64 {\n    return 1;\n};\n\n");
    let mut moved = codegen_symbols("r065_symbols_moved", &inserted, 1);
    let earlier = symbols_starting(&moved, "main.earlier(");
    assert_eq!(earlier.len(), 1, "the inserted function is lowered: {moved:?}");
    moved.remove(&earlier[0]);
    assert_eq!(
        without_apply_instances(&moved),
        without_apply_instances(&symbols),
        "instance and literal symbols stay as they were when a declaration moves them down"
    );
}

#[test]
fn r051_each_set_of_compile_time_arguments_instantiates_the_declaration_once() {
    let source = r#"scope main;

const repeat := fn($count: u64) -> u64 {
    return count;
};

const main := fn() {
    let four := repeat(4);
    let again := repeat(4);
    let five := repeat(5);
};
"#;
    let dump = codegen_dump("r051_instances", source, 1);
    let repeats: Vec<&String> = dump.iter().filter(|symbol| symbol.starts_with("main.repeat(")).collect();
    assert_eq!(repeats.len(), 2, "two sets of compile time arguments, two emitted instances: {dump:?}");
    assert_ne!(repeats[0], repeats[1], "each instance is emitted exactly once, under its own symbol: {dump:?}");
}

#[test]
fn r085_instances_shared_by_layout_unless_resolution_differs() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Texture := struct {};
const Mesh := struct {};

const Id := struct(T: type) {
    index: u32;
};

const Width := distinct u32;
const Height := distinct u32;
const Fnv := distinct u32;
const Crc := distinct u32;

const Fnv.hash := fn(value: Fnv) -> u64 {
    return 1;
};

const Crc.hash := fn(value: Crc) -> u64 {
    return 2;
};

const index_of := fn(id: Id($T)) -> u32 {
    return id.index;
};

const keep := fn(value: $T) -> T {
    return value;
};

const digest := fn(value: $T) -> u64 {
    return value.hash();
};

const named := fn(value: $T) -> String {
    return meta.type_info(T).name;
};

const Low := struct {
    level: u32 = 1;
};

const High := struct {
    level: u32 = 2;
};

const fresh := fn(value: $T) -> T {
    return meta.default(T);
};

const main := fn() {
    let texture: Id(Texture) = .{ index = 1 };
    let mesh: Id(Mesh) = .{ index = 2 };
    let first := index_of(texture);
    let second := index_of(mesh);
    let width := keep(Width.(3));
    let height := keep(Height.(4));
    let fnv := digest(Fnv.(7));
    let crc := digest(Crc.(7));
    let width_name := named(Width.(3));
    let height_name := named(Height.(4));
    let low := fresh(Low.{ level = 5 });
    let high := fresh(High.{ level = 5 });
};
"#;
    let symbols = codegen_symbols("r085_instances", source, 1);
    let counts: Vec<(&str, usize)> = ["main.index_of(", "main.keep(", "main.digest(", "main.named(", "main.fresh("]
        .into_iter()
        .map(|prefix| (prefix, symbols_starting(&symbols, prefix).len()))
        .collect();
    assert_eq!(
        counts,
        vec![("main.index_of(", 1), ("main.keep(", 1), ("main.digest(", 2), ("main.named(", 2), ("main.fresh(", 2)],
        "phantom arguments and equal layouts share a body; different `hash` attachments, a `meta.type_info(T).name` \
         read and different defaults resolved through `T` never do: {symbols:?}"
    );
}

/// The slots of a table of 8 with linear probing after `keys` are placed in order, each at `hash(key) % 8` or the
/// next free slot: the layout the program below prints, `-` for a free slot.
fn table_layout(keys: &[u64], hash: fn(u64) -> u64) -> String {
    let mut slots: [Option<u64>; 8] = [None; 8];
    for key in keys {
        let mut slot = (hash(*key) % 8) as usize;
        while slots[slot].is_some() {
            slot = (slot + 1) % 8;
        }
        slots[slot] = Some(*key);
    }
    let mut line: String = slots.iter().map(|slot| slot.map_or("- ".to_owned(), |key| format!("{key} "))).collect();
    line.push('\n');
    line
}

#[test]
fn r085_two_hash_attachments_over_one_layout_give_two_table_layouts_per_seed() {
    let test = SeededTest::new(
        "backend",
        "lower::r085_two_hash_attachments_over_one_layout_give_two_table_layouts_per_seed",
        32,
    );
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let (keys, fnv, crc) = loop {
            let mut keys: Vec<u64> = Vec::new();
            while keys.len() < 5 {
                let key = random.below(1000);
                if !keys.contains(&key) {
                    keys.push(key);
                }
            }
            let fnv = table_layout(&keys, |key| key * 3);
            let crc = table_layout(&keys, |key| key * 3 + 1);
            if fnv != crc {
                break (keys, fnv, crc);
            }
        };
        let places: String = keys
            .iter()
            .map(|key| format!("    table_place(&mut fnv, {key});\n    table_place(&mut crc, {key});\n"))
            .collect();
        let source = format!(
            r#"scope main;

const Fnv := distinct u64;
const Crc := distinct u64;

const Fnv.hash := fn(key: Fnv) -> u64 {{
    return u64.(key) * 3;
}};

const Crc.hash := fn(key: Crc) -> u64 {{
    return u64.(key) * 3 + 1;
}};

const Fnv.raw := fn(key: Fnv) -> u64 {{
    return u64.(key);
}};

const Crc.raw := fn(key: Crc) -> u64 {{
    return u64.(key);
}};

const Table := struct(K: type) {{
    keys: K[8];
    used: b8[8];
}};

const table_place := fn(table: *mut Table($K), key: K) {{
    let mut slot := key.hash() % 8;
    while table.used[slot] limit iterations 8 {{
        slot = (slot + 1) % 8;
    }}
    table.keys[slot] = key;
    table.used[slot] = true;
}};

const table_put := fn(table: *Table($K)) {{
    let slots: u64 = 8;
    for slot in 0..slots {{
        if table.used[slot] {{
            decimal_put(table.keys[slot].raw());
        }} else {{
            byte_put(45);
        }}
        byte_put(32);
    }}
    byte_put(10);
}};

const main := fn() {{
    let mut fnv: Table(Fnv) = .{{ keys = .{{}}, used = .{{}} }};
    let mut crc: Table(Crc) = .{{ keys = .{{}}, used = .{{}} }};
{places}    table_put(&fnv);
    table_put(&crc);
}};
"#
        );
        let (code, stdout) = program_run(&format!("r085_layouts_{}", seed.0), &source);
        if code != 0 || stdout != format!("{fnv}{crc}") {
            return Err(format!("keys {keys:?}: exit {code}, printed {stdout:?}, the model {fnv:?} then {crc:?}"));
        }
        Ok(())
    });
}

/// An expression over a generic function's three parameters, `first`, `second` and `third`, of one type `T`.
enum Expression {
    Parameter(usize),
    Literal(u64),
    Add(Box<Expression>, Box<Expression>),
    Multiply(Box<Expression>, Box<Expression>),
}

const PARAMETER_NAMES: [&str; 3] = ["first", "second", "third"];

impl Expression {
    /// A random expression at most `depth` operators deep, its leaves the parameters and the literals 1 to 3.
    fn generate(random: &mut Random, depth: u32) -> Self {
        match (depth, random.below(4)) {
            (0, _) | (_, 0) => match random.below(2) {
                0 => Self::Parameter(random.below(3) as usize),
                _ => Self::Literal(1 + random.below(3)),
            },
            (_, 1) => {
                Self::Multiply(Box::new(Self::generate(random, depth - 1)), Box::new(Self::generate(random, depth - 1)))
            }
            _ => Self::Add(Box::new(Self::generate(random, depth - 1)), Box::new(Self::generate(random, depth - 1))),
        }
    }

    fn text(&self) -> String {
        match self {
            Self::Parameter(index) => PARAMETER_NAMES[*index].to_owned(),
            Self::Literal(value) => value.to_string(),
            Self::Add(left, right) => format!("({} + {})", left.text(), right.text()),
            Self::Multiply(left, right) => format!("({} * {})", left.text(), right.text()),
        }
    }

    fn value(&self, parameters: [u64; 3]) -> u64 {
        match self {
            Self::Parameter(index) => parameters[*index],
            Self::Literal(value) => *value,
            Self::Add(left, right) => left.value(parameters) + right.value(parameters),
            Self::Multiply(left, right) => left.value(parameters) * right.value(parameters),
        }
    }
}

/// The types the generic functions are instantiated over, and how each value widens to the `u64` `decimal_put` takes.
const INSTANCE_TYPES: [(&str, &str); 5] =
    [("u8", "u64.({})"), ("u16", "u64.({})"), ("u32", "u64.({})"), ("u64", "{}"), ("Gram", "u64.(u32.({}))")];

#[test]
fn r085_interpreter_and_llvm_agree_over_generated_generic_code() {
    let test = SeededTest::new("backend", "lower::r085_interpreter_and_llvm_agree_over_generated_generic_code", 32);
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let mut functions = Vec::new();
        while functions.len() < 3 {
            let expression = Expression::generate(&mut random, 3);
            if expression.value([3, 3, 3]) <= u64::from(u8::MAX) {
                functions.push(expression);
            }
        }
        let mut source = "scope main;\n\nconst Gram := distinct u32;\n".to_owned();
        for (index, expression) in functions.iter().enumerate() {
            source.push_str(&format!(
                "\nconst generic_{index} := fn(first: $T, second: T, third: T) -> T {{\n    return {};\n}};\n",
                expression.text()
            ));
        }
        let mut constants = String::new();
        let mut body = String::new();
        let mut expected = String::new();
        for instance in 0..8 {
            let function = random.below(3) as usize;
            let (type_name, widen) = INSTANCE_TYPES[random.below(INSTANCE_TYPES.len() as u64) as usize];
            let parameters = [random.below(4), random.below(4), random.below(4)];
            let [first, second, third] = parameters;
            constants.push_str(&format!(
                "const COMPILED_{instance}: {type_name} = generic_{function}({type_name}.({first}), {second}, {third});\n"
            ));
            body.push_str(&format!(
                "    let first_{instance}: {type_name} = {first};\n    let ran_{instance} := generic_{function}(first_{instance}, {second}, {third});\n    decimal_put({});\n    byte_put(32);\n    decimal_put({});\n    byte_put(10);\n",
                widen.replace("{}", &format!("COMPILED_{instance}")),
                widen.replace("{}", &format!("ran_{instance}")),
            ));
            let value = functions[function].value(parameters);
            expected.push_str(&format!("{value} {value}\n"));
        }
        source.push_str(&format!("\n{constants}\nconst main := fn() {{\n{body}}};\n"));
        let (code, stdout) = program_run(&format!("r085_differential_{}", seed.0), &source);
        if code != 0 || stdout != expected {
            return Err(format!(
                "each line is the interpreted constant and the LLVM-built call: exit {code}, printed {stdout:?}, the \
                 model {expected:?}, the program {source}"
            ));
        }
        Ok(())
    });
}

#[test]
fn r084_resolution_in_a_shaped_body_is_final() {
    let source = r#"scope main;

const describe := fn(value: $T) -> u64
requires T: Formattable
{
    return 1;
};

const describe := fn(value: u8) -> u64 {
    return 2;
};

const show := fn(value: $T) -> u64
requires T: Formattable
{
    return describe(value);
};

const main := fn() {
    decimal_put(show(u8.(5)));
    byte_put(32);
    decimal_put(describe(u8.(5)));
    byte_put(10);
};
"#;
    let (code, stdout) = program_run("r084_final_resolution", source);
    assert_eq!(
        (code, stdout.as_str()),
        (0, "1 2\n"),
        "`describe(value)` in `show` resolved once to the generic overload, never to `describe(u8)` for the `u8` \
         instance, which a direct call picks"
    );
}

#[test]
fn r067_limit_calls_traps_on_the_call_past_its_bound() {
    let source = r#"scope main;

const io := scope "std/io";

const setup := fn() -> u32
limit calls 1
{
    return 7;
};

const main := fn() {
    let first := setup();
    io.println("once");
    let second := setup();
    io.println("twice");
};
"#;
    let run = source_run("r067_limit_calls", source.as_bytes());
    assert_eq!(run.stdout, "once\n", "the first call runs, the second traps: {}", run.stderr);
    assert_trapped(&run, "limit");
}

#[test]
fn r067_limit_depth_traps_naming_the_entry() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

@c_import const abs: fn(value: s32) -> s32;
@c_import const exit: fn(status: s32) -> noreturn;

@crash_handler
const crashed := fn(trap: *meta.Trap) -> noreturn {
    io.println(trap.message);
    exit(101);
};

const descend := fn(remaining: s32) -> s32
limit depth 3
{
    if remaining == 0 {
        return 0;
    }
    return descend(remaining - 1) + 1;
};

const main := fn() {
    let three := descend(abs(-2));
    io.println("three live calls");
    let four := descend(abs(-3));
    io.println("unreachable");
};
"#;
    let run = source_run("r067_limit_depth", source.as_bytes());
    assert_eq!(run.code, EXIT_TRAP, "the fourth live call traps: {}", run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "the bound held once, then the handler printed the message: {:?}", run.stdout);
    assert_eq!(lines[0], "three live calls");
    assert!(lines[1].contains("limit depth 3"), "the trap names the entry: {:?}", lines[1]);
}

const R067_ITERATIONS: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

@c_import const abs: fn(value: s32) -> s32;
@c_import const exit: fn(status: s32) -> noreturn;

@crash_handler
const crashed := fn(trap: *meta.Trap) -> noreturn {
    io.println(trap.message);
    exit(101);
};

const rounds := fn(count: s32) -> s32 {
    let mut done: s32 = 0;
    while done < count limit iterations 3 {
        done += 1;
        if done == 4 {
            continue;
        }
    }
    return done;
};

const main := fn() {
    let three := rounds(abs(-3));
    io.println("three rounds");
    let four := rounds(abs(-4));
    io.println("unreachable");
};
"#;

#[test]
fn r067_limit_iterations_counts_back_edges_and_continue_and_traps_at_the_next() {
    let run = source_run("r067_limit_iterations", R067_ITERATIONS.as_bytes());
    assert_eq!(run.code, EXIT_TRAP, "the fourth back edge, a `continue`, traps: {}", run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "a body run 3 times passed, then the handler printed the message: {:?}", run.stdout);
    assert_eq!(lines[0], "three rounds");
    assert!(lines[1].contains("limit iterations 3"), "the trap names the entry: {:?}", lines[1]);
    let handler_start = R067_ITERATIONS.find("@crash_handler").expect("the program has a handler");
    let handler_end = R067_ITERATIONS.find("const rounds").expect("the program has `rounds`");
    let default_handled = format!("{}{}", &R067_ITERATIONS[..handler_start], &R067_ITERATIONS[handler_end..]);
    let run = source_run("r067_limit_iterations_default", default_handled.as_bytes());
    assert_eq!(run.stdout, "three rounds\n", "the default handler prints to standard error alone: {}", run.stderr);
    assert_trapped(&run, "limit");
}

#[test]
fn r154_predicate_checked_at_run_time_and_on_inherited_results() {
    let source = r#"scope main;

const io := scope "std/io";
const convert := scope "std/convert";

@c_import const abs: fn(value: s32) -> s32;

const Score := distinct s32 requires value <= 10;

const main := fn() {
    switch convert.checked(Score, abs(-11)) {
        case .some(score): { io.println("some"); };
        case .none: { io.println("none"); };
    }
    let six := Score.(abs(-6));
    let seven := Score.(abs(-7));
    io.println("six and seven");
    let sum := six + seven;
    io.println("unreachable");
};
"#;
    let run = source_run("r154_predicate", source.as_bytes());
    assert_eq!(
        run.stdout, "none\nsix and seven\n",
        "a checked conversion gives `.none`, and the inherited `+` checks its bare result: {}",
        run.stderr
    );
    assert_trapped(&run, "predicate");
}

#[test]
fn r154_inherited_function_returning_an_option_gives_none_never_a_trap() {
    let source = r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const Raw := distinct s32;

const Raw.doubled := fn(raw: Raw) -> ?Raw {
    return .some(raw + raw);
};

const Score := distinct Raw requires value <= 10;

const main := fn() {
    let four := Score.(Raw.(abs(-4)));
    let six := Score.(Raw.(abs(-6)));
    switch four.doubled() {
        case .some(eight): { io.println("some"); };
        case .none: { io.println("none"); };
    }
    switch six.doubled() {
        case .some(twelve): { io.println("some"); };
        case .none: { io.println("none"); };
    }
};
"#;
    let run = source_run("r154_inherited_option", source.as_bytes());
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (0, "some\nnone\n", ""),
        "`doubled` over a `Score` returns `?Score`, `.none` where the predicate rejects twelve"
    );
}

#[test]
fn r154_inherited_function_returning_a_result_gives_the_predicate_error_never_a_trap() {
    let source = r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const Raw := distinct s32;

const Raw.checked_double := fn(raw: Raw) -> Result(Raw, union { negative; }) {
    if s32.(raw) < 0 {
        return .error(.negative);
    }
    return raw + raw;
};

const Score := distinct Raw requires value <= 10;

const report := fn(doubled: Result(Score, union { negative; predicate; })) {
    switch doubled {
        case .value(score): { io.println("value"); };
        case .error(.negative): { io.println("negative"); };
        case .error(.predicate): { io.println("predicate"); };
    }
};

const main := fn() {
    let four := Score.(Raw.(abs(-4)));
    let six := Score.(Raw.(abs(-6)));
    report(four.checked_double());
    report(six.checked_double());
};
"#;
    let run = source_run("r154_inherited_result", source.as_bytes());
    assert_eq!(
        (run.code, run.stdout.as_str(), run.stderr.as_str()),
        (0, "value\npredicate\n", ""),
        "`checked_double` over a `Score` returns `.error(.predicate)` where the predicate rejects twelve, its error \
         union widened by `predicate`, which a `switch` names"
    );
}

#[test]
fn r240_struct_clause_checked_at_statement_end_and_call_return() {
    let source = r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const Stock := struct {
    count: s32;
    capacity: s32;
} requires count <= capacity;

const restock := fn(stock: *mut Stock, amount: s32) {
    stock.count = stock.count + amount;
};

const main := fn() {
    let mut stock: Stock = .{ count = 1, capacity = 4 };
    {
        stock.count = abs(-9);
        stock.count = abs(-2);
    }
    io.println("the block kept the clause");
    restock(&mut stock, abs(-1));
    io.println("the call kept the clause");
    restock(&mut stock, abs(-5));
    io.println("unreachable");
};
"#;
    let run = source_run("r240_struct_clause", source.as_bytes());
    assert_eq!(
        run.stdout, "the block kept the clause\nthe call kept the clause\n",
        "a clause broken inside a block and mended by its end holds: {}",
        run.stderr
    );
    assert_trapped(&run, "predicate");
}

#[test]
fn r240_variable_clause_checked_after_every_assignment() {
    let source = r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const main := fn() {
    let mut health: s32 = 100 requires health <= 100;
    health = abs(-50);
    io.println("fifty");
    health = abs(-150);
    io.println("unreachable");
};
"#;
    let run = source_run("r240_variable_clause", source.as_bytes());
    assert_eq!(run.stdout, "fifty\n", "the assignment past the clause traps: {}", run.stderr);
    assert_trapped(&run, "predicate");
}

#[test]
fn r240_struct_clause_checked_at_the_end_of_a_plain_statement() {
    let source = r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const Stock := struct {
    count: s32;
    capacity: s32;
} requires count <= capacity;

const main := fn() {
    let mut stock: Stock = .{ count = 1, capacity = 4 };
    stock.count = abs(-3);
    io.println("three kept the clause");
    stock.count = abs(-9);
    io.println("unreachable");
};
"#;
    let run = source_run("r240_struct_statement", source.as_bytes());
    assert_eq!(
        run.stdout, "three kept the clause\n",
        "the outermost statement that breaks the clause traps at its end: {}",
        run.stderr
    );
    assert_trapped(&run, "predicate");
}

#[test]
fn r240_named_return_defaults_and_mut_borrowed_variables_are_checked() {
    let cases = [
        (
            "r240_named_return",
            r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const doubled := fn(amount: s32) -> total: s32
requires total < 10
{
    return amount + amount;
};

const main := fn() {
    let six := doubled(abs(-3));
    io.println("six");
    let twelve := doubled(abs(-6));
    io.println("unreachable");
};
"#,
            "six\n",
            "the entry naming the return is checked at the `return`",
        ),
        (
            "r240_entry_after_defaults",
            r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const spend := fn(amount: s32, budget: s32 = abs(-20)) -> s32
requires budget <= 10
{
    return budget - amount;
};

const main := fn() {
    let four := spend(1, abs(-5));
    io.println("given budget");
    let nineteen := spend(1);
    io.println("unreachable");
};
"#,
            "given budget\n",
            "the entry is checked at entry after the default fills `budget`",
        ),
        (
            "r240_variable_call_return",
            r#"scope main;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const heal := fn(target: *mut s32, amount: s32) {
    *target = amount;
};

const main := fn() {
    let mut health: s32 = 100 requires health <= 100;
    heal(&mut health, abs(-50));
    io.println("fifty");
    heal(&mut health, abs(-150));
    io.println("unreachable");
};
"#,
            "fifty\n",
            "a variable's clause is checked when the call its `&mut` went to returns",
        ),
    ];
    for (name, source, printed, clause) in cases {
        let run = source_run(name, source.as_bytes());
        assert_eq!(run.stdout, printed, "{clause}: {}", run.stderr);
        assert_trapped(&run, "predicate");
    }
}

#[test]
fn r240_failed_entry_names_the_first_failing_entry_in_written_order() {
    let source = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

@c_import const abs: fn(value: s32) -> s32;
@c_import const exit: fn(status: s32) -> noreturn;

@crash_handler
const crashed := fn(trap: *meta.Trap) -> noreturn {
    io.println(trap.message);
    exit(101);
};

const between := fn(low: s32, high: s32) -> s32
requires low <= high and high < 100
{
    return high - low;
};

const main := fn() {
    let fine := between(1, abs(-5));
    io.println("entered");
    let broken := between(abs(-200), abs(-150));
    io.println("unreachable");
};
"#;
    let run = source_run("r240_entry_order", source.as_bytes());
    assert_eq!(run.code, EXIT_TRAP, "the failed entry traps: {}", run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "one passing call, then the handler printed the message: {:?}", run.stdout);
    assert_eq!(lines[0], "entered");
    let message = lines[1];
    assert!(
        message.contains("low <= high") && !message.contains("high < 100"),
        "the first entry in written order is named alone: {message}"
    );
    assert!(
        message.contains("200") && message.contains("150"),
        "the message prints the values the entry reads: {message}"
    );
}

const R240_OVERFLOWING_ENTRY: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

@c_import const abs: fn(value: s32) -> s32;
@c_import const exit: fn(status: s32) -> noreturn;

@crash_handler
const crashed := fn(trap: *meta.Trap) -> noreturn {
    io.println(trap.message);
    exit(101);
};

const bounded := fn(first: s32, second: s32, ceiling: s32) -> s32
requires first + second < ceiling
{
    return ceiling - first - second;
};

const main := fn() {
    let fine := bounded(abs(-1), abs(-2), 10);
    io.println("entered");
    let broken := bounded(abs(-2000000000), abs(-2000000000), 10);
    io.println("unreachable");
};
"#;

#[test]
fn r240_trap_inside_an_entry_is_a_predicate_with_its_kind_as_cause() {
    let run = source_run("r240_entry_overflow", R240_OVERFLOWING_ENTRY.as_bytes());
    assert_eq!(run.code, EXIT_TRAP, "the overflowing entry traps: {}", run.stderr);
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "one passing call, then the handler printed the message: {:?}", run.stdout);
    assert_eq!(lines[0], "entered");
    assert!(
        lines[1].contains("first + second < ceiling") && lines[1].contains("overflow"),
        "the message names the entry and the overflow that caused it: {:?}",
        lines[1]
    );
    let handler_start = R240_OVERFLOWING_ENTRY.find("@crash_handler").expect("the program has a handler");
    let handler_end = R240_OVERFLOWING_ENTRY.find("const bounded").expect("the program has `bounded`");
    let default_handled =
        format!("{}{}", &R240_OVERFLOWING_ENTRY[..handler_start], &R240_OVERFLOWING_ENTRY[handler_end..]);
    let run = source_run("r240_entry_overflow_default", default_handled.as_bytes());
    assert_eq!(run.stdout, "entered\n", "the default handler prints to standard error alone: {}", run.stderr);
    assert_trapped(&run, "predicate");
}

#[test]
fn r240_checks_off_removes_clauses_but_not_a_distinct_predicate() {
    let platform = Platform::real();
    let files: [(&str, &str); 5] = [
        (
            "build.nl",
            r#"scope build;

const .{ build } := scope "std";
const default := scope "std/build/default";

const main := fn(builder: *mut build.Builder) {
    default.line_read(builder);
    build.add_executable(builder, .{ name = "variable", root = "src/variable.nl", checks = .off });
    build.add_executable(builder, .{ name = "score", root = "src/score.nl", checks = .off });
    build.add_executable(builder, .{ name = "modules", root = "src/modules.nl", checks_off = .{ "src/hot" } });
};
"#,
        ),
        (
            "src/variable.nl",
            r#"scope variable;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const main := fn() {
    let mut health: s32 = 100 requires health <= 100;
    health = abs(-150);
    assert health <= 100;
    io.println("past the clause and the assert");
};
"#,
        ),
        (
            "src/score.nl",
            r#"scope score;

const io := scope "std/io";

@c_import const abs: fn(value: s32) -> s32;

const Score := distinct s32 requires value <= 10;

const main := fn() {
    let score := Score.(abs(-11));
    io.println("unreachable");
};
"#,
        ),
        (
            "src/modules.nl",
            r#"scope modules;

const io := scope "std/io";
const hot := scope "src/hot";

@c_import const abs: fn(value: s32) -> s32;

const main := fn() {
    hot.overfill(abs(-150));
    io.println("the hot module kept no clause");
    let mut health: s32 = 100 requires health <= 100;
    health = abs(-150);
    io.println("unreachable");
};
"#,
        ),
        (
            "src/hot.nl",
            r#"scope hot;

pub const overfill := fn(amount: s32) {
    let mut health: s32 = 100 requires health <= 100;
    health = amount;
};
"#,
        ),
    ];
    let project = project_write(&platform, "r240_checks_off", &files);
    let (code, events) = nya(&["build", &project, "release"]);
    assert_eq!(code, 0, "the release build passes: {events:?}");
    let variable = project_executable_run(&platform, &project, "variable");
    assert_eq!(
        (variable.code, String::from_utf8_lossy(&variable.stdout).into_owned()),
        (Some(0), "past the clause and the assert\n".to_owned()),
        "`checks = .off` removes the variable's clause and the `assert` in release"
    );
    let score = project_executable_run(&platform, &project, "score");
    assert_eq!(score.code, Some(i32::from(EXIT_TRAP)), "a distinct type's predicate stays on");
    assert!(
        String::from_utf8_lossy(&score.stderr).starts_with("trap: predicate at "),
        "the predicate traps with its kind: {:?}",
        String::from_utf8_lossy(&score.stderr)
    );
    let modules = project_executable_run(&platform, &project, "modules");
    assert_eq!(
        (modules.code, String::from_utf8_lossy(&modules.stdout).into_owned()),
        (Some(i32::from(EXIT_TRAP)), "the hot module kept no clause\n".to_owned()),
        "`checks_off = .{{ \"src/hot\" }}` removes that module's clauses and keeps the root's"
    );
    assert!(
        String::from_utf8_lossy(&modules.stderr).starts_with("trap: predicate at "),
        "the root's clause traps: {:?}",
        String::from_utf8_lossy(&modules.stderr)
    );
    let (code, events) = nya(&["build", &project, "debug"]);
    assert_eq!(code, 0, "the debug build passes: {events:?}");
    let variable = project_executable_run(&platform, &project, "variable");
    assert_eq!(variable.code, Some(i32::from(EXIT_TRAP)), "a debug build ignores `checks = .off`");
    assert!(
        String::from_utf8_lossy(&variable.stderr).starts_with("trap: predicate at "),
        "the variable's clause traps in debug: {:?}",
        String::from_utf8_lossy(&variable.stderr)
    );
}

#[test]
fn r240_type_and_scope_parameter_clauses_hold_under_checks_off() {
    let platform = Platform::real();
    let root = r#"scope main;

const job := scope "src/job"(.{ workers_max = 0 });

const Ring := struct(T: type, capacity: u64) {
    count: u64;
} requires capacity > 0;

const main := fn() {
    let ring: Ring(u32, 0) = .{ count = 0 };
    let workers := job.workers();
};
"#;
    let files: [(&str, &str); 3] = [
        (
            "build.nl",
            r#"scope build;

const .{ build } := scope "std";
const default := scope "std/build/default";

const main := fn(builder: *mut build.Builder) {
    default.line_read(builder);
    build.add_executable(builder, .{ name = "parameters", root = "src/main.nl", checks = .off });
};
"#,
        ),
        ("src/main.nl", root),
        (
            "src/job.nl",
            "scope job(workers_max: u64 = 8) requires workers_max > 0;\n\npub const workers := fn() -> u64 {\n    return workers_max;\n};\n",
        ),
    ];
    let project = project_write(&platform, "r240_parameter_clauses", &files);
    let (code, events) = nya(&["build", &project, "release"]);
    let mut lines: Vec<(Option<&str>, Option<u64>)> = events
        .iter()
        .filter(|event| event["event"] == "diagnostic")
        .map(|event| (event["severity"].as_str(), event["spans"][0]["line"].as_u64()))
        .collect();
    lines.sort();
    let line_of = |needle: &str| root.lines().position(|line| line.contains(needle)).map(|index| index as u64 + 1);
    assert_eq!(
        (code, lines),
        (1, vec![(Some("error"), line_of("const job")), (Some("error"), line_of("let ring"))]),
        "clauses over a type's and a scope's parameters fail the build whatever `checks` says: {events:?}"
    );
}

const ROOT_PATH: &str = "/project/main.nl";

const HELLO: &[u8] = include_bytes!("../../examples/hello/main.nl");

/// A database holding `source` at `ROOT_PATH` and the files of the checkout's `lib/` it reaches at `/toolchain`.
fn database_with(source: &[u8]) -> Database {
    database_for(source, Target::assumed())
}

/// `database_with` of a program built for `target`.
fn database_for(source: &[u8], target: &'static Target) -> Database {
    let reached = std_reached(&[source]);
    let (mut paths, mut texts): (Vec<PathBuf>, Vec<SourceText>) = reached
        .iter()
        .map(|(path, text)| (Path::new("/toolchain").join(path), SourceText::read(text.to_vec())))
        .unzip();
    paths.push(PathBuf::from(ROOT_PATH));
    texts.push(SourceText::read(source.to_vec()));
    let library = Library::of_scopes("/toolchain", &["engine", "std"]).for_target(target);
    let layout = Layout { library, project: PathBuf::from("/project") };
    let mut database = Database::new(layout, 1, backend::lower::spirv_compile);
    database.code_hasher_install(function_hash);
    database.apply_edit(&paths, texts);
    database
}

/// Every function of every file lowered into one module, its entry the root file's `main`, and each slot of their
/// frames held to what the paths through them read.
fn program_module(database: &Database, name: &str) -> backend::ir::Module {
    let mut inputs = Vec::new();
    let mut entry = None;
    assert_eq!(database.phase_awaited(), None, "every body lowers");
    for &file in database.files() {
        let path = database.path(file);
        let diagnostics = database.file_diagnostics(file);
        assert!(diagnostics.is_empty(), "{} parses clean: {diagnostics:?}", path.display());
        assert!(database.file_check_diagnostics(file).is_empty(), "{} checks clean", path.display());
        for declaration in database.declarations(file) {
            let Some(input) = database.function_input(declaration) else { continue };
            if database.path(file) == Path::new(ROOT_PATH) && database.declaration_key(declaration).name == "main" {
                entry = Some(inputs.len() as u32);
            }
            inputs.push(input);
        }
    }
    let module = module_lower(name, &inputs, entry);
    crate::ir::frame::frames_hold(&module.functions, &mut Random::from_seed(Seed(0)));
    module
}

/// The `function_code` hash of the root file's declaration `name`.
fn root_hash(database: &Database, name: &str) -> Option<u128> {
    let root = database.file(Path::new(ROOT_PATH))?;
    let declaration = *database
        .file_summary(root)
        .declarations
        .iter()
        .find(|&&declaration| database.declaration_key(declaration).name == name)?;
    database.function_code(declaration)
}

#[test]
fn hello_lowers_verifies_and_prints_hello() {
    let module = program_module(&database_with(HELLO), "lower_hello");
    assert_eq!(module_verify(&module), Ok(()));
    let output = module_run(module);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, HELLO_OUTPUT);
}

#[test]
fn print_writes_its_text_with_no_newline_and_println_ends_the_line() {
    let source = b"scope main;\n\nconst io := scope \"std/io\";\n\n\
        const main := fn() {\n    io.print(\"a\");\n    io.print(\"b\");\n    io.println(\"c\");\n};\n";
    let module = program_module(&database_with(source), "lower_print");
    assert_eq!(module_verify(&module), Ok(()));
    let output = module_run(module);
    assert_eq!(output.code, Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    assert_eq!(output.stdout, b"abc\n");
}

/// A name of an import that does not parse is the error type without a diagnostic, so each function here checks clean.
#[test]
fn a_function_over_the_silent_error_type_does_not_lower() {
    let source = b"scope main;\n\nconst other := scope \"other\";\n\n\
        const Holder := struct { value: other.Missing; };\n\n\
        const takes := fn(value: other.Missing) {};\n\nconst gives := fn() -> other.Missing {\n    return 1;\n};\n\n\
        const holds := fn(holder: Holder) {};\n\nconst calls := fn() {\n    takes(1);\n};\n\n\
        const sound := fn() {};\n";
    let mut database = database_with(source);
    let broken = SourceText::read(b"scope other;\n\npub const Missing := ;\n".to_vec());
    database.apply_edit(&[PathBuf::from("/project/other.nl")], vec![broken]);
    let root = database.file(Path::new(ROOT_PATH)).expect("the root is loaded");
    assert_eq!(database.file_diagnostics(root).as_ref(), &Vec::new());
    assert_eq!(database.file_check_diagnostics(root), Vec::new());
    for name in ["takes", "gives", "holds", "calls"] {
        assert_eq!(root_hash(&database, name), None, "{name} touches the error type");
    }
    assert!(root_hash(&database, "sound").is_some(), "sound touches no error type");
}

#[test]
fn function_hash_holds_across_moved_lines_and_changes_with_the_body() {
    let source = "scope main;\n\nconst f := fn(value: u32) -> u32 {\n    return value + 1;\n};\n";
    let hash = root_hash(&database_with(source.as_bytes()), "f");
    assert!(hash.is_some(), "f lowers");
    let moved = source.replacen("scope main;\n", "scope main;\n\nconst g := 3;\n", 1);
    assert_eq!(root_hash(&database_with(moved.as_bytes()), "f"), hash, "moving the lines keeps the hash");
    let changed = source.replacen("+ 1", "+ 2", 1);
    assert_ne!(root_hash(&database_with(changed.as_bytes()), "f"), hash, "a changed body changes the hash");
}

#[test]
fn r122_padded_names_link_and_lower_as_the_joined_ones() {
    let joined = "scope main;\n\n@c_import(.{ library = \"c\" })\nconst exit: fn(status: s32) -> noreturn;\n\nconst Point \
                  := struct { x_1: s32; };\n\nconst Point.add_up := fn(point: Point, by: s32) -> s32 {\n    return \
                  point.x_1 + by;\n};\n\nconst main := fn() {\n    let point := Point.{ x_1 = 3 };\n    \
                  exit(point.add_up(4));\n};\n";
    let padded = joined
        .replace("const exit", "const ex\\  it")
        .replace("struct { x_1", "struct { x\\   _1")
        .replace("Point.add_up", "Po\\ int.add\\   _up")
        .replace("point.x_1", "poi\\ nt.x\\ _1");
    let [joined, padded] = [joined, &padded].map(|source| program_module(&database_with(source.as_bytes()), "padded"));
    let symbols = |module: &backend::ir::Module| -> Vec<String> {
        module.functions.iter().map(|function| module.symbols.text(function.symbol)).collect()
    };
    assert_eq!(symbols(&padded), symbols(&joined));
    // A trap's place counts the padding before it.
    let streams = |module: &backend::ir::Module| -> Vec<Vec<u8>> {
        let placeless = module.functions.iter().map(|function| IrFunction { sites: Vec::new(), ..function.clone() });
        placeless.map(|function| function.stream(&module.symbols)).collect()
    };
    assert!(streams(&padded) == streams(&joined), "every body lowers alike");
    let output = module_run(padded);
    assert_eq!(output.code, Some(7), "the C symbol is `exit`");
}

/// The program's `main` exits with the `s32` the body gives `exit`.
fn exiting(declarations: &str, body: &str) -> String {
    format!(
        "scope main;\n\n@c_import(.{{ library = \"c\" }})\nconst exit: fn(status: s32) -> noreturn;\n\n{declarations}\n\
         const main := fn() {{\n{body}}};\n"
    )
}

/// The lowered root function `name`.
fn root_function(module: &backend::ir::Module, name: &str) -> backend::ir::IrFunction {
    let start = format!("main.{name}(");
    let found = module.functions.iter().find(|function| module.symbols.text(function.symbol).starts_with(&start));
    found.unwrap_or_else(|| panic!("{name} lowered")).clone()
}

const POINTERS: &str = "scope main;

const meta := scope \"std/meta\";

const Suit := enum { spade; heart; club; };

const Payload := union {
    none;
    target: *u32;
    wide: u64;
};

const NUMBERS: Slice(*u32) = .{ 3, 5 };

const double := fn(value: u64) -> u64 {
    return value * 2;
};

const applied := fn(function: fn(value: u64) -> u64) -> u64 {
    return function(4);
};

const named_applied := fn() -> u64 {
    return applied(double);
};

const literal_applied := fn(by: u64) -> u64 {
    return applied(fn[by](value: u64) -> u64 { return value + by; });
};

const found := fn(target: ?*u32) -> u32 {
    return switch target {
        case .some(value): { *value };
        case .none: { 0 };
    };
};

const absent := fn() -> ?*u32 {
    return .none;
};

const text := fn() -> String {
    return \"suit\";
};

const has_four := fn(name: String) -> b8 {
    return name.count == 4;
};

const suits := fn() -> Slice(*Suit) {
    return meta.values(Suit);
};

const payload := fn(target: *u32) -> Payload {
    return .target(target);
};

const number := fn(index: u64) -> u32 {
    return NUMBERS[index];
};

const counted := fn(value: u64) -> meta.Count {
    return meta.count_of(value);
};

const main := fn() {};
";

/// The bytes of a constant and the offsets of its relocations.
#[derive(PartialEq, Eq, Debug)]
struct ConstantRead {
    bytes: Vec<u8>,
    relocations: Vec<u32>,
}

/// Each constant of a function, in order.
fn constants_read(function: &IrFunction) -> Vec<ConstantRead> {
    let constants = function.instructions.iter().filter(|instruction| instruction.opcode == Opcode::Const);
    constants
        .map(|instruction| {
            let constant = function.constant(instruction.operands[0]).expect("the constant's record reads");
            let relocations = constant.relocation_pairs().map(|(offset, _)| offset).collect();
            ConstantRead { bytes: constant.bytes().collect(), relocations }
        })
        .collect()
}

/// R-012: function values, `?*T`, slices and a `String` are laid out by the target's pointers, and the IR verifies.
#[test]
fn a_program_lowers_with_the_pointers_of_its_target() {
    for name in ["riscv32-none", "x86_64-linux"] {
        let target = Target::find(name).expect("a target of the table");
        let module = program_module(&database_for(POINTERS.as_bytes(), target), "lower_pointers");
        assert_eq!(module_verify(&module), Ok(()), "{name}");
        assert_eq!(module.pointer_bytes(), target.pointer_bytes(), "{name}");

        let word = target.pointer_bytes() as usize;
        let words = |second: u64| [&[0; 8][..word], &second.to_le_bytes()[..word]].concat();
        let expected = [
            ("text", words(4), vec![0]),
            ("suits", words(3), vec![0]),
            ("named_applied", words(0), vec![0]),
            ("absent", vec![0; word], vec![]),
        ];
        for (function, bytes, relocations) in expected {
            let read = constants_read(&root_function(&module, function));
            assert_eq!(read, [ConstantRead { bytes, relocations }], "{function} on {name}");
        }

        // Checked, so a value past the count traps with `overflow`, and no code where a count is a `u64`.
        let counted = root_function(&module, "counted");
        let is_conversion = |opcode: &Opcode| matches!(opcode, Opcode::Convert | Opcode::ConvertWrap);
        let opcodes = counted.instructions.iter().map(|instruction| instruction.opcode);
        let conversions: Vec<Opcode> = opcodes.filter(is_conversion).collect();
        let expected: &[Opcode] = if word == 4 { &[Opcode::Convert] } else { &[] };
        assert_eq!(conversions, expected, "{name}");
    }
}
