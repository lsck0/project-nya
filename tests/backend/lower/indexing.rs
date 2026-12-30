//! Arrays, slices and ranges lowered through `language/core`: elements and their addresses, slicing, the walks and the
//! `bounds` trap, R-277, R-278, R-059.

use harness::sim::{Random, Seed};
use serde_json::Value;

use super::{EXIT_TRAP, ProgramRun, assert_prints, program, real_run, source_run};
use crate::lines::line_of;

/// Asserts the program trapped out of bounds, R-121: at the line of `source` that holds `statement`, and there at the
/// first `operator` from `after` on.
fn assert_stops_at(run: &ProgramRun, source: &str, statement: &str, [after, operator]: [&str; 2]) {
    assert_eq!(run.code, EXIT_TRAP, "{statement} ends the run: {}", run.stderr);
    let line = line_of(source.as_bytes(), statement);
    let held = source.lines().nth(line as usize - 1).expect("the statement's line exists");
    let start = held.find(after).expect("the statement holds what stands before the operator");
    let column = start + held[start..].find(operator).expect("the operator follows it") + 1;
    let first = run.stderr.lines().next().unwrap_or_default();
    assert_eq!(first, format!("trap: bounds at {}:{line}:{column}", run.path), "{statement}: {}", run.stderr);
}

/// Asserts the program printed `stdout`, then trapped out of bounds at the first `[` of `statement`: nothing after it
/// ran.
fn assert_stops(run: &ProgramRun, source: &str, statement: &str, stdout: &str) {
    assert_stops_at(run, source, statement, [statement, "["]);
    assert_eq!(run.stdout, stdout, "no line runs past the trap");
}

fn main_source(declarations: &str, body: &str) -> String {
    program(&format!("{declarations}const main := fn() {{\n{body}}};\n"))
}

fn main_run(name: &str, declarations: &str, body: &str) -> ProgramRun {
    source_run(name, main_source(declarations, body).as_bytes())
}

/// Copies an element, writes one through its pointer and by assignment, and sums the slice of structs before and
/// after, a `loop` over the walk doing what `for` expands to.
#[test]
fn a_slice_of_structs_sums_and_its_elements_are_written_in_place() {
    let declarations = "const Entry := struct {
    weight: s32;
    value: s32;
};

const sum := fn(entries: Slice(*Entry)) -> s32 {
    let mut total: s32 = 0;
    let mut walk := entries.walk();
    loop limit none {
        switch walk.next() {
            case .some(entry): { total = total + entry.value; };
            case .none: { break; };
        }
    }
    return total;
};

";
    let body = "    let mut entries: Entry[3] = meta.storage_literal(Entry[3], .{
        items = meta.storage_literal(meta.storage(Entry, 3), .{
            Entry.{ weight = 9, value = 2 },
            Entry.{ weight = 9, value = 1 },
            Entry.{ weight = 9, value = 3 },
        })
    });
    digit_print(sum(entries[..]));
    let first := &mut entries[0];
    first.value = 4;
    let copied := entries[1];
    entries[1].value = 0;
    digit_print(copied.value);
    digit_print(sum(entries[..]));
    digit_print(sum(entries[1..]));
    digit_print(sum(entries[..1]));
    digit_print(sum(entries[0..=1]));
    digit_print(sum(entries[3..]));
    let ended := putchar(10);
";
    let run = main_run("indexing_slice_of_structs", declarations, body);
    assert_prints(&run, "6173440\n");
}

/// A range walks up to its end, an inclusive one to it, even at its type's last value, and one that starts past its
/// end walks as nothing.
#[test]
fn ranges_walk_their_values_and_stop() {
    let declarations = "const walked := fn(range: Range(s32)) {
    let mut walk := range.walk();
    loop limit none {
        switch walk.next() {
            case .some(value): { digit_print(value); };
            case .none: { break; };
        }
    }
    let ended := putchar(10);
};

";
    let body = "    walked(0..4);
    walked(3..3);
    walked(4..1);
    let last: u8 = 255;
    let start: u8 = 252;
    let mut count: s32 = 0;
    let mut walk := (start..=last).walk();
    loop limit none {
        switch walk.next() {
            case .some(value): { count = count + 1; };
            case .none: { break; };
        }
    }
    digit_print(count);
    let ended := putchar(10);
