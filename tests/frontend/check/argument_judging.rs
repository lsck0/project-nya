//! How an argument is judged, R-186, R-261, R-278, R-279, R-282: one table of programs, each accepted or refused with
//! its error. Which overload is chosen shows in its result, `R1` or `R2`, that `is_1` or `is_2` takes. Each program
//! says the same with its declarations the other way around.

use harness::sim::{Platform, Seed};

use super::super::check::{SOURCE_PATH, check_run, platform_with_std};
use crate::refusals::nya_run;

/// What stands before each program.
const HEADER: &str = "const R1 := struct {};\nconst R2 := struct {};\n\
    const is_1 := fn(r: R1) { };\nconst is_2 := fn(r: R2) { };\n";

/// Each program under `# <name>: <outcome>`: `ok`, the codes of its errors in the order they stand, or `stop` where the
/// checker ends at what a later phase builds. A declaration starts at the margin.
const TABLE: &str = r#"
# index_generic: ok
const fill := fn(xs: Slice(*mut $T), v: T) { for x in xs { *x = v; } };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; fill(a[..], 7); fill(a[1..], 7); fill(a[0 .. 2], 7); };
# index_overload_set: ok
const f := fn(xs: Slice(*mut u32)) -> R1 { return .{}; };
const f := fn(xs: String) -> R2 { return .{}; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; let r := f(a[..]); is_1(r); };
# index_method_argument: ok
const S := struct { x: u32; };
const S.f := fn(self: *S, xs: Slice(*mut u32)) { };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; let s := S.{ x = 1 }; s.f(a[..]); };
# index_receiver: ok
const Slice.put := fn(e: Slice(*mut u32), v: u32) { e[0] = v; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; a[..].put(7); };
# index_receiver_generic: ok
const Slice.put := fn(e: Slice(*mut $T), v: T) { e[0] = v; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; a[..].put(7); };
# index_receiver_struct: ok
const E := struct { h: u32; };
const Slice.hurt := fn(es: Slice(*mut E), n: u32) { for e in es { e.h -= n; } };
const main := fn() { let mut xs := E[2].{ .{ h = 5 }, .{ h = 6 } }; xs[..].hurt(1); };
# index_optional_result: ok
const f := fn(a: *mut u32[3]) -> ?Slice(*mut u32) { return a[..]; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; f(&mut a); };
# index_reads_by_default: ok
const reads := fn(xs: Slice(*u32)) { };
const same := fn(xs: Slice($P)) -> Slice(P) { return xs; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; let v := a[..]; let w: Slice(*u32) = v; reads(a[..]); };
# index_reading_stays: N0009
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; let v := a[..]; let w: Slice(*mut u32) = v; };
# index_of_let_array_generic: N0034
const fill := fn(xs: Slice(*mut $T), v: T) { };
const main := fn() { let a: u32[3] = .{ 1, 2, 3 }; fill(a[..], 7); };
# index_of_let_array_method: N0034
const Slice.put := fn(e: Slice(*mut u32), v: u32) { };
const main := fn() { let a: u32[3] = .{ 1, 2, 3 }; a[..].put(7); };
# index_both_read_and_write: ok
const f := fn(xs: Slice(*mut u32)) -> R1 { return .{}; };
const f := fn(xs: Slice(*u32)) -> R2 { return .{}; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; let r := f(a[..]); is_2(r); };
# index_pair_differs_in_index: ok
const Board := struct { x: u32; };
const Board.(_[_]) := fn(b: *Board, i: u32) -> *u32 { return &b.x; };
const Board.(_[_]) := fn(b: *mut Board, i: u8) -> *mut u32 { return &mut b.x; };
const main := fn() { let mut b := Board.{ x = 1 }; let k: u8 = 1; let v := b[k]; b[k] = 3; };
# index_wrong_element: N0009
const fill := fn(xs: Slice(*mut u64)) { };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; fill(a[..]); };
# index_walked: ok
const main := fn() {
    let a: u32[3] = .{ 1, 2, 3 }; let mut b: u32[3] = .{ 1, 2, 3 }; let c := b[..];
    for x in a[..] { let y: *u32 = x; } for x in b[..] { let y: *u32 = x; } for x in b { *x = 1; }
};
# index_walked_reads: N0034
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; for x in a[..] { *x = 1; } };
# index_of_let_array_converts: ok
const f := fn(xs: Slice(*mut u32)) -> R1 { return .{}; };
const f := fn(xs: ?Slice(*u32)) -> R2 { return .{}; };
const main := fn() { let a: u32[3] = .{ 1, 2, 3 }; let r := f(a[..]); is_2(r); };
# index_of_let_array_annotated: N0034
const main := fn() { let a: u32[3] = .{ 1, 2, 3 }; let v: Slice(*mut u32) = a[..]; };
# index_twice: ok
const fill := fn(xs: Slice(*mut $T), v: T) { };
const main := fn() {
    let mut a: u32[3] = .{ 1, 2, 3 }; fill(a[..][1..], 7); let w: Slice(*mut u32) = a[1..][..];
    let r: ?Slice(*u32) = a[..]; let o: ?Slice(*mut u32) = a[..];
};
# index_holds_pointers: ok
const main := fn() { let mut n: u32 = 1; let ps: (*mut u32)[1] = .{ &mut n }; let p: *mut u32 = ps[0]; *p = 2; };
# view_beside_error: N0008
const f := fn(p: String, v: Slice(*mut u8)) -> u32 { return 3; };
const main := fn() { let path := missing(); let mut b: u8[4] = .{}; let x := f(path, b[..]); };
# field_of_view: ok
const f := fn(p: *mut u32) { };
const g := fn(p: *mut u32) -> R1 { return .{}; };
const g := fn(p: b8) -> R2 { return .{}; };
const h := fn(p: *mut $T) -> T { return *p; };
const o := fn(p: ?*mut u32) { };
const main := fn() {
    let mut a: u32[3] = .{};
    f(a[..].start);
    f((a[1..]).start);
    is_1(g(a[..].start));
    let x: u32 = h(a[..].start);
    o(a[..].start);
    o(.some(a[..].start));
    let p: *mut u32 = a[..].start;
    let n: u64 = a[..].count;
};
# field_of_view_reads: N0009
const f := fn(p: *mut u32) { };
const main := fn() { let mut a: u32[3] = .{}; let q := a[..].start; f(q); };
# field_of_let_view: N0034 N0034
const f := fn(p: *mut u32) { };
const main := fn() { let a: u32[3] = .{}; f(a[..].start); let p: *mut u32 = a[..].start; };
# field_of_view_unknown: N0020
const f := fn(p: *mut u32) { };
const main := fn() { let mut a: u32[3] = .{}; f(a[..].begin); };
# index_element_pointer_generic: ok
const set := fn(p: *mut $T, v: T) { *p = v; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; set(&mut a[0], 7); };
# index_element_value_generic: ok
const same := fn(v: $T) -> T { return v; };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; let v: u32 = same(a[0]); };
# literal_beside_pattern: ok
const f := fn(a: String) -> R1 { return .{}; };
const f := fn(a: Slice(*$T)) -> R2 { return .{}; };
const main := fn() { let r := f("x"); is_1(r); };
# literal_beside_pointer_pattern: ok
const f := fn(a: u32) -> R1 { return .{}; };
const f := fn(a: *$T) -> R2 { return .{}; };
const main := fn() { let r := f(3); is_1(r); };
# literal_beside_pattern_method: ok
const S := struct { x: u32; };
const S.f := fn(self: *S, a: u32) -> R1 { return .{}; };
const S.f := fn(self: *S, a: *$T) -> R2 { return .{}; };
const main := fn() { let s := S.{ x = 1 }; let r := s.f(3); is_1(r); };
# boolean_beside_pattern: ok
const f := fn(a: b8) -> R1 { return .{}; };
const f := fn(a: *$T) -> R2 { return .{}; };
const main := fn() { let r := f(true); is_1(r); };
# literal_fields_generic: stop
const f := fn(v: $T) { };
const main := fn() { let x: u32 = 1; f(.{ x, y = x }); };
# literal_positional_generic: N0042
const f := fn(v: $T) { };
const main := fn() { let x: u32 = 1; f(.{ x + 1, x + 2 }); };
# literal_list_count: stop
const f := fn(v: u32[$count]) { };
const main := fn() { f(.{ 1, 2 }); };
# literal_no_fit_pattern: N0012
const f := fn(a: String) { };
const f := fn(a: Slice(*$T)) { };
const main := fn() { f(3); };
# literal_pattern_alone: N0009
const f := fn(a: Slice(*$T)) { };
const main := fn() { f("x"); };
# literal_pattern_optional: ok
const f := fn(a: ?$T) -> T { return switch a { case .some(x): x; case .none: unreachable; }; };
const g := fn(a: ?$T) -> ?T { return a; };
const main := fn() { let x: ?s32 = g(3); let y: ?u8 = g(3); let z := g(3); let w: ?s32 = z; };
# literal_ambiguous_generic: N0018
const f := fn(a: s32) { };
const f := fn(a: $T) { };
const main := fn() { f(3); };
# result_generic_argument: ok
const none := fn() -> ?$T { return .none; };
const take := fn(a: ?u8) -> R1 { return .{}; };
const take := fn(a: ?u16, b: u8) -> R2 { return .{}; };
const main := fn() { let r := take(none()); is_1(r); let q := take(none(), 1); is_2(q); };
# result_generic_argument_one: ok
const none := fn() -> ?$T { return .none; };
const take := fn(a: ?u8) { };
const main := fn() { take(none()); };
# result_generic_ambiguous: N0018
const none := fn() -> ?$T { return .none; };
const take := fn(a: ?u8) { };
const take := fn(a: ?u16) { };
const main := fn() { take(none()); };
# result_generic_alone: N0042
const none := fn() -> ?$T { return .none; };
const main := fn() { let x := none(); };
# result_generic_method: ok
const S := struct { x: u32; };
const S.id := fn(self: *S, a: $T) -> T { return a; };
const S.some := fn(self: *S, a: $T) -> ?T { return a; };
const S.none := fn(self: *S) -> ?$T { return .none; };
const main := fn() {
    let s := S.{ x = 1 }; let y: u64 = s.id(3); let z: u8 = s.id(200); let p: ?u8 = s.some(3);
    let q: ?u8 = s.none();
};
# result_generic_method_too_large: N0010
const S := struct { x: u32; };
const S.id := fn(self: *S, a: $T) -> T { return a; };
const main := fn() { let s := S.{ x = 1 }; let z: u8 = s.id(300); };
# result_generic_too_large_inside: N0010
const id := fn(a: $T) -> T { return a; };
const f := fn(a: u8) { };
const main := fn() { f(id(id(300))); };
# result_generic_of_text: N0009
const id := fn(a: $T) -> T { return a; };
const f := fn(a: u8) { };
const main := fn() { f(id("x")); };
# result_generic_as_receiver: ok
const id := fn(a: $T) -> T { return a; };
const s32.kind := fn(self: s32) -> R1 { return .{}; };
const u8.kind := fn(self: u8) -> R2 { return .{}; };
const main := fn() { let r := id(3).kind(); is_1(r); };
# result_generic_as_operand: N0015
const id := fn(a: $T) -> T { return a; };
const main := fn() { let x: u64 = 1; let y := x + id(3); };
# result_generic_untold_receiver: N0042
const none := fn() -> ?$T { return .none; };
const main := fn() { let x := none().or_default(); };
# result_generic_of_typed: N0009
const pair := fn(a: $T, b: $U) -> (T, U) { return (a, b); };
const f := fn(p: (u16, u8)) { };
const main := fn() { let x: u8 = 1; f(pair(x, 3)); };
# result_generic_of_typed_part: ok
const pair := fn(a: $T, b: $U) -> (T, U) { return (a, b); };
const f := fn(p: (u8, u16)) -> R1 { return .{}; };
const f := fn(p: (u8, u8, u8)) -> R2 { return .{}; };
const main := fn() { let x: u8 = 1; let r := f(pair(x, 3)); is_1(r); let y := pair(x, 3); let z: s32 = y.1; };
# result_generic_clause: ok
const id := fn(a: $T) -> T requires T: Integer { return a; };
const f := fn(a: ?u8) { };
const main := fn() { let x: ?u8 = id(3); f(id(3)); };
# result_generic_default_apart: ok
const id := fn(a: $T) -> T { return a; };
const f := fn(a: s32) -> R1 { return .{}; };
const f := fn(a: u8) -> R2 { return .{}; };
const main := fn() { let r := f(id(3)); is_1(r); };
# result_generic_into_free: N0042
const none := fn() -> ?$T { return .none; };
const id := fn(a: $T) -> T { return a; };
const main := fn() { let y: ?u8 = id(none()); let x := id(none()); };
# result_generic_of_waiting: ok
const id := fn(a: $T) -> T { return a; };
const make := fn(v: b8) -> u8 { return 1; };
const make := fn(v: b8) -> u16 { return 1; };
const main := fn() { let x: u16 = id(make(true)); let y: u8 = id(id(make(true))); };
# unbound_by_argument: N0042
const f := fn(a: ?$T) { };
const main := fn() { f(.none); };
# never_beside_pattern: ok
const f := fn(a: ?$T) { };
const stop := fn() -> noreturn { return stop(); };
const main := fn() { f(stop()); };
# pointer_binds_pointee: ok
const larger := fn(a: $T, b: T) -> T { return b; };
const main := fn() {
    let x: u32 = 5; let q: u32 = 7; let p: *u32 = &q; let a: u32 = larger(x, p); let b: u32 = larger(p, x);
};
# pointer_in_loop: ok
const S := struct(T: type) { v: T; };
const S.add := fn(s: *mut S($T), x: T) { s.v = x; };
const larger := fn(a: $T, b: T) -> T { return b; };
const main := fn() {
    let xs: u32[2] = .{ 1, 2 }; let mut s := S(u32).{ v = 1 }; let y: u32 = 3;
    for x in xs { s.add(x); larger(x, 1); larger(y, x); }
};
# shape_constant_operand: ok
const W := struct {};
const W.bits: u32;
const A := struct { v: u32; };
const A.bits := 5;
const h := fn(x: *$T) -> u32 requires T: W { let y: u32 = 3; return y + T.bits; };
const main := fn() { let a := A.{ v = 1 }; h(&a); };
# shape_constant_overload: ok
const W := struct {};
const W.bits: u32;
const A := struct { v: u32; };
const A.bits := 5;
const kind := fn(x: u32) -> R1 { return .{}; };
const kind := fn(x: s32) -> R2 { return .{}; };
const f := fn(x: *$T) requires T: W { let k := T.bits; let r := kind(k); is_1(r); };
const main := fn() { let a := A.{ v = 1 }; f(&a); };
# shape_constant_float: ok
const W := struct {};
const W.scale: f32;
const A := struct { v: u32; };
const A.scale := 3;
const h := fn(x: *$T) -> f32 requires T: W { let k := T.scale; let y: f32 = k; return y; };
const main := fn() { let a := A.{ v = 1 }; h(&a); };
# pointer_or_value_ambiguous: N0018
const g := fn(a: *u32) { };
const g := fn(a: u32) { };
const main := fn() { let v: u32 = 3; g(&v); };
# receiver_value_or_pointer: N0018
const S := struct { x: u32; };
const S.g := fn(self: S) { };
const S.g := fn(self: *mut S) { };
const main := fn() { let mut s := S.{ x = 1 }; s.g(); };
# wrap_or_widen_ambiguous: N0018
const S := struct { x: u32; };
const S.g := fn(self: *S, a: ?u32, b: u8) { };
const S.g := fn(self: *S, a: u64, b: u16) { };
const main := fn() { let s := S.{ x = 1 }; let w: u8 = 5; s.g(3, w); };
# wrap_is_no_exact_fit: ok
const S := struct { x: u32; };
const S.g := fn(self: *S, a: ?u32) -> R1 { return .{}; };
const S.g := fn(self: *S, a: u64) -> R2 { return .{}; };
const main := fn() { let s := S.{ x = 1 }; let r := s.g(3); is_2(r); };
# bound_signedness: N0009
const max := fn(a: $T, b: T) -> T { return b; };
const main := fn() { let c: s32 = 1; let d: u32 = 1; let e := max(c, d); };
# bound_text: N0009
const max := fn(a: $T, b: T) -> T { return b; };
const main := fn() { let c: s32 = 1; let f := max(c, "x"); };
# range_mixed: N0012
const main := fn() { for i in 0..5.5 { } };
# bound_widens: ok
const larger := fn(a: $T, b: T) -> T { return b; };
const make := fn(T: type, v: T) -> T { return v; };
const get := fn(u: ?$T, d: T) -> T { return d; };
const main := fn() {
    let x: u64 = 5; let y: u32 = 6; let z: u8 = 7; let o: ?u64 = 5; let a: u64 = larger(x, y);
    let b: u64 = make(u64, z); let c: u64 = get(o, y);
};
# bound_widens_right_only: ok
const f := fn(left: $T, right: T) { };
const main := fn() { let a: u32 = 1; let b: u8 = 2; f(a, b); };
# bound_never_narrows: N0009
const f := fn(left: $T, right: T) { };
const main := fn() { let a: u8 = 1; let b: u32 = 2; f(a, b); };
# bound_twice_never_widens: N0009
const h := fn(a: $T, b: $T) { };
const main := fn() { let a: u32 = 1; let b: u8 = 2; h(a, b); };
# bound_two_literals: ok
const h := fn(a: $T, b: $T) -> T { return a; };
const main := fn() { let a: u8 = h(1, 2); let b: u8 = 1; let c: u8 = h(b, 2); let d: u8 = h(2, b); };
# bound_widens_is_second_tier: ok
const f := fn(left: $T, right: T) -> R1 { return .{}; };
const f := fn(left: u32, right: u8) -> R2 { return .{}; };
const main := fn() { let a: u32 = 1; let b: u8 = 2; let r := f(a, b); is_2(r); };
# bound_wraps: ok
const f := fn(left: ?$T, right: ?T) { };
const main := fn() { let a: ?u32 = 1; let b: u32 = 2; let c: u8 = 3; f(a, b); f(a, .none); f(a, 3); f(a, c); };
# bound_result_too_large: N0010
const make := fn(a: $T) -> ?T { return a; };
const main := fn() { let z: ?u8 = make(300); };
# nested_generic_result: ok
const id := fn(a: $T) -> T { return a; };
const larger := fn(a: $T, b: T) -> T { return b; };
const main := fn() { let x: u64 = 1; let y: u64 = larger(x, id(3)); let q: u64 = id(id(3)); };
# branch_argument_bound: ok
const larger := fn(a: $T, b: T) -> T { return b; };
const main := fn() { let x: u64 = 1; let c := true; let y: u64 = larger(x, if c { 1 } else { 2 }); };
# branch_argument_overload: ok
const g := fn(a: u8) -> R1 { return .{}; };
const g := fn(a: b8) -> R2 { return .{}; };
const main := fn() { let c := true; let r := g(if c { 1 } else { 2 }); is_1(r); };
# tuple_index: ok
const V := struct { x: u64; };
const V.(_[_]) := fn(v: *V, at: (u64, u64)) -> u64 { return at.1; };
const main := fn() { let v := V.{ x = 1 }; let x := v[(1, 2)]; };
# tuple_index_generic: ok
const V := struct(T: type) { x: T; };
const V.(_[_]) := fn(v: *V($T), at: (u64, u64)) -> u64 { return at.1; };
const main := fn() { let v := V(u32).{ x = 1 }; let x := v[(1, 2)]; };
# tuple_overload: ok
const f := fn(p: (u64, u64)) -> R1 { return .{}; };
const f := fn(p: String) -> R2 { return .{}; };
const main := fn() { let r := f((1, 2)); is_1(r); };
# tuple_mixed: ok
const f := fn(p: (u64, u8)) -> R1 { return .{}; };
const f := fn(p: String) -> R2 { return .{}; };
const main := fn() { let n: u64 = 1; let r := f((n, 2)); is_1(r); };
# tuple_too_large: N0012
const f := fn(p: (u8, u8)) { };
const f := fn(p: String) { };
const main := fn() { f((1, 300)); };
# tuple_ambiguous_defaults: ok
const f := fn(p: (s32, s32)) -> R1 { return .{}; };
const f := fn(p: (u8, u8)) -> R2 { return .{}; };
const main := fn() { let r := f((1, 2)); is_1(r); };
# tuple_ambiguous: N0018
const f := fn(p: (u16, u16)) { };
const f := fn(p: (u8, u8)) { };
const main := fn() { f((1, 2)); };
# tuple_generic: ok
const f := fn(p: ($A, $B)) -> A { return p.0; };
const main := fn() { let n: u8 = 1; let x: u8 = f((n, 2)); let y := f((1, 2)); let z: s32 = y; };
# distinct_two_waiting: ok
const A := distinct u32;
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let x: A = make(1) + make(2); let y: B = make(1) & make(2); };
# distinct_one_waiting: ok
const A := distinct u32;
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let a: A = 1; let x := make(1) + a; let y := a + make(1); let z: A = x; let w: A = y; };
# distinct_compound: ok
const A := distinct u32;
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let mut a: A = 1; a += make(1); };
# distinct_prefix: ok
const A := distinct f32;
const B := distinct f32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let x: A = -make(1.0); };
# distinct_base_beside: ok
const A := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: u32) -> u32 { return v; };
const main := fn() { let x: A = make(1) + make(2); let y: u32 = make(1) + make(2); };
# distinct_untold: N0018
const A := distinct u32;
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let x := make(1) + make(2); };
# distinct_never_mixes: N0015
const A := distinct u32;
const B := distinct u32;
const main := fn() { let a: A = 1; let b: B = 1; let x := a + b; };
# distinct_never_base: N0015
const A := distinct u32;
const main := fn() { let a: A = 1; let b: u32 = 1; let x := a + b; };
# distinct_wrong_place: N0009
const A := distinct u32;
const B := distinct u32;
const C := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let x: C = make(1) + make(2); };
# distinct_comparison: ok
const A := distinct u32;
const B := distinct s8;
const make := fn(v: A) -> A { return v; };
const make := fn(v: String) -> B { return 1; };
const main := fn() { let x: b8 = make(1) == make(2); };
# distinct_free_base_not_inherited: N0015
const A := distinct u32;
@precedence(.add) const (_ <+> _) := fn(a: u32, b: u32) -> u32 { return a; };
const main := fn() { let a: A = 1; let x := a <+> a; };
# distinct_own_replaces: ok
const A := distinct u32;
const A.(_ + _) := fn(a: A, b: A) -> R1 { return .{}; };
const main := fn() { let a: A = 1; let r := a + a; is_1(r); };
# lanes_two_waiting: ok
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() { let x: f32x4 = make(1) + make(2); let y: f64x2 = make(1) * make(2); };
# lanes_one_waiting: ok
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() {
    let a: f32x4 = .{ 1, 1, 1, 1 }; let x := make(1) + a; let y := a * make(1); let z: f32x4 = x; let w: f32x4 = y;
};
# lanes_scalar_waiting: ok
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() { let x: f32x4 = make(1) * 2; let y: f32x4 = 2 * make(1); };
# lanes_default: ok
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: String) -> f64x2 { return .{ 1, 1 }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() { let x := make(1.0) + make(2.0); let y: f64x2 = x; };
# lanes_no_operator: N0015
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() { let x: f32x4 = make(1) & make(2); };
# distinct_beside_literal: ok
const A := distinct u32;
const B := distinct u8;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let x: A = make(1) + 2; let y: B = 2 * make(1); let z: A = make(1) + 300; };
# distinct_beside_large_literal: N0009
const A := distinct u32;
const B := distinct u8;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let y: B = make(1) + 300; };
# distinct_converted_beside_free: ok
const Feet := distinct f32;
const Price := distinct s64;
const (_ * _) := fn(count: s64, price: Price) -> R1 { return .{}; };
const main := fn() {
    let length: Feet = 3.0;
    let m: f32 = f32.(length) * 0.3048;
    let price: Price = 3;
    is_1(3 * price);
};
# distinct_chain: ok
const A := distinct u32;
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let x: A = make(1) + make(2) * make(3) - 4; let y: b8 = (make(1) + make(2)) == x; };
# distinct_waiting_own_operator: ok
const A := distinct u32;
const A.(_ + _) := fn(a: A, b: A) -> R1 { return .{}; };
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() {
    let a: A = 1; let r := make(1) + a; is_1(r); let q: R1 = make(1) + make(2); let b: B = make(1) + make(2);
};
# distinct_waiting_never_inherits_own: N0009
const A := distinct u32;
const A.(_ + _) := fn(a: A, b: A) -> R1 { return .{}; };
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let a: A = make(1) + make(2); };
# distinct_waiting_never_mixes: N0015
const A := distinct u32;
const B := distinct u32;
const C := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let c: C = 1; let x := make(1) + c; };
# distinct_untold_comparison: N0018
const A := distinct u32;
const B := distinct u32;
const make := fn(v: A) -> A { return v; };
const make := fn(v: B) -> B { return v; };
const main := fn() { let x := make(1) == make(2); };
# lanes_shift_waiting: ok
const make := fn(v: u32) -> u32x4 { return .{ v, v, v, v }; };
const make := fn(v: u16) -> u16x2 { return .{ v, v }; };
const main := fn() { let n: u32 = 1; let x: u32x4 = make(1) << 2; let y: u32x4 = make(1) << n; };
# lanes_prefix_waiting: ok
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() { let x: f32x4 = -make(1); let y: f64x2 = -(make(1) + make(2)); };
# lanes_beside_branches: ok
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() { let c := true; let x: f32x4 = make(1) * (if c { 1 } else { 2 }); };
# enum_waiting: ok
const K := enum { a; b; };
const L := enum { c; d; };
const make := fn(v: u8) -> K { return .a; };
const make := fn(v: u8) -> L { return .c; };
const main := fn() { let x := make(1) == .b; let y := .c != make(1); let k: K = .a; let z: b8 = k == make(1); };
# enum_waiting_untold: N0018
const K := enum { a; b; };
const L := enum { c; d; };
const make := fn(v: u8) -> K { return .a; };
const make := fn(v: u8) -> L { return .c; };
const main := fn() { let x := make(1) == make(2); };
# enum_waiting_no_name: N0015
const K := enum { a; b; };
const L := enum { c; d; };
const make := fn(v: u8) -> K { return .a; };
const make := fn(v: u8) -> L { return .c; };
const main := fn() { let x := make(1) == .e; };
# pointer_read_beside_pointer: N0018
const g := fn(a: *u32) -> R1 { return .{}; };
const g := fn(a: u32) -> R2 { return .{}; };
const main := fn() { let v: u32 = 3; let r := g(&v); };
# pointer_read_before_narrowing: ok
const S := struct { x: u32; };
const S.g := fn(self: *S, a: *u32) -> R1 { return .{}; };
const S.g := fn(self: *S, a: u32) -> R2 { return .{}; };
const main := fn() { let s := S.{ x = 1 }; let mut v: u32 = 3; let p := &mut v; let r := s.g(p); is_2(r); };
# wrapped_beside_widened: N0018
const S := struct { x: u32; };
const S.g := fn(self: *S, a: ?u32, b: u8) -> R1 { return .{}; };
const S.g := fn(self: *S, a: u64, b: u16) -> R2 { return .{}; };
const main := fn() { let s := S.{ x = 1 }; let w: u8 = 5; let r := s.g(3, w); };
# wrapped_beside_exact: ok
const S := struct { x: u32; };
const S.g := fn(self: *S, a: ?u32) -> R1 { return .{}; };
const S.g := fn(self: *S, a: u64) -> R2 { return .{}; };
const main := fn() { let s := S.{ x = 1 }; let r := s.g(3); is_2(r); };
# bound_mismatches: N0009 N0009 N0012
const max := fn(a: $T, b: T) -> T { return b; };
const main := fn() { let c: s32 = 1; let d: u32 = 1; let e := max(c, d); let f := max(c, "x"); for i in 0..5.5 { } };
# branch_typed_first: ok
const f := fn(v: u32) -> u32 { let x := if v == 3 { v } else { 0 }; return x; };
const main := fn() { f(1); };
# branch_typed_last: ok
const f := fn(v: u32) -> u32 { let x := if v == 3 { 0 } else { v }; return x; };
const main := fn() { f(1); };
# branch_switch: ok
const f := fn(v: u32) -> u32 { let x := switch v { case 0: 1; case 1: v; case _: 7; }; return x; };
const main := fn() { f(1); };
# branch_labelled: ok
const f := fn(v: u32) -> u32 { let x := block:s { if v == 9 { break s 1; } break s v; }; return x; };
const main := fn() { f(1); };
# branch_all_untyped: ok
const main := fn() {
    let c := true; let x := if c { 1 } else { 2 }; let y: s32 = x; let z: u8 = if c { 1 } else { 2 };
};
# branch_nested: ok
const f := fn(v: u32) -> u32 { let x := if v == 3 { if v == 4 { 1 } else { 2 } } else { v }; return x; };
const main := fn() { f(1); };
# branch_folded: ok
const f := fn(v: u32) -> u32 { let x := if v == 3 { 1 + 2 } else { v }; return x; };
const main := fn() { f(1); };
# branch_too_large: N0010
const f := fn(v: u8) { let x := if v == 3 { 300 } else { v }; };
const main := fn() { f(1); };
# branch_two_types: N0009
const f := fn(v: u32, w: u64) { let x := if v == 3 { v } else { w }; };
const main := fn() { f(1, 2); };
# branch_text: N0009
const f := fn(v: u32) { let x := if v == 3 { v } else { "a" }; };
const main := fn() { f(1); };
# branch_float: ok
const f := fn(v: f32) { let x := if v == 3 { v } else { 0 }; let y: f32 = x; };
const main := fn() { f(1); };
# branch_mixed_untyped: ok
const main := fn() { let c := true; let x := if c { 1 } else { 2.5 }; let y: f64 = x; };
# logic_wrong_right: N0009
const main := fn() { let x := true and 1; };
# join_none_first: ok
const f := fn(v: u32) {
    let x := if v == 3 { .none } else { v }; let y: ?u32 = x; let z := if v == 3 { v } else { .none };
    let w: ?u32 = z;
};
const main := fn() { f(1); };
# join_none_enum: N0009
const K := enum { a; b; };
const f := fn(v: u32, k: K) {
    let x := if v == 3 { k } else { .b }; let y: K = x; let z := if v == 3 { v } else { .b };
};
const main := fn() { f(1, .a); };
# join_scope: ok
const f := fn(v: u8) { let x := if v == 3 { let a: u8 = 3; a } else { let b := 1; let c := 2; 4 }; let y: u8 = x; };
const main := fn() { f(1); };
# join_diverges: ok
const f := fn(v: u32) -> s32 { let x := if v == 3 { return 1; } else { 4 }; let y: s32 = x; return y; };
const main := fn() { f(1); };
# join_operand: ok
const f := fn(v: u32) {
    let x := v + (if v == 3 { 1 } else { 2 }); let y: u32 = x; let z := (if v == 3 { 1 } else { 2 }) + v;
};
const main := fn() { f(1); };
# join_wrap: ok
const f := fn(v: u32) { let x: ?u8 = if v == 3 { 1 } else { 2 }; };
const main := fn() { f(1); };
# join_literal_struct: ok
const P := struct { x: s32; };
const f := fn(v: u32, p: P) { let x := if v == 3 { p } else { .{ x = 1 } }; };
const main := fn() { f(1, .{ x = 2 }); };
# join_bool: ok
const f := fn(v: u32) { let x := if v == 3 { true } else { v == 4 }; let y: b8 = x; };
const main := fn() { f(1); };
# join_text_number: N0009
const f := fn(v: u32) { let x := if v == 3 { 1 } else { "a" }; };
const main := fn() { f(1); };
# join_two_untyped: N0009
const f := fn(v: u32) { let x := if v == 3 { 1 } else { true }; };
const main := fn() { f(1); };
# join_float_int: N0010
const f := fn(v: u32) { let x := if v == 3 { 1.5 } else { v }; };
const main := fn() { f(1); };
# join_call: ok
const id := fn(a: $T) -> T { return a; };
const f := fn(v: u8) { let x := if v == 3 { v } else { id(1) }; };
const main := fn() { f(1); };
# join_tuple: ok
const f := fn(v: u8) { let x := if v == 3 { (v, 1) } else { (2, 3) }; };
const main := fn() { f(1); };
# join_tuple_typed: ok
const f := fn(v: u8) { let t: (u8, u16) = (1, 2); let x := if v == 3 { t } else { (2, 3) }; };
const main := fn() { f(1); };
# join_unstated: N0042 N0042
const f := fn(v: u8) { let x := if v == 3 { .none } else { .none }; };
const main := fn() { f(1); };
# join_malformed: N0010
const f := fn(v: u8) { let x := if v == 3 { 0b } else { v }; };
const main := fn() { f(1); };
# arg_join_error: N0008
const g := fn(a: u8) { }; const g := fn(a: String) { };
const main := fn() { g(if true { missing } else { 1 }); };
# arg_join_struct: ok
const P := struct { x: s32; };
const g := fn(a: P) { }; const g := fn(a: String) { };
const main := fn() { let c := true; g(if c { .{ x = 1 } } else { .{ x = 2 } }); };
# single_join: ok
const P := struct { x: s32; };
const g := fn(a: P) { };
const main := fn() { let c := true; g(if c { .{ x = 1 } } else { .{ x = 2 } }); };
# tuple_struct: ok
const P := struct { x: s32; };
const g := fn(a: (P, u8)) { }; const g := fn(a: String) { };
const main := fn() { g((.{ x = 1 }, 3)); };
# tuple_error_part: N0008
const g := fn(a: (u8, u8)) { }; const g := fn(a: String) { };
const main := fn() { g((missing, 3)); };
# tuple_count: N0012
const g := fn(a: (u8, u8)) { }; const g := fn(a: String) { };
const main := fn() { g((1, 2, 3)); };
# tuple_range: N0012
const g := fn(a: (u8, u8)) { }; const g := fn(a: String) { };
const main := fn() { g((1, 300)); };
# tuple_wrap: ok
const g := fn(a: ?(u8, u8)) { }; const g := fn(a: String) { };
const main := fn() { g((1, 2)); };
# tuple_generic: ok
const g := fn(a: ($T, T)) -> T { return a.0; };
const main := fn() {
    let u: u8 = 1; let x := g((u, 2)); let y: u8 = x; let q := g((2, u)); let r: u8 = q; let z: s32 = g((1, 2));
};
# tuple_generic_beside: ok
const g := fn(a: ($T, T), b: T) -> T { return a.0; };
const main := fn() { let u: u8 = 1; let x := g((1, 2), u); let y: u8 = x; };
# tuple_wrong: N0009
const g := fn(a: (u8, u8)) { };
const main := fn() { let w: u64 = 1; g((1, w)); };
# logic_open: ok
const g := fn(a: b8) { }; const g := fn(a: String) { };
const main := fn() { g(true and false); let x := true or false; let y: b8 = x; };
# branch_function: ok
const same := fn(value: s32) -> s32 { return value; };
const other := fn(value: s32) -> s32 { return value + 1; };
const id := fn(value: $T) -> T { return value; };
const main := fn() {
    let n: s32 = 1;
    let f := if n == 1 { same } else { other };
    let g := switch n == 1 { case true: { same }; case false: { fn(value: s32) -> s32 { return 3; } }; };
    let h := block:here { if n == 1 { break here same; } let next := n; other };
    let pair := (if n == 1 { same } else { other }, 1);
    let through := id(if n == 1 { same } else { other });
    let one: s32 = f(1) + g(1) + h(1) + through(1);
};
# branch_function_chosen: ok
const same := fn(value: s32) -> s32 { return value; };
const over := fn(value: s32) -> s32 { return value; };
const over := fn(value: u64) -> u64 { return value; };
const main := fn() {
    let n: s32 = 1;
    let f := if n == 1 { same } else { over };
    let g := if n == 1 { over } else { same };
    let h := if n == 1 { .none } else { same };
    let one: s32 = f(1) + g(1);
    let kept: ?fn(s32) -> s32 = h;
};
# branch_functions_overloaded: N0042 N0042
const over := fn(value: s32) -> s32 { return value; };
const over := fn(value: u64) -> u64 { return value; };
const main := fn() { let n: s32 = 1; let f := if n == 1 { over } else { over }; };
# branch_function_differs: N0009
const same := fn(value: s32) -> s32 { return value; };
const wide := fn(value: u64) -> u64 { return value; };
const main := fn() { let n: s32 = 1; let f := if n == 1 { same } else { wide }; };
# branch_function_compared: N0015
const same := fn(value: s32) -> s32 { return value; };
const main := fn() { let n: s32 = 1; let f := (if n == 1 { same } else { same }) == 1; };
# logic_waiting_call: ok
const t := fn(v: u32) -> b8 { return true; };
const t := fn(v: u32) -> u64 { return 1; };
const main := fn() { let b := true; let r := b and t(1); };
# logic_none: N0009
const f := fn(c: b8) { let x := c and .none; };
const main := fn() { f(true); };
# shift_join: ok
const f := fn(v: u32) { let x := if v == 3 { 1 << v } else { v }; };
const main := fn() { f(1); };
# shift_join_signed: N0042 N0042
const f := fn(v: u32) { let x := if v == 3 { 1 << v } else { 2 << v }; };
const main := fn() { f(1); };
# join_literal_struct_first: ok
const P := struct { x: s32; };
const f := fn(v: u32, p: P) { let x := if v == 3 { .{ x = 1 } } else { p }; };
const main := fn() { f(1, .{ x = 2 }); };
# join_literal_struct_local: N0042
const P := struct { x: s32; };
const f := fn(v: u32, p: P) { let x := if v == 3 { let a := 1; .{ x = a } } else { p }; };
const main := fn() { f(1, .{ x = 2 }); };
# join_call_overload: ok
const make := fn(a: u8) -> u8 { return a; };
const make := fn(a: u8) -> u16 { return a; };
const f := fn(v: u16) { let x := if v == 3 { make(1) } else { v }; };
const main := fn() { f(1); };
# join_call_untold: N0018 N0018
const make := fn(a: u8) -> u8 { return a; };
const make := fn(a: u8) -> u16 { return a; };
const f := fn(v: u16) { let x := if v == 3 { make(1) } else { make(2) }; };
const main := fn() { f(1); };
# join_operand_text: N0015
const f := fn(v: String) { let x := v + (if true { 1 } else { 2 }); };
const main := fn() { f("a"); };
# join_operand_lanes: ok
const f := fn(v: f32x4, c: b8) { let x := v * (if c { 1 } else { 2.5 }); let y: f32x4 = x; };
const main := fn() { f(.{ 1, 2, 3, 4 }, true); };
# join_operand_compared: ok
const f := fn(v: u8, c: b8) -> b8 { return v == (if c { 1 } else { 2 }); };
const main := fn() { f(1, true); };
# join_operand_too_large: N0010
const f := fn(v: u8, c: b8) { let x := v + (if c { 1 } else { 300 }); };
const main := fn() { f(1, true); };
# join_operands_both: ok
const f := fn(c: b8) { let x := (if c { 1 } else { 2 }) + (if c { 3 } else { 4 }); let y: s32 = x; };
const main := fn() { f(true); };
# join_loop_break: ok
const f := fn(v: u32) {
    let x := block:s { loop { if v == 9 { break s 1; } if v == 8 { break s v; } } }; let y: u32 = x;
};
const main := fn() { f(1); };
# prefix_shift: N0042
const f := fn(x: u32, n: u32) -> u32 { return x & (1 << n); };
const main := fn() { f(1, 2); let n: u32 = 1; let y := 1 << n; };
# lanes_untold: N0018
const make := fn(v: f32) -> f32x4 { return .{ v, v, v, v }; };
const make := fn(v: f64) -> f64x2 { return .{ v, v }; };
const main := fn() { let x := make(1) + make(2); };
# lanes_matrix_waiting: ok
const make := fn(v: f32) -> f32x4x4 { let c: f32x4 = .{ v, v, v, v }; return .{ c, c, c, c }; };
const make := fn(v: f64) -> f64x2x2 { let c: f64x2 = .{ v, v }; return .{ c, c }; };
const main := fn() {
    let a: f32x4 = .{ 1, 1, 1, 1 }; let x: f32x4 = make(1) * a; let y: f64x2x2 = make(1) * make(2);
};
# index_pair_one_result: ok
const f := fn(xs: Slice(*mut u32)) { };
const f := fn(xs: Slice(*u32)) { };
const main := fn() { let mut a: u32[3] = .{ 1, 2, 3 }; f(a[..]); };
# index_generic_pointer: ok
const f := fn(xs: Slice($P)) -> Slice(P) { return xs; };
const main := fn() {
    let mut a: u32[3] = .{ 1, 2, 3 }; let r: Slice(*u32) = f(a[..]); let w: Slice(*mut u32) = f(a[..]);
    let v := f(a[..]); let q: Slice(*u32) = v;
};
# nested_generic_overload: ok
const id := fn(a: $T) -> T { return a; };
const g := fn(a: u8) -> R1 { return .{}; };
const g := fn(a: String) -> R2 { return .{}; };
const main := fn() { let r := g(id(id(3))); is_1(r); let q := g(id("x")); is_2(q); };
# nested_generic_default: ok
const id := fn(a: $T) -> T { return a; };
const g := fn(a: s32) -> R1 { return .{}; };
const g := fn(a: u8) -> R2 { return .{}; };
const main := fn() { let r := g(id(3)); is_1(r); let x := id(id(3)); let y: s32 = x; };
# nested_generic_ambiguous: N0018
const id := fn(a: $T) -> T { return a; };
const g := fn(a: u16) { };
const g := fn(a: u8) { };
const main := fn() { g(id(3)); };
# nested_generic_too_large: N0012
const id := fn(a: $T) -> T { return a; };
const g := fn(a: u8) { };
const g := fn(a: String) { };
const main := fn() { g(id(300)); };
# nested_generic_optional: ok
const pure := fn(a: $T) -> ?T { return a; };
const other := fn(a: ?$T, b: ?T) -> ?T { return b; };
const main := fn() { let p: ?u32 = 1; let r: ?u32 = other(p, pure(80)); };
# nested_known_stays: N0009
const id := fn(a: $T) -> T { return a; };
const larger := fn(a: $T, b: T) -> T { return b; };
const main := fn() { let x: u8 = 1; let w: u64 = 2; larger(x, id(w)); };
# clause_drops_open: N0012
const id := fn(a: $T) -> T requires T: Unsigned { return a; };
const g := fn(a: s32) { };
const g := fn(a: String) { };
const main := fn() { g(id(3)); };
# open_as_receiver: ok
const s32.twice := fn(a: s32) -> s32 { return a * 2; };
const id := fn(a: $T) -> T { return a; };
const main := fn() { let x := id(3).twice(); let y: s32 = x; let z: s32 = id(3) + 4; };
# pair_never_converts: N0009
const L := struct { a: u32; };
const L.at := fn(x: *L) -> *u32 { return &x.a; };
const L.at := fn(x: *mut L) -> *mut u32 { return &mut x.a; };
const main := fn() { let mut p := L.{ a = 1 }; let y: u64 = p.at(); };
# pair_inverted_never_converts: N0009
const L := struct { a: *mut u32; };
const L.at := fn(x: *mut L) -> *u32 { return x.a; };
const L.at := fn(x: *L) -> *mut u32 { return x.a; };
const main := fn() { let mut n: u32 = 1; let mut p := L.{ a = &mut n }; let y: s128 = p.at(); };
# pair_argument_never_converts: N0012
const L := struct { a: u32; };
const L.at := fn(x: *L) -> *u32 { return &x.a; };
const L.at := fn(x: *mut L) -> *mut u32 { return &mut x.a; };
const wide := fn(x: u64) { };
const wide := fn(x: String) { };
const main := fn() { let mut p := L.{ a = 1 }; wide(p.at()); };
# pair_receiver_picked: ok
const P := struct { x: u64; };
const u64.m := fn(x: *mut u64) -> *mut P { return m_of(x); };
const u64.m := fn(x: *u64) -> *P { return r_of(x); };
const m_of := fn(x: *mut u64) -> *mut P { return m_of(x); };
const r_of := fn(x: *u64) -> *P { return r_of(x); };
const P.s := fn(x: *mut P) -> s32 { return 1; };
const P.s := fn(x: *P) -> u32 { return 1; };
const main := fn() { let mut p: u64 = 1; let y := p.m().s(); let written: s32 = y; };
# join_floats_untyped: ok
const f := fn(c: b8, k: u32, v: f64) {
    let a: f64 = 0.5 * (if c { 2.5 } else { 1.5 });
    let b := 0.5 * (if c { 2.5 } else { 1.5 }); let b_known: f64 = b;
    let d := (if c { 2.5 } else { 1.5 }) * (if c { 1.0 } else { 2.0 }); let d_known: f64 = d;
    let e: b8 = (if c { 1.0 } else { 2.0 }) == 1.0;
    let g := 2.0 * (switch k { case 0: 1.0; case _: 2.0; }); let g_known: f64 = g;
    let h := v + 0.5 * (if c { 1.0 } else { 2.0 }); let h_known: f64 = h;
};
const main := fn() { f(true, 1, 2.0); };
# join_number_classes: ok
const f := fn(c: b8) {
    let a := 2 * (if c { 2.5 } else { 1.5 }); let a_known: f64 = a;
    let b := (if c { 2.5 } else { 1.5 }) * 2; let b_known: f64 = b;
    let d := (if c { 1 } else { 2 }) + 1.5; let d_known: f64 = d;
    let e := 1.5 + (if c { 1 } else { 2 }); let e_known: f64 = e;
    let g: b8 = (if c { 1 } else { 2 }) < 1.5;
    let h: b8 = 1.5 > (if c { 1 } else { 2 });
    let i := (if c { 1 } else { 2 }) + (if c { 1.5 } else { 2.5 }); let i_known: f64 = i;
};
const main := fn() { f(true); };
# join_operator_takes_place: ok
const M := distinct u32;
const over := fn(a: f32) -> R1 { return .{}; };
const over := fn(a: String) -> R2 { return .{}; };
const same := fn(a: $T, b: T) -> T { return b; };
const f := fn(c: b8, v: f32, w: u8) {
    let a: f32 = 0.5 * (if c { 2.5 } else { 1.5 });
    let b: u8 = 1 + (if c { 1 } else { 2 });
    let d: ?u16 = 1 + (if c { 1 } else { 2 }) * 3;
    let e: M = 2 * (if c { 1 } else { 2 });
    let g := v + 0.5 * (if c { 1.0 } else { 2.0 }); let g_known: f32 = g;
    is_1(over(0.5 * (if c { 1.0 } else { 2.0 })));
    let h := same(w, 1 + (if c { 1 } else { 2 })); let h_known: u8 = h;
    let i := if c { w } else { 1 + (if c { 1 } else { 2 }) }; let i_known: u8 = i;
    let j := (1 + (if c { 1 } else { 2 }), 2);
    let k := w << (if c { 1 } else { 2 });
};
const main := fn() { f(true, 1.0, 1); };
# join_operator_misfits: N0010
const main := fn() { let c := true; let b: u8 = 1 + (if c { 1 } else { 300 }); };
# join_operator_not_of_place: N0009
const main := fn() { let c := true; let b: String = 1 + (if c { 1 } else { 2 }); };
# join_operator_of_floats: N0015
const main := fn() { let c := true; let b := 5.5 % (if c { 1.5 } else { 2.5 }); };
# view_in_open_value: ok
const id := fn(a: $T) -> T { return a; };
const sum := fn(x: Slice(*$T)) -> u64 { return 1; };
const f := fn(x: Slice(*$T), v: T) -> T { return v; };
const last := fn(v: $T, x: Slice(*T)) -> T { return v; };
const part := fn(v: $T, x: (Slice(*T), s32)) -> T { return v; };
const mk := fn(a: s32) -> s32 { return a; };
const mk := fn(a: u64) -> u64 { return a; };
const main := fn() {
    let c := true; let mut a: u32[2] = .{ 1, 2 };
    let t := id((a[..], 1)); let t0: Slice(*u32) = t.0;
    let s := id((a[..].start, 1)); let s0: *u32 = s.0;
    let b := id(if c { a[..] } else { a[1..] }); let b0: Slice(*u32) = b;
    let n: u64 = sum(if c { a[..] } else { a[1..] });
    let v: u32 = f(if c { a[..] } else { a[1..] }, 3);
    let w: u32 = last(3, if c { a[..] } else { a[1..] });
    let x: u32 = part(3, (a[..], 1));
    let m := id((mk(3), 1)); let m0: s32 = m.0;
    let k := id(if c { mk(3) } else { mk(4) }); let k0: s32 = k;
};
# view_in_open_value_writes: ok
const fill := fn(x: Slice(*mut $T), v: T) { };
const main := fn() {
    let c := true; let mut a: u32[2] = .{ 1, 2 };
    fill(if c { a[..] } else { a[1..] }, 3);
    let o: ?Slice(*u32) = if c { a[..] } else { a[1..] };
};
# view_in_open_value_reads: N0009
const id := fn(a: $T) -> T { return a; };
const main := fn() {
    let c := true; let mut a: u32[2] = .{ 1, 2 };
    let b := id(if c { a[..] } else { a[1..] }); let w: Slice(*mut u32) = b;
};
# call_in_open_value_untold: N0042
const id := fn(a: $T) -> T { return a; };
const mk := fn(a: u8) -> u8 { return a; };
const mk := fn(a: u64) -> u64 { return a; };
const main := fn() { let m := id((mk(3), 1)); };
# option_whatever_order: ok
const f := fn(c: b8, d: b8, v: u32, k: u32) {
    let a := if c { v } else if d { .none } else { v }; let a_known: ?u32 = a;
    let b := if c { .none } else if d { v } else { v }; let b_known: ?u32 = b;
    let e := if c { v } else if d { v } else { .none }; let e_known: ?u32 = e;
    let g := if c { 1 } else if d { .none } else { 2 }; let g_known: ?s32 = g;
    let h := if c { v } else { { .none } }; let h_known: ?u32 = h;
    let i := if c { 3 } else { if d { v } else { .none } }; let i_known: ?u32 = i;
    let j := if c { if d { v } else { .none } } else { 3 }; let j_known: ?u32 = j;
    let l := if c { { .none } } else { switch k { case 0: 1; case _: { if d { v } else { .none } }; } };
    let l_known: ?u32 = l;
    let m := if c { if d { .none } else { v } } else { if d { v } else { .none } }; let m_known: ?u32 = m;
};
const main := fn() { f(true, true, 1, 2); };
# option_of_variants: ok
const E := enum { none; some_other; };
const f := fn(c: b8, d: b8, v: E) { let a := if c { v } else if d { .none } else { v }; let a_known: E = a; };
const main := fn() { f(true, true, .none); };
# option_of_two_types: N0009
const f := fn(c: b8, d: b8, v: u32, w: String) { let a := if c { v } else if d { .none } else { w }; };
const main := fn() { f(true, true, 1, "a"); };
# language_operator_beside_free: ok
const M := distinct u32;
const (_ * _) := fn(a: s64, b: M) -> M { return b; };
const mk := fn(a: M) -> M { return a; };
const mk := fn(a: u32) -> u32 { return a; };
const main := fn() {
    let k: M = 3; let a: M = mk(1) * mk(1); let b: M = mk(k) * mk(k); let c: M = k * k; let d: M = k * 3;
    let g: s64 = 2; let h: M = g * k;
};
# language_operator_or_free: N0018 N0018
const M := distinct u32;
const (_ * _) := fn(a: s64, b: M) -> M { return b; };
const mk := fn(a: M) -> M { return a; };
const mk := fn(a: String) -> String { return a; };
const main := fn() { let k: M = 3; let a: M = 3 * k; let b: M = 3 * mk(1); };
# language_operator_other_distinct: N0015
const M := distinct u32;
const N := distinct u32;
const (_ * _) := fn(a: s64, b: M) -> M { return b; };
const main := fn() { let k: M = 3; let n: N = 3; let a := n * k; };
# literal_told_by_payload: N0009
const some := fn(a: $T) -> ?T { return a; };
const main := fn() { let x: ?u32 = some(.{ a = 1 }); };
# literal_told_by_no_place: stop
const some := fn(a: $T) -> ?T { return a; };
const main := fn() { let x := some(.{ a = 1 }); };
# widened_beside_bound: ok
const f := fn(a: $T, b: T, c: T) { };
const main := fn() { let v: u8 = 1; let w: u32 = 2; f(3, w, v); };
# narrowed_beside_bound: N0009
const f := fn(a: $T, b: T, c: T) { };
const main := fn() { let v: u8 = 1; let w: u32 = 2; f(3, v, w); };
# free_parameter_joins: ok
const pair := fn(a: $T, b: T) -> T { return b; };
const some := fn(a: $T) -> ?T { return a; };
const id := fn(a: $T) -> T { return a; };
const f := fn(c: b8) {
    let a: f64 = pair(3, 2.5); let b: f64 = pair(2.5, 3); let d: f64 = pair(3, if c { 2.5 } else { 2 });
    let e := pair(3, some(3)); let e_known: ?s32 = e; let g := pair(some(3), 3); let g_known: ?s32 = g;
    let h := pair(3, id(2.5)); let h_known: f64 = h; let i := pair(2.5, id(3)); let i_known: f64 = i;
    let j := pair(3, some(some(3))); let j_known: ??s32 = j;
};
# free_parameter_joins_no_two_types: N0009 N0009
const pair := fn(a: $T, b: T) -> T { return b; };
const f := fn() { let a := pair(3, "s"); let b := pair(true, 3); };
# operand_branches_in_place: ok
const f := fn(n: s32) -> s32 {
    let a: u8 = 3 + (if n == 0 { 5 } else { 2 }); let b: u8 = 3 + ({ 2 }); let d: s64 = 1 + ({ 5_000_000_000 });
    let e: u8 = (switch n { case 0: 5; case _: 2; }) - 1;
    let g: u8 = 3 + (block:here { if n == 0 { break here 5; } 2 });
    let h: u8 = 3 + (block:here { loop { if n == 0 { break here 5; } break here 2; } }); let i: f32 = 1 + ({ { 2.5 } });
    let j: u8 = 3 + (if n == 0 { if n == 1 { 5 } else { { 2 } } } else { switch n { case 0: 1; case _: { 2 }; } });
    return n;
};
# operand_branches_beside_typed: ok
const f := fn(n: s32) -> s32 {
    let y: u64 = 7; let a: u64 = y + (if n == 0 { 5 } else { 2 }); let b := y == ({ 7 }); let d := ({ 7 }) == y;
    let z: f32 = 7.0; let e: f32 = z * (if n == 0 { 5.0 } else { 2.0 });
    let g: f32 = (if n == 0 { 5 } else { 2.5 }) / z;
    let mut x: u64 = 1; x += { 5 }; x *= if n == 0 { 5 } else { 2 }; x -= switch n { case 0: 5; case _: { 2 }; };
    x += block:here { if n == 0 { break here 5; } 2 };
    let h := y < (if n == 0 { { 5 } } else { 2 }); let i := y << ({ 3 });
    return n;
};
# operand_branches_constant: ok
const K: u8 = 3 + ({ 2 });
const L: f32 = 0.5 * (if true { 2.5 } else { 1 });
const N: s64 = 1 + (switch 3 { case 3: { 5_000_000_000 }; case _: 2; });
const O: u64 = K + (if false { 5 } else { { 2 } });
const P := ({ 2 }) + 3;
const Q: s32 = P;
# operand_branches_too_large: N0010 N0010 N0010
const f := fn(y: u8, n: s32) -> s32 {
    let a: u8 = 3 + ({ 300 }); let b := y + (if n == 0 { 300 } else { 2 }); let d := y == ({ 300 });
    return n;
};
# operand_branches_of_pointers: ok
const L := struct { z: u32; };
const L.at := fn(s: *L) -> *u32 { return &s.z; };
const L.at := fn(s: *mut L) -> *mut u32 { return &mut s.z; };
const f := fn(c: b8, v: u64) {
    let mut l := L.{ z = 1 }; let mut a: u32[2] = .{ 1, 2 };
    let b := 1 + ({ a[..].start }); let b_known: u32 = b; let d := v + (if c { l.at() } else { l.at() });
    let e := 1 < (if c { a[..].start } else { a[1..].start }); a[{ a[..].start }] = 1;
    a[if c { l.at() } else { l.at() }] = 1;
};
# operand_branches_of_calls: ok
const mk := fn(a: s32) -> s32 { return a; };
const mk := fn(a: u64) -> u64 { return a; };
const id := fn(a: $T) -> T { return a; };
const f := fn(c: b8, w: u8, k: u64) {
    let a := w - ({ mk(3) }); let a_known: s32 = a; let b := w - (if c { id(300) } else { 1 }); let b_known: s32 = b;
    let d := k - ({ mk(3) }); let d_known: u64 = d;
    let g := w - ({ id(3) }); let g_known: *s32 = &g; let e := w + (if c { id(3) } else { 1 }); let e_known: *s32 = &e;
};
# branch_pointer_reads: ok
const id := fn(a: $T) -> T { return a; };
const some := fn(a: $T) -> ?T { return a; };
const pair := fn(a: $T, b: T) -> T { return b; };
const S := struct { x: u32; };
const S.get := fn(self: *S, b: $T) -> T { return b; };
const f := fn(c: b8, m: *mut u32[2], r: *u32[2], s: *S) {
    let mut a := id({ r[..].start }); a = 7;
    let mut b := id({ m[..].start }); b = 7;
    let mut d := id(if c { r[..].start } else { m[..].start }); d = 7;
    let mut e := id(switch c { case true: m[..].start; case false: m[1..].start; }); e = 7;
    let mut g := id(block:here { if c { break here m[..].start; } let q := 1; m[..].start }); g = 7;
    let mut h := some({ m[..].start }); h = .some(7);
    let mut i := pair({ m[..].start }, { r[..].start }); i = 7;
    let mut j := s.get({ m[..].start }); j = 7;
};
# branch_pointer_of_overload_reads: ok
const id := fn(a: $T) -> T { return a; };
const pick := fn(n: s32, v: *u32) -> *u32 { return v; };
const pick := fn(n: u64, v: *u32) -> u64 { return n; };
const f := fn(c: b8, v: u32) {
    let mut a := id(pick(3, &v)); a = 7;
    let mut b := id({ pick(3, &v) }); b = 7;
    let mut d := id(if c { pick(3, &v) } else { pick(4, &v) }); d = 7;
};
# branch_pointer_beside: ok
const larger := fn(a: $T, b: T) -> T { return b; };
const opt := fn(a: ?$T, b: T) -> T { return b; };
const f := fn(p: *u32, v: u8, w: u64) {
    let mut a: u32[3] = .{ 1, 2, 3 };
    larger(1, { a[..].start }); larger(1, a[..].start);
    let mut b := larger({ a[..].start }, v); b = 7;
    let d := opt({ a[..].start }, p); let d_known: **u32 = &d;
    let e := larger({ a[..] }, a[1..]); let e_known: *Slice(*u32) = &e;
};
# branch_binds_before_what_follows: N0009 N0009
const larger := fn(a: $T, b: T) -> T { return b; };
const f := fn(w: u64) {
    let mut a: u32[3] = .{ 1, 2, 3 };
    larger(a[..].start, w);
    larger({ a[..].start }, w);
};
# operand_branches_shifted: ok
const f := fn(c: b8, v: u16) {
    let a: u8 = 1 << (if c { 2 } else { 3 }); let b: u8 = (if c { 1 } else { 2 }) << 3;
    let d: u64 = (if c { 1 } else { 2 }) << ({ 40 }); let e: u8 = ({ 1 << v }) | (({ 2 }) << v) | (1 << ({ 3 }));
    let g: ?u16 = 1 << ({ { 2 } }); let h := v + (1 << ({ 3 })); let h_known: *u16 = &h;
    let mut x: u8 = 1; x += 1 << ({ 2 }); x = ({ 1 }) << ({ 2 });
};
const K: u8 = 1 << (if true { 2 } else { 3 });
const main := fn() { f(true, K); };
# operand_branches_shifted_misfits: N0010 N0010
const f := fn(c: b8) { let a: u8 = 1 << (if c { 300 } else { 3 }); let b: u8 = ({ 256 }) << 1; };
# operand_branches_shifted_into_nothing: N0042 N0042 N0042
const f := fn(c: b8, n: u8) { let a := 1 << n; let b := (if c { 1 } else { 2 }) << 1; let d := ({ 1 << n }) + 2; };
# operand_branches_told_by_place: ok
const mk := fn() -> u8 { return 1; };
const mk := fn() -> u16 { return 1; };
const over := fn(a: u8) -> R1 { return .{}; };
const over := fn(a: String) -> R2 { return .{}; };
const f := fn(c: b8, k: u16) {
    let a: u8 = 2 - mk(); let b: u8 = 2 - ({ mk() }); let d: u16 = (if c { mk() } else { mk() }) * 2;
    let e: u8 = (if c { mk() } else { 1 }) + ({ mk() }); is_1(over(2 - ({ mk() }))); let g := k - ({ mk() });
    let g_known: *u16 = &g; let h: u8 = ({ 3 }) + ({ mk() }) - ({ 1 });
};
# operand_branches_told_by_nothing: N0018 N0018
const mk := fn() -> u8 { return 1; };
const mk := fn() -> u16 { return 1; };
const f := fn() { let a := 2 - mk(); let b := 2 - ({ mk() }); };
# operand_branches_shifted_into_no_overload: N0012 N0009
const over := fn(a: Slice(*u32)) -> u8 { return 1; };
const over := fn(a: f32) -> u16 { return 1; };
const one := fn(a: Slice(*u32)) { };
const f := fn(n: u8) { over(1 << n); one(1 << n); };
# branches_meet_where_no_type_is_told: ok
const mk := fn(a: s32) -> s32 { return a; };
const mk := fn(a: u64) -> u64 { return a; };
const pick := fn(n: s32, v: *u32) -> *u32 { return v; };
const pick := fn(n: u64, v: *u32) -> u64 { return n; };
const wrap := fn(a: ?$T, b: T) -> T { return b; };
const pair := fn(a: $T, b: T) -> T { return b; };
const f := fn(c: b8, v: u32) {
    let mut a: u32[2] = .{ 1, 2 };
    let b: f64 = 2 - ({ mk(3) }); let d := wrap(({ mk(4) }) + ({ mk(3) }), 5); let d_known: *s32 = &d;
    let e := v << ({ pick(3, &v) }); let e_known: *u32 = &e; let g := wrap({ a[1..] }, a[..]);
    let g_known: *Slice(*u32) = &g; let mut h := pair(3, ({ pick(3, &v) }) + ({ pick(3, &v) })); h = 7;
};
# a_call_of_several_types_meets_in_none: N0018 N0009
const mk := fn(a: s32) -> s32 { return a; };
const mk := fn(a: u64) -> u64 { return a; };
const f := fn(w: u8) { let a := w - mk(3); let b: f64 = 2 - mk(3); };
# operand_branches_divide_whole: ok
const take := fn(a: f64) -> u8 { return 1; };
const take := fn(a: u16) -> u16 { return a; };
const f := fn(c: b8) {
    let a: u32 = ({ 7 }) / 2 * 2;
    let d: f64 = ({ 5.0 }) / 2; let e := take(({ 5 }) / 2); let e_known: *u16 = &e;
    let g: f64 = (if c { 5 / 2 } else { 1 }) * 2;
};
# operand_branches_divide_whole_into_no_float: N0015 N0015 N0015 N0015
const f := fn(c: b8) {
    let a: f64 = ({ 5 }) / 2; let b: f32 = 1 + 5 / (if c { 2 } else { 3 }); let d := ({ 5 }) / 2 + 0.5;
    let e: f64 = ({ ({ 5 }) / 2 });
};
# branches_convert: ok
const M := distinct u8;
const S := struct { v: s32; };
const S.(_) := fn(v: s32) -> S { return S.{ v = v }; };
const f := fn(c: b8) {
    let a := u64.(if c { 1 } else { 5_000_000_000 }); let a_known: *u64 = &a; let b := f32.(({ 1 }));
    let b_known: *f32 = &b; let d := u8.(({ 1 }) + 2); let d_known: *u8 = &d; let e := M.(({ 1 }));
    let g := S.(({ 1 }));
};
# branches_convert_out_of_range: N0011 N0010
const f := fn(c: b8) { let a := u8.(if c { 300 } else { 1 }); let b := u8.(300); };
# never_operand: ok
const f := fn(n: s32) -> s32 { let w := s64.(if n == 0 { return 1; } else { return 2; }); let big := w > 3; return 5; };
const g := fn(n: s32) -> s32 { let x: u8 = (1 + loop { return 3; }) * 2; let y := 1 << { return 4; }; return 5; };
const main := fn() { f(1); g(1); };
# never_operand_typed_beside: N0009
const f := fn(y: s64) -> s32 { let x: u8 = y + { return 3; }; return 5; };
const main := fn() { f(1); };
# never_operand_of_any_type: ok
const Color := enum { red; green; };
const Meters := distinct s32;
const f := fn() -> s32 { let x := Color.red == { return 3; }; return 5; };
const g := fn(m: Meters, v: f32x4) -> s32 { let x := m + { return 3; }; let y := v * { return 4; }; return 5; };
const main := fn() { f(); g(Meters.(1), .{ 1, 2, 3, 4 }); };
# never_operand_of_no_wanted_type: N0009
const Box := struct { v: s32; };
const f := fn() -> s32 { let p: Box = 1 + { return 3; }; return 5; };
const main := fn() { f(); };
# never_index: ok
const f := fn(a: *s32[2], v: f32x4) -> s32 { let x := a[{ return 3; }]; let y := v[{ return 4; }]; return 5; };
const main := fn() { let a := s32[2].{ 1, 2 }; f(&a, .{ 1, 2, 3, 4 }); };
# never_argument: ok
const f := fn(x: s32) -> R1 { return .{}; };
const f := fn(x: u8) -> R2 { return .{}; };
const g := fn(x: s32, y: s32) -> R1 { return .{}; };
const g := fn(x: u8, y: u8) -> R2 { return .{}; };
const a := fn() -> s32 { let r := f({ return 3; }); is_1(r); is_2(r); return 5; };
const b := fn(y: u8) -> s32 { let r := g(y, { return 3; }); is_2(r); return 5; };
const main := fn() { a(); b(1); };
# never_argument_typed_beside: N0009
const g := fn(x: s32, y: s32) -> R1 { return .{}; };
const g := fn(x: u8, y: u8) -> R2 { return .{}; };
const b := fn(y: u8) -> s32 { let r := g(y, { return 3; }); is_1(r); return 5; };
const main := fn() { b(1); };
# never_argument_of_one_parameter: ok
const same := fn(x: $T, y: T) -> T { return x; };
const f := fn() -> s32 { let x: u8 = same({ return 3; }, 1); let y := same(2, { return 3; }); return y; };
const main := fn() { f(); };
# never_argument_too_few: N0012
const f := fn(x: s32, y: s32) { };
const f := fn(x: u8, y: u8) { };
const a := fn() -> s32 { f({ return 3; }); return 5; };
const main := fn() { a(); };
# never_argument_behind_ambiguous: N0018
const g := fn(x: s32, y: s32) { };
const g := fn(x: u8, y: u8) { };
const h := fn() -> s32 { return 1; };
const h := fn() -> u8 { return 1; };
const a := fn() -> s32 { g(h(), { return 3; }); return 5; };
const main := fn() { a(); };
# never_beside_a_false_clause: N0012
const P := struct { x: s32; y: s32; };
const add := fn(x: $T, y: s32) -> T requires T: Addable { return x; };
const f := fn() -> s32 { let p := P.{ x = 1, y = 2 }; let x := add(p, { return 3; }); return 5; };
const main := fn() { f(); };
# never_beside_a_false_type: N0012
const add := fn(x: $T, y: s32) -> T requires T == u8 { return x; };
const f := fn(x: s32) -> s32 { let y := add(x, { return 3; }); return 5; };
const main := fn() { f(1); };
# never_beside_false: N0012
const add := fn(x: $T, y: s32) -> T requires false { return x; };
const f := fn(x: s32) -> s32 { let y := add(x, { return 3; }); return 5; };
const main := fn() { f(1); };
# never_of_a_type_beside_a_false_clause: N0012
const pair := fn(x: $T, y: $U) -> T requires T == u8 and U == s32 { return x; };
const f := fn(x: s32) -> s32 { let y := pair(x, { return 3; }); return 5; };
const main := fn() { f(1); };
# never_of_a_type_that_a_clause_asks_for: ok
const pair := fn(x: $T, y: $U) -> T requires T == s32 and U == s32 { return x; };
const f := fn(x: s32) -> s32 { let y: s32 = pair(x, { return 3; }); return 5; };
const main := fn() { f(1); };
# never_beside_candidates_that_all_miss: N0012
const add := fn(x: $T, y: s32) -> T requires T == b8 { return x; };
const add := fn(x: u8, y: s32) -> u8 { return x; };
const f := fn() -> s32 { let y := add(300, { return 3; }); return 5; };
const main := fn() { f(); };
# never_given_as_a_type: N0012
const size := fn(T: type) -> s32 requires T == u8 { return 1; };
const main := fn() { let x := size(noreturn); };
# never_called_with_good: N0017 N0017 N0017 N0017 N0017
const over := fn(x: s32) -> s32 { return x; };
const over := fn(x: u8) -> u8 { return x; };
const exit := fn(status: s32) -> noreturn { loop {} };
const f := fn(a: *s32[2]) -> s32 {
    if a[0] == 0 { let x := ({ return 3; })(1); }
    if a[0] == 1 { let x := (exit(1))(1); }
    if a[0] == 2 { let x := (1 + ({ return 3; }))(1); }
    if a[0] == 3 { let x := a[{ return 3; }](1); }
    if a[0] == 4 { let x := over({ return 3; })(1); }
    return 5;
 };
