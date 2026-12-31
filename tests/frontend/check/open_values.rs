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

const UNTYPED_OPERATORS: &str = r#"scope main;

const io := scope "std/io";

const Meters := distinct u32;
const count := fn(n: *mut u32) -> b8 { *n = *n * 10 + 1; return true; };
const count_2 := fn(n: *mut u32) -> b8 { *n = *n * 10 + 2; return false; };
const id := fn(a: $T) -> T { return a; };
const sum := fn(values: Slice(*$T)) -> T { return values[0] + values[1]; };
const fill := fn(values: Slice(*mut $T), value: T) { for slot in values { *slot = value; } };
const make := fn(a: s32) -> s32 { return a + 1; };
const make := fn(a: u64) -> u64 { return a + 2; };

const optional := fn(c: b8, d: b8, v: u32) -> u32 {
    let x := if c { v } else if d { .none } else { 7 };
    return switch x { case .some(p): p; case .none: 99; };
};
const optional_below := fn(c: b8, d: b8, v: u32) -> u32 {
    let x := if c { 3 } else { if d { v } else { { .none } } };
    return switch x { case .some(p): p; case .none: 98; };
};

const SMALL: u8 = 3 + (if true { 2 } else { 1 });
const right := fn() -> b8 {
    let mut n: u32 = 0;
    let c := count(&mut n);
    let half := 0.5 * (if c { 2.5 } else { 1.5 });
    let single: f32 = 0.5 * (if not c { 2.5 } else { 1.5 });
    let mixed := (if c { 1 } else { 2 }) + 1.5;
    let ordered := (if count(&mut n) { 7 } else { 8 }) - (if count_2(&mut n) { 1 } else { 2 });
    let byte: u8 = 1 + (if c { 3 } else { 4 }) * 5;
    let meters: Meters = 2 * (if c { 3 } else { 4 });
    let wrapped: ?u16 = 2 * (if c { 4 } else { 5 });
    let held := switch wrapped { case .some(p): p; case .none: 0; };
    let mut values: u32[3] = .{ 1, 2, 3 };
    let total: u32 = sum(if c { values[1..] } else { values[..] });
    fill(if c { values[1..] } else { values[..] }, 9);
    let first := id((values[..], 1)).0;
    let start := 1 + ({ values[1..].start });
    let wide: s64 = 1 + ({ 5_000_000_000 });
    let mut grown: u64 = 7;
    grown += { 5 };
    grown *= if c { 2 } else { 3 };
    let made := id((make(3), 1)).0;
    return half == 1.25 and single == 0.75 and mixed == 2.5 and ordered == 5 and n == 112 and byte == 16
        and u32.(meters) == 6 and held == 8 and total == 5
        and values[0] == 1 and values[2] == 9 and first[1] == 9 and made == 4
        and (if c { 1.0 } else { 2.0 }) == 1.0
        and start == 10 and wide == 5_000_000_001 and grown == 24 and SMALL == 5
        and optional(true, true, 5) == 5 and optional(false, true, 5) == 99 and optional(false, false, 5) == 7
        and optional_below(true, true, 5) == 3 and optional_below(false, true, 5) == 5
        and optional_below(false, false, 5) == 98;
};

const COMPILED: b8 = right();
const main := fn() { if COMPILED and right() { io.println("right"); } };
"#;

#[test]
fn r261_operators_over_open_branches_and_branches_of_branches_evaluate_at_compile_time_and_at_run_time() {
    errors_run_prints("untyped_operators", UNTYPED_OPERATORS, "right\n");
}

/// A value in a block, an `if`, a `switch` or a labelled block is bound, read and shifted as it is without.
const WRAPPED_VALUES: &str = r#"scope main;

const io := scope "std/io";

const Holder := struct { z: u32; };
const Holder.get := fn(h: *Holder, b: $T) -> T { return b; };
const id := fn(a: $T) -> T { return a; };
const some := fn(a: $T) -> ?T { return a; };
const pair := fn(a: $T, b: T) -> T { return b; };
const pick := fn(n: s32, v: *u32) -> *u32 { return v; };
const pick := fn(n: u64, v: *u32) -> u64 { return n; };

const f := fn(c: b8, m: *mut u32[2], r: *u32[2], h: *Holder) -> b8 {
    let a := id({ r[..].start });
    let b := id(if c { m[..].start } else { r[..].start });
    let d := id(switch c { case true: r[1..].start; case false: r[..].start; });
    let e := id(block:here { if c { break here r[..].start; } let q := 1; r[..].start });
    let g := some({ r[..].start });
    let i := pair(3, { r[..].start });
    let j := h.get({ r[..].start });
    let k := id({ pick(3, r[..].start) });
    m[0] = 9;
    m[1] = 9;
    let held := switch g { case .some(p): p; case .none: 0; };
    return a == 1 and b == 1 and d == 2 and e == 1 and held == 1 and i == 1 and j == 1 and k == 1;
};
const shifted := fn(c: b8, n: u8) -> b8 {
    let a: u8 = 1 << (if c { 2 } else { 3 });
    let b: u8 = (if c { 1 } else { 2 }) << 3;
    let d: u64 = ({ 1 << n }) | (({ 2 }) << n) | 1;
    return a == 4 and b == 8 and d == 25;
};
const small := fn(c: b8, v: u8) -> u8 { return v - (if c { 2 } else { 3 }); };
const main := fn() {
    let mut a: u32[2] = .{ 1, 2 };
    let h := Holder.{ z = 1 };
    if f(true, &mut a, &a, &h) and shifted(true, 3) and small(true, 5) == 3 { io.println("right"); }
};
"#;

#[test]
fn r283_a_value_in_a_branch_is_bound_and_read_as_it_is_without() {
    errors_run_prints("wrapped_values", WRAPPED_VALUES, "right\n");
}