";
    assert_prints(&main_run("indexing_range_walks", declarations, body), "0123\n\n\n4\n");
}

/// Each index and slice out of bounds stops the program with its kind and its place: past the end, below zero, a start
/// past its end and an end past the count, the largest one written among them, which is not `..`.
#[test]
fn r278_an_index_or_slice_out_of_bounds_stops_the_program() {
    let failing = [
        ("past_the_end", "let gone := values[four];"),
        ("below_zero", "let gone := values[0 - four];"),
        ("written", "values[four] = 1;"),
        ("start_past_end", "let gone := values[3..one];"),
        ("end_past_count", "let gone := values[one..5];"),
        ("inclusive_end", "let gone := values[one..=4];"),
        ("start_past_count", "let gone := values[five..];"),
        ("negative_end", "let gone := values[0..(0 - one)];"),
        ("reversed", "let gone := values[one..0];"),
        ("reversed_inclusive", "let gone := values[one..=0];"),
        ("empty_inclusive", "let gone := values[0..=(0 - one)];"),
        ("largest_end", "let zero: u64 = 0; let gone := values[zero..most];"),
        ("largest_end_alone", "let gone := values[..most];"),
        ("wider_than_any_count", "let gone := values[..wide];"),
    ];
    for (name, statement) in failing {
        let body = format!(
            "    let mut values: s32[4] = numbers();\n    let one: s32 = 1;\n    let four: s32 = 4;\n    \
             let five: s32 = 5;\n    let most: u64 = 18446744073709551615;\n    \
             let wide: u128 = 18446744073709551616;\n    let before := write(1, \"before\\n\", 7);\n    {statement}\n    \
             let after := write(1, \"after\\n\", 6);\n"
        );
        let source = main_source("", &body);
        assert_stops(&main_run(&format!("indexing_trap_{name}"), "", &body), &source, statement, "before\n");
    }
}

/// A trap of `std`'s index operators names the operation as written in the innermost frame outside `std`, R-121: the
/// `[` of the index that failed, whichever of a line's, of a function's instance or of a template's operand it is, and
/// a template's own word for an index it makes.
#[test]
fn r121_an_index_s_trap_names_the_user_s_bracket() {
    let declarations = "const set := fn(values: Slice(*mut s32), index: s32) {
    values[index] = 1;
};

const picked := fn(values: Slice(*$T), index: s32) -> T {
    return values[index];
};

const taken := fn(values: Slice(*s32), start: s32) -> Slice(*s32) {
    return values[start..];
};

const (twice _) := fn(value: s32) -> meta.Code { return quote { $value + $value }; };

const (number_at _) := fn(index: s32) -> meta.Code { return quote { numbers()[$index] }; };

const Bag := struct { size: s32; };