const main := fn() { let a := s32[2].{ 1, 2 }; f(&a); };
# never_called_with_wrong: N0017 N0008 N0017 N0008 N0017 N0008 N0017 N0008 N0017 N0008
const over := fn(x: s32) -> s32 { return x; };
const over := fn(x: u8) -> u8 { return x; };
const exit := fn(status: s32) -> noreturn { loop {} };
const f := fn(a: *s32[2]) -> s32 {
    if a[0] == 0 { let x := ({ return 3; })(missing); }
    if a[0] == 1 { let x := (exit(1))(missing); }
    if a[0] == 2 { let x := (1 + ({ return 3; }))(missing); }
    if a[0] == 3 { let x := a[{ return 3; }](missing); }
    if a[0] == 4 { let x := over({ return 3; })(missing); }
    return 5;
 };
const main := fn() { let a := s32[2].{ 1, 2 }; f(&a); };
# never_called_with_literal: N0017 N0017 N0017 N0017 N0017
const over := fn(x: s32) -> s32 { return x; };
const over := fn(x: u8) -> u8 { return x; };
const exit := fn(status: s32) -> noreturn { loop {} };
const f := fn(a: *s32[2]) -> s32 {
    if a[0] == 0 { let x := ({ return 3; })(.{ x = 1 }, .red); }
    if a[0] == 1 { let x := (exit(1))(.{ x = 1 }, .red); }
    if a[0] == 2 { let x := (1 + ({ return 3; }))(.{ x = 1 }, .red); }
    if a[0] == 3 { let x := a[{ return 3; }](.{ x = 1 }, .red); }
    if a[0] == 4 { let x := over({ return 3; })(.{ x = 1 }, .red); }
    return 5;
 };
