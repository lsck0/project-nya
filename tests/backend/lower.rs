//! `crates/backend/src/lower.rs`: checked bodies to nya IR, held by the programs it lowers, run as built executables:
//! function constants as values and `return`, evaluation order, `meta.element`, places and the pointer read, labelled
//! blocks and their values, and each operator's check lowered to a trap of its own kind and site; arrays and slices of
//! `std/core`, indexing and slicing as places, the bounds trap of `std`'s index operators and `meta.storage_literal`,
//! a few of their clauses running from the later phase that makes them reachable, each saying which.

use std::collections::BTreeMap;

use crate::lines::line_of;
use crate::{ProgramRun, program_run, project_run, source_run, source_run_with};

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
        case 0 { digit_print(0); }
        case 1 { digit_print(1); }
        case 2 { digit_print(2); }
        case 3 { digit_print(3); }
        case 4 { digit_print(4); }
        case _ { digit_print(9); }
    }
};

const numbers := fn() -> s32[4] {
    return meta.storage_literal(s32[4], .{ items = meta.storage_literal(meta.storage(s32, 4), .{ 1, 2, 3, 4 }) });
};

const row := fn(first: s32, second: s32, third: s32) -> s32[3] {
    return meta.storage_literal(s32[3], .{ items = meta.storage_literal(meta.storage(s32, 3), .{ first, second, third }) });
};

const pair := fn(first: s32, second: s32) -> s32[2] {
    return meta.storage_literal(s32[2], .{ items = meta.storage_literal(meta.storage(s32, 2), .{ first, second }) });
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
        case 0 { inner.first }
        case _ { inner.second }
    };
};

const Inner.(_[_] = _) := fn(inner: *mut Inner, index: u64, value: s32) {
    switch index {
        case 0 { inner.first = value; }
        case _ { inner.second = value; }
    }
};

const Outer := struct {
    left: Inner;
    right: Inner;
};

const Outer.(_[_]) := fn(outer: *Outer, index: u64) -> *Inner {
    return switch index {
        case 0 { &outer.left }
        case _ { &outer.right }
    };
};

const Outer.(_[_]) := fn(outer: *mut Outer, index: u64) -> *mut Inner {
    return switch index {
        case 0 { &mut outer.left }
        case _ { &mut outer.right }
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
        case true { digit_print(1); }
        case false { digit_print(0); }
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
    let compares = position(&|opcode| opcode.starts_with("compare_"));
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

const main := fn(builder: *mut build.Builder) {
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
    io.print_line(\"inside\");
    let past := at(values[..], 4);
    io.print_line(\"after\");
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
        &["-mode", "release"],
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