const Bag.(_[_]) := fn(bag: *Bag, index: s32) -> *s32 {
    switch index < bag.size { case true: {}; case false: { meta.trap(.bounds, \"no such size\"); }; }
    return &bag.size;
};

";
    let failing = [
        ("array_read", "let gone := values[four];", "let gone := values[four];", ["values", "["]),
        ("array_write", "values[four] = 1;", "values[four] = 1;", ["values", "["]),
        ("slice_read", "let gone := view[four];", "let gone := view[four];", ["view", "["]),
        ("slice_write", "set(values[..], four);", "values[index] = 1;", ["values", "["]),
        ("slice_of_a_range", "let gone := taken(view, five);", "return values[start..];", ["values", "["]),
        ("generic", "let gone := picked(view, four);", "return values[index];", ["values", "["]),
        ("operand", "let gone := (twice values[four]);", "let gone := (twice", ["values", "["]),
        ("template", "let gone := (number_at four);", "let gone := (number_at", ["number_at", "number_at"]),
        ("second", "let gone := values[one] + values[four];", "let gone := values[one] +", ["+ values", "["]),
        ("inner", "let gone := values[view[four]];", "let gone := values[view", ["view", "["]),
        ("outer", "let gone := values[view[three]];", "let gone := values[view", ["values", "["]),
        ("own_operator", "let gone := bag[four];", "switch index < bag.size", ["meta.trap", "meta.trap"]),
    ];
    for (name, statement, held, place) in failing {
        let body = format!(
            "    let mut values: s32[4] = numbers();\n    let one: s32 = 1;\n    let three: s32 = 3;\n    \
             let four: s32 = 4;\n    let five: s32 = 5;\n    let bag := Bag.{{ size = 1 }};\n    \
             let view: Slice(*s32) = values[..];\n    {statement}\n"
        );
        let source = main_source(declarations, &body);
        let run = main_run(&format!("indexing_site_{name}"), declarations, &body);
        assert_stops_at(&run, &source, held, place);
        assert_eq!(run.stdout, "", "{name}: nothing is printed");
    }
}

/// An index out of bounds names one place, R-121, whether the program meets it as it runs or a constant's evaluation
/// does: the `[` of the program, though the trap stands in `std` in both.
#[test]
fn an_index_s_trap_names_one_place_at_run_time_and_in_a_constant() {
    let declarations = "const at := fn(index: u64) -> s32 {
    let values: s32[4] = .{ 1, 2, 3, 4 };
    return values[index];
};

";
    let source = main_source(declarations, "    let gone := at(4);\n");
    let run = source_run("indexing_site_run", source.as_bytes());
    assert_stops_at(&run, &source, "return values[index];", ["values", "["]);
    let place = run.stderr.lines().next().and_then(|first| first.rsplit_once(".nl:")).expect("the trap has a place").1;

    let constant = format!("{source}\nconst GONE := at(4);\n");
    let (code, events) = real_run("check", "indexing_site_constant", constant.as_bytes());
    assert_eq!(code, 1, "the constant has no value: {events:?}");
    let spans = events.iter().filter(|event| event["event"] == "diagnostic");
    let spans: Vec<&Value> =
        spans.flat_map(|event| event["spans"].as_array().expect("a diagnostic has spans")).collect();
    let primary: Vec<String> = spans
        .iter()
        .filter(|span| span["primary"] == true)
        .map(|span| format!("{}:{}", span["line"], span["column"]))
        .collect();
    assert_eq!(primary, [place], "one error at the same `[`: {events:?}");
}

/// `..` is a type of its own without bounds: it slices the whole of an array and of a slice, an empty one too.
#[test]
fn the_full_range_slices_the_whole() {
    let body = "    let mut values: s32[4] = numbers();
    let all := ..;
    let whole := values[all];
    let named: RangeFull = ..;
    let again := whole[named];
    let nothing := values[2..2];
    count_print(whole.count);
    count_print(again.count);
    count_print(nothing[..].count);
    digit_print(again[3]);
    let ended := putchar(10);
";
    assert_prints(&main_run("indexing_full_range", "", body), "4404\n");
}

/// Bits past the first word land in the second.
#[test]
fn a_bit_array_of_two_words_keeps_each_bit() {
    let clear = vec!["false"; 70].join(", ");
    let body = format!(
        "    let mut flags: b1[70] = meta.storage_literal(b1[70], .{{ items = meta.storage_literal(meta.storage(b1, 70), .{{ {clear} }}) }});
    flags[69] = true;
    flags[5] = true;
    bit_print(flags[5]);
    bit_print(flags[69]);
    flags[5] = false;
    bit_print(flags[5]);
    bit_print(flags[69]);
    bit_print(flags[68]);
    let ended := putchar(10);
"
    );
    let declarations = "const bit_print := fn(bit: b1) {
    switch bit {
        case true: { digit_print(1); };
        case false: { digit_print(0); };
    }
};

";
    assert_prints(&main_run("indexing_two_words", declarations, &body), "11010\n");
}

/// Slices of in-bounds ranges written in every form and index type sum as Rust's do, over 64 generated ones.
#[test]
fn generated_slices_sum_as_their_rust_twins() {
    let mut random = Random::from_seed(Seed(0));
    let declarations = "const sum := fn(values: Slice(*s32)) -> s32 {
    let mut total: s32 = 0;
    let mut walk := values.walk();
    loop limit none {
        switch walk.next() { case .some(value): { total = total + *value; }; case .none: { break; }; }
    }
    return total;
};