const main := fn() { let a := s32[2].{ 1, 2 }; f(&a); };
# never_receiver: ok
const f := fn() -> s32 { let x := ({ return 3; }).sum(1); return 5; };
const main := fn() { f(); };
# never_receiver_with_wrong: N0008
const f := fn() -> s32 { let x := ({ return 3; }).sum(missing); return 5; };
const main := fn() { f(); };
# never_receiver_with_literal: N0042 N0042
const f := fn() -> s32 { let x := ({ return 3; }).sum(.{ x = 1 }, .red); return 5; };
const main := fn() { f(); };
# never_operand_of_numbers_characters_and_texts: ok
const K := distinct s32;
const O := distinct s32;
const O.(_ + _) := fn(a: O, b: O) -> O { return a; };
const O.(-_) := fn(a: O) -> O { return a; };
const f := fn(n: s32, k: K, o: O) -> s32 {
    if n == 0 { let x := 1 +% { return 3; }; }
    if n == 1 { let x := n -% { return 3; }; }
    if n == 2 { let x := ({ return 3; }) *% 2; }
    if n == 3 { let x := -({ return 3; }); }
    if n == 4 { let x := 1 +% -({ return 3; }); }
    if n == 5 { let x := 'a' + { return 3; }; }
    if n == 6 { let x := ({ return 3; }) - 'a'; }
    if n == 7 { let x := 'a' +% { return 3; }; }
    if n == 8 { let x := 'a' == { return 3; }; }
    if n == 9 { let x := k + { return 3; }; }
    if n == 10 { let x := ({ return 3; }) +% k; }
    if n == 11 { let x := k == { return 3; }; }
    if n == 12 { let x := o + { return 3; }; }
    if n == 13 { let x := -(o + { return 3; }); }
    if n == 14 { let x := "a" == { return 3; }; }
    if n == 15 { let x := ({ return 3; }) == "a"; }
    return ~({ return 3; });
 };
