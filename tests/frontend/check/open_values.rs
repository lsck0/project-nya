//! Tuples and branches whose type their place says, evaluated: each part and each value of a branch runs once, in the
//! order it is written, whenever its type was found, R-061, R-120, R-261. Which are accepted is `argument_judging.rs`.

use super::errors_run_prints;

const OPEN_VALUES: &str = r#"scope main;

const io := scope "std/io";

const one_if := fn(it: b8) -> u8 { return if it { 1 } else { 0 }; };
const pair := fn(a: (u64, u8)) -> u64 { return a.0 + u64.(a.1); };
const pair := fn(a: String) -> u64 { return 0; };
const same := fn(a: $T, b: T) -> T { return b; };
const id := fn(a: $T) -> T { return a; };
const count := fn(n: *mut u32) -> u32 { *n = *n * 10 + 1; return *n; };
const count_2 := fn(n: *mut u32) -> u8 { *n = *n * 10 + 2; return 5; };

const typed_first := fn(v: u32) -> u32 { let x := if v == 3 { v } else { 7 }; return x; };
const typed_last := fn(v: u32) -> u32 { let x := if v == 3 { 7 } else { v }; return x; };
const chosen := fn(v: u32) -> u32 { let x := switch v { case 0: 11; case 1: v; case _: 1 + 6; }; return x; };
const nested := fn(v: u32) -> u32 {
    let x := if v == 3 { if v == 4 { 1 } else { 2 } } else { let w := v + 1; w };
    return x;
};
const optional := fn(v: u32) -> u32 {
    let x := if v == 3 { v } else { .none };
    return switch x { case .some(p): p; case .none: 99; };
};
const optional_first := fn(v: u32) -> u32 {
    let x := if v == 3 { .none } else { v };
    return switch x { case .some(p): p; case .none: 98; };
};
const optional_untyped := fn(v: u32) -> s32 {
    let x := if v == 3 { 5 } else { .none };
    return switch x { case .some(p): p; case .none: 97; };
};
const shifted := fn(v: u32) -> u32 { let x := if v == 3 { 1 << v } else { v }; return x; };
const ended := fn(v: u32) -> s32 { let x := if v == 3 { return 55; } else { 4 }; let y: s32 = x; return y; };
const both := fn(v: u32) -> b8 { let x := v == 3 and true; return x; };
const mixed := fn(v: u32) -> f64 { let x := if v == 3 { 1 } else { 2.5 }; return x; };

const right_count := fn() -> u32 {
    let mut right: u32 = 0;
    right += u32.(one_if(typed_first(3) == 3)); right += u32.(one_if(typed_first(4) == 7));
    right += u32.(one_if(typed_last(3) == 7)); right += u32.(one_if(typed_last(4) == 4));
    right += u32.(one_if(chosen(0) == 11)); right += u32.(one_if(chosen(1) == 1)); right += u32.(one_if(chosen(2) == 7));
    right += u32.(one_if(nested(3) == 2)); right += u32.(one_if(nested(8) == 9));
    right += u32.(one_if(optional(3) == 3)); right += u32.(one_if(optional(4) == 99));
    right += u32.(one_if(optional_first(3) == 98)); right += u32.(one_if(optional_first(4) == 4));
    right += u32.(one_if(optional_untyped(3) == 5)); right += u32.(one_if(optional_untyped(4) == 97));
    right += u32.(one_if(shifted(3) == 8)); right += u32.(one_if(shifted(4) == 4));
    right += u32.(one_if(ended(3) == 55)); right += u32.(one_if(ended(4) == 4));
    right += u32.(one_if(both(3))); right += u32.(one_if(not both(4)));
    right += u32.(one_if(mixed(3) == 1.0)); right += u32.(one_if(mixed(4) == 2.5));
    right += u32.(one_if(pair((3, 4)) == 7));
    let mut n: u32 = 0;
    let c := true;
    let w: u64 = 5;
    right += u32.(one_if(same(w, if c { 6 } else { 7 }) == 6));
    let t := same((w, w), (1, 2));
    right += u32.(one_if(t.0 == 1 and t.1 == 2));
    let q: (u32, u64, u8) = (count(&mut n), id(9), count_2(&mut n));
    right += u32.(one_if(n == 12)); right += u32.(one_if(q.0 == 1 and q.1 == 9 and q.2 == 5));
    right += u32.(one_if(pair((id(3), count_2(&mut n))) == 8));
    return right;
};
const COMPILED: u32 = right_count();
const main := fn() { if COMPILED == 29 and right_count() == 29 { io.println("right"); } };
"#;

#[test]
fn r061_open_branches_and_parts_evaluate_once_and_in_order_at_compile_time_and_at_run_time() {
    errors_run_prints("open_values", OPEN_VALUES, "right\n");
}

const OPERATORS: &str = r#"scope main;

const io := scope "std/io";

const Meters := distinct u32;
const Feet := distinct f32;
const Count := distinct f64;
const Kind := enum { a; b; };
const Other := enum { c; d; };
const make := fn(value: Meters) -> Meters { return value; };
const make := fn(value: Count) -> Count { return value; };
const wide := fn(value: f32) -> f32x4 { return .{ value, value, value, value }; };
const wide := fn(value: f64) -> f64x2 { return .{ value, value }; };
const kind := fn(value: u8) -> Kind { return .b; };
const kind := fn(value: u8) -> Other { return .c; };
const fill := fn(values: Slice(*mut $T), value: T) { for slot in values { *slot = value; } };
const set := fn(slot: *mut u32) { *slot = 9; };
const (_ * _) := fn(count: s64, value: Meters) -> Meters { return value; };

const right := fn() -> b8 {
    let sum: Meters = make(1) + make(2) * 3;
    let negative: Count = -make(4);
    let lanes: f32x4 = wide(1) + wide(2) * 2;
    let shifted: Meters = make(1) + 300;
    let length: Feet = 3.0;
    let mut values: u32[3] = .{ 1, 2, 3 };
    fill(values[1..], 7);
    set(values[..].start);
    return u32.(sum) == 7 and f64.(negative) == -4.0 and lanes[3] == 5.0 and u32.(shifted) == 301
        and f32.(length) * 0.5 == 1.5 and kind(1) == .b and .d != kind(1)
        and values[0] == 9 and values[1] == 7 and values[2] == 7;
};

const COMPILED: b8 = right();
const main := fn() { if COMPILED and right() { io.println("right"); } };
"#;

#[test]
fn r282_operators_of_the_language_over_operands_that_wait_evaluate_as_over_typed_ones() {
    errors_run_prints("waiting_operators", OPERATORS, "right\n");
}