const total_print := fn(total: s32) {
    digit_print(tens(total));
    digit_print(total - (tens(total) * 10));
    let ended := putchar(10);
};

";
    let tens = "const tens := fn(total: s32) -> s32 {
    return switch total < 10 { case true: { 0 }; case false: { 1 }; };
};

";
    let values = [1, 2, 3, 4];
    let mut body = "    let values: s32[4] = numbers();\n".to_owned();
    let mut expected = String::new();
    for case in 0..64 {
        let index_type = ["u8", "s32", "u64", "s64", "u128", "s128"][random.below(6) as usize];
        let start = random.below(5) as usize;
        let end = start + random.below(5 - start as u64) as usize;
        let (range, taken) = match random.below(4) {
            0 => (format!("start{case}.."), &values[start..]),
            1 => (format!("..end{case}"), &values[..end]),
            2 if end < 4 => (format!("start{case}..=end{case}"), &values[start..=end]),
            _ => (format!("start{case}..end{case}"), &values[start..end]),
        };
        body.push_str(&format!(
            "    let start{case}: {index_type} = {start};\n    let end{case}: {index_type} = {end};\n    \
             total_print(sum(values[{range}]));\n"
        ));
        expected.push_str(&format!("{:02}\n", taken.iter().sum::<i32>()));
    }
    let run = main_run("indexing_generated_slices", &format!("{tens}{declarations}"), &body);
    assert_prints(&run, &expected);
}

/// An index before a function that writes its receiver runs once, whatever stands in it: a block, a `let`, an `if`
/// and a call that writes another element.
#[test]
fn a_written_receiver_s_index_runs_once() {
    let declarations = "const Bag := struct {
    size: s32;
};

const Bag.push := fn(bag: *mut Bag, by: s32) -> s32 {
    bag.size = bag.size + by;
    return bag.size;
};

const bag_row := fn() -> Bag[2] {
    return meta.storage_literal(Bag[2], .{
        items = meta.storage_literal(meta.storage(Bag, 2), .{ Bag.{ size = 0 }, Bag.{ size = 1 } })
    });
};

";
    let body = "    let mut rows: Bag[2][2] = meta.storage_literal(Bag[2][2], .{
        items = meta.storage_literal(meta.storage(Bag[2], 2), .{ bag_row(), bag_row() })
    });
    let pushed := rows[0][{ 1 }].push(rows[0][{ let first: u64 = 0; first }].push(3));
    rows[1][if rows[0][0].push(2) > 4 { 1 } else { 0 }].size = 7;
    digit_print(pushed);
    digit_print(rows[0][0].size);
    digit_print(rows[0][1].size);
    digit_print(rows[1][0].size);
    digit_print(rows[1][1].size);
    let ended := putchar(10);
";
    let run = main_run("indexing_written_receiver", declarations, body);
    assert_prints(&run, "45407\n");
}

/// An array's count is its type's, and still what stands before it runs once, R-326: a call prints and an index past
/// the end traps.
#[test]
fn r278_what_stands_before_a_count_runs() {
    let declarations = "const Bag := struct {
    size: s32 = { let one: s32 = 1; one };
};

const loud := fn() -> s32[4] {
    digit_print(7);
    return numbers();
};

const past := fn() -> u64 {
    return 2;
};

";
    let body = "    let count: u64 = loud().count;
    count_print(count);
    let rows: s32[2][3] = meta.storage_literal(s32[2][3], .{
        items = meta.storage_literal(meta.storage(s32[3], 2), .{ row(1, 2, 3), row(4, 5, 6) })
    });
    let reading := &rows;
    count_print(rows[1].count);
    count_print(reading.count);
    let ended := putchar(10);
    let traps := rows[past()].count;
    digit_print(9);
";
    let run = main_run("indexing_count_runs", declarations, body);
    let source = main_source(declarations, body);
    assert_stops(&run, &source, "let traps := rows[past()].count;", "7432\n");
    let body = "    let bag: Bag = .{};\n    digit_print(bag.size);\n    let ended := putchar(10);\n";
    assert_prints(&main_run("indexing_default_block", declarations, body), "1\n");
}