const main := fn() { f(1, K.(1), O.(1)); };
# never_operand_beside_an_own_operator: N0009
const O := distinct s32;
const O.(_ + _) := fn(a: O, b: O) -> b8 { return true; };
const f := fn(o: O) -> s32 { let x: s32 = o + { return 3; }; return 5; };
const main := fn() { f(O.(1)); };
"#;

/// One program of the table.
struct Case {
    name: String,
    outcome: String,
    source: String,
}

/// The programs of the table, and the one whose call has more result types than a table shows.
fn cases() -> Vec<Case> {
    let blocks = TABLE.split("\n# ").skip(1);
    let mut cases: Vec<Case> = blocks
        .map(|block| {
            let (title, source) = block.split_once('\n').expect("a program stands under its title");
            let (name, outcome) = title.split_once(": ").expect("a title holds the outcome");
            Case { name: name.to_owned(), outcome: outcome.to_owned(), source: format!("{source}\n") }
        })
        .collect();
    let overloads: String =
        (0..40).map(|index| format!("const D{index} := distinct u32;\n") + &make_of(index)).collect();
    let main = "const main := fn() { let x: D7 = make(make(1)); let y: D39 = make(1) + make(2); };\n";
    cases.push(Case { name: "results_many".to_owned(), outcome: "ok".to_owned(), source: overloads + main });
    cases
}

fn make_of(index: u32) -> String {
    format!("const make := fn(v: D{index}) -> D{index} {{ return v; }};\n")
}

/// The program with its declarations the other way around.
fn reversed(source: &str) -> String {
    let mut declarations: Vec<String> = Vec::new();
    for line in source.lines() {
        match declarations.last_mut() {
            Some(declaration) if line.starts_with([' ', '}']) => {
                declaration.push('\n');
                declaration.push_str(line);
            }
            _ => declarations.push(line.to_owned()),
        }
    }
    declarations.reverse();
    declarations.join("\n") + "\n"
}

/// The outcome of a program as the table writes it, and the errors behind it.
fn outcome(platform: &Platform, source: &str) -> (String, String) {
    let (_, code, diagnostics) = check_run(platform, format!("scope main;\n\n{HEADER}{source}").as_bytes());
    let errors = diagnostics.iter().filter(|diagnostic| diagnostic["severity"] == "error");
    let codes: Vec<&str> = errors.filter_map(|diagnostic| diagnostic["code"].as_str()).collect();
    let messages: Vec<&str> = diagnostics.iter().filter_map(|diagnostic| diagnostic["message"].as_str()).collect();
    let outcome = match (code, codes.as_slice()) {
        (0, []) => "ok".to_owned(),
        (_, []) => "stop".to_owned(),
        (_, codes) => codes.join(" "),
    };
    (outcome, messages.join("; "))
}