/// Where the reading and the writing `(_[_])` take an index of two types, an untyped index is checked for each, and one
/// copy runs: a call in it once, a count's array once, and what the index declares, a local or a label, is its copy's.
#[test]
fn an_index_checked_for_two_overloads_runs_once() {
    let declarations = "const Bag := struct { size: u64; };

const Bag.push := fn(bag: *mut Bag, by: u64) -> u64 {
    bag.size = bag.size + by;
    return bag.size;
};

const A := struct { k: u64; };

const B := struct { k: u64; };

const Two := struct { a: Bag; };

const Two.(_[_]) := fn(two: *Two, index: A) -> *Bag {
    return &two.a;
};

const Two.(_[_]) := fn(two: *mut Two, index: B) -> *mut Bag {
    two.a.size = two.a.size + index.k;
    return &mut two.a;
};

const loud := fn() -> s32[4] {
    digit_print(9);
    return numbers();
};

";
    let body = "    let mut two: Two = .{ a = .{ size = 1 } };
    let mut bag: Bag = .{ size = 1 };
    two[.{ k = { bag.push(1); 1 } }].push(1);
    count_print(two.a.size);
    count_print(bag.size);
    two[.{ k = loud().count }].push(1);
    count_print(two.a.size - 6);
    two[.{ k = if bag.push(1) > 2 { let one: u64 = 1; one } else { 0 } }].push(two[.{ k = { bag.push(2); 0 } }].push(0) - 8);
    count_print(two.a.size - 6);
    count_print(bag.size - 1);
    two = .{ a = .{ size = 1 } };
    bag = .{ size = 1 };
    two[.{ k = { let z: u64 = 1; bag.push(z); z } }].push(1);
    count_print(two.a.size);
    count_print(bag.size);
    two[.{ k = { let mut z: Bag = .{ size = 1 }; z.push(1) } }].push(0);
    count_print(two.a.size - 3);
    bag.size = 0;
    two[.{ k = block:a { loop limit iterations 3 { bag.push({ if bag.size == 1 { break a 1; } let v: u64 = 1; v }); } } }].push(0);
    count_print(two.a.size - 3);
    count_print(bag.size);
    let ended := putchar(10);
";
    assert_prints(&main_run("indexing_two_overloads", declarations, body), "32924432231\n");
}

/// An element as a template's operand is found once, before the quote, R-268, and an index whose own operands are places
/// holds each once more when the receiver is reached again to be written.
#[test]
fn an_element_is_an_operand_and_an_index_holds_operands() {
    let declarations = "const Bag := struct {
    size: s32;
};

const Bag.push := fn(bag: *mut Bag, by: s32) -> s32 {
    bag.size = bag.size + by;
    return bag.size;
};

const step := fn(calls: *mut u64) -> u64 {
    *calls = *calls + 1;
    return *calls;
};

const (twice _) := fn(value: s32) -> meta.Code { return quote { $value + $value }; };

";
    let body = "    let values: s32[4] = numbers();
    let mut calls: u64 = 0;
    digit_print((twice values[step(&mut calls)]));
    count_print(calls);
    let mut bags: Bag[2] = meta.storage_literal(Bag[2], .{
        items = meta.storage_literal(meta.storage(Bag, 2), .{ Bag.{ size = 1 }, Bag.{ size = 2 } })
    });
    let on: b8 = true;
    let other: b8 = true;
    digit_print(bags[if on and other { 1 } else { 0 }].push(3));
    digit_print(bags[0].size);
    let ended := putchar(10);
";
    assert_prints(&main_run("indexing_operands", declarations, body), "4151\n");
}

/// A function of a body reaches what std declares and instances as the function around it does.
#[test]
fn a_function_of_a_body_calls_std_and_indexes() {
    let body = "    const greet := fn() { io.println(\"hello\"); };
    const second := fn(values: Slice(*s32)) -> s32 {
        const inner := fn(values: Slice(*s32)) -> s32 { return values[1]; };
        return inner(values);
    };
    greet();
    let values: s32[4] = numbers();
    digit_print(second(values[1..]));
    let ended := putchar(10);
";
    let run = main_run("indexing_body_function", "const io := scope \"std/io\";\n\n", body);
    assert_prints(&run, "hello\n3\n");
}