#[test]
fn an_argument_is_judged_by_its_place_and_by_what_is_bound() {
    let platform = platform_with_std(Seed(0));
    let mut wrong: Vec<String> = Vec::new();
    for case in cases() {
        for (order, source) in [("as written", case.source.clone()), ("reversed", reversed(&case.source))] {
            let (found, messages) = outcome(&platform, &source);
            if found != case.outcome {
                wrong.push(format!("{} {order}: wanted {}, found {found}: {messages}", case.name, case.outcome));
            }
        }
    }
    assert!(wrong.is_empty(), "{SOURCE_PATH}\n{}", wrong.join("\n"));
}

/// An operator over branches waits with those below it, and its questions walk them without recursion, R-261.
#[test]
fn a_chain_of_operators_over_branches_has_any_length() {
    let platform = platform_with_std(Seed(0));
    for (first, next) in [("({ 1 })", " + 1"), ("({ 1 })", " | (1 << n)"), ("({ mk() })", " + 1")] {
        let chain = format!("{first}{}", next.repeat(5_000));
        let source = format!(
            "const mk := fn() -> u8 {{ return 1; }};\nconst mk := fn() -> u16 {{ return 1; }};\n\
             const f := fn(n: u8) {{ let a: u16 = {chain}; }};\n"
        );
        assert_eq!(outcome(&platform, &source), ("ok".to_owned(), String::new()), "{first}{next}");
    }
}

/// A `$T` binds left to right among the typed arguments, R-084, so the error at one names the first of them.
#[test]
fn an_argument_that_misses_a_bound_type_names_the_one_that_bound_it() {
    let platform = platform_with_std(Seed(0));
    let source =
        "const f := fn(a: $T, b: T, c: T) { };\nconst g := fn(v: u8, w: u32) { f(3, v, w); f(\"s\", v, v); };\n";
    let told = "`b` says what `T` is";
    let messages = [format!("expected `u8`, found `u32`: {told}"), format!("expected `u8`, found a literal: {told}")];
    assert_eq!(outcome(&platform, source), ("N0009 N0009".to_owned(), messages.join("; ")));
}

#[test]
fn the_functions_chosen_and_the_errors_are_the_same_on_each_count_of_threads() {
    // A program that stops at a later phase would end the check of all.
    let cases: Vec<Case> = cases().into_iter().filter(|case| case.outcome != "stop").collect();
    let mut files: Vec<(String, String)> = Vec::new();
    let mut imports = String::new();
    for (index, case) in cases.iter().enumerate() {
        imports.push_str(&format!("const case_{index} := scope \"case_{index}\";\n"));
        files.push((format!("case_{index}.nl"), format!("scope case_{index};\n\n{HEADER}{}", case.source)));
    }
    files.push(("main.nl".to_owned(), format!("scope main;\n\n{imports}\nconst main := fn() {{ }};\n")));
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, text)| (name.as_str(), text.as_bytes())).collect();
    let main = crate::case_write(&Platform::real(), "argument_judging_threads", &files).join("main.nl");
    let run = |threads: &str| {
        let words = ["check", crate::word(&main), "-format", "short", "-compiler_threads", threads];
        let ended = nya_run(&Platform::real(), &words);
        (ended.code, ended.output, ended.error)
    };
    let expected = run("1");
    for (index, case) in cases.iter().enumerate().filter(|(_, case)| case.outcome != "ok") {
        let file = format!("case_{index}.nl");
        assert!(expected.1.contains(&file) || expected.2.contains(&file), "{} has its error", case.name);
    }
    for threads in ["2", "8", "32"] {
        assert_eq!(run(threads), expected, "{threads} threads");
    }
}
