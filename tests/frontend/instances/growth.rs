//! `crates/frontend/src/instances/growth.rs`: which types and calls instantiate over ever larger arguments, R-311.

use super::super::check::depth::{checked, errors_marked, program};

/// `count` functions that each call all of them, over a pair of their argument and over an optional of it.
fn functions_growing_in_two_ways(count: usize) -> String {
    let calls: String = (0..count)
        .map(|to| {
            format!(" let pair{to} := (value, value); f{to}(pair{to}); let held{to}: ?T = value; f{to}(held{to});")
        })
        .collect();
    (0..count).map(|from| format!("const f{from} := fn(value: $T) {{{calls} }};\n")).collect()
}

/// The most work a check of any endless program below takes; one without instances takes a few hundred.
const ENDLESS_WORK_MAX: u64 = 10_000;

/// In however many ways a program's instances grow, they are one error within bounded work, R-311: those of functions,
/// of the functions a constant or a count of a type runs, and of types held by value.
#[test]
fn a_program_that_grows_in_any_number_of_ways_is_one_error_within_bounded_work() {
    let five_ways = "const f := fn(value: $T) { let e := (value, value); f(e); let a: ?T = value; f(a); \
                     let b: T[2] = .{ value, value }; f(b); let c: ?*T = &value; f(c); let d: T[3] = .{ value, value, value }; f(d); };";
    let grow =
        "const grow := fn(value: $T) -> u64 { let held: ?T = value; return grow(held); };\nconst N: u64 = grow(true);";
    let grow_until = "const grow := fn(value: $T, n: u64) -> u64 { if n == 0 { return 0; } let held: ?T = value; \
                      return grow(held, n - 1); \
                      };\nconst N: u64 = grow(true, 1000000);";
    let nest = "const Nest := struct(T: type) { left: Nest(?T); right: Nest(*T); };";
    let nest_used = format!("{nest}\nconst f := fn(value: Nest(u8)) {{ }};");
    let nest_mutual = "const First := struct(T: type) { left: Second(?T); right: Second(*T); };\n\
                       const Second := struct(T: type) { left: First(?T); right: First(*T); };\n\
                       const f := fn(value: First(u8)) { };";
    let nest_through = "const Keep := struct(T: type) { value: T; };\n\
                        const Nest := struct(T: type) { left: Keep(Nest(?T)); right: Keep(Nest(*T)); };\n\
                        const f := fn(value: Nest(u8)) { };";
    let nest_union = "const Nest := union(T: type) { none; left: (Nest(?T), u8); right: Nest(T[2]); };";
    let [one, two, three, six] = [1, 2, 3, 6].map(functions_growing_in_two_ways);
    for (declarations, statement, marked) in [
        (one.as_str(), "f0(true);", "f0"),
        (&two, "f0(true);", "f1"),
        (&three, "f0(true);", "f2"),
        (&six, "f0(true);", "f5"),
        (five_ways, "f(true);", "f"),
        (grow, "let a := N;", "grow"),
        (grow_until, "let a := N;", "grow"),
        (grow, "let a: u8[N] = .{};", "grow"),
        (nest, "", "Nest"),
        (&nest_used, "", "Nest"),
        (nest_mutual, "", "Second"),
        (nest_through, "", "Nest"),
        (nest_union, "let nest: Nest(u8) = .none;", "Nest"),
    ] {
        let checked = checked(&program(declarations, statement));
        assert_eq!(checked.errors, [("N0050".to_owned(), marked.to_owned())], "{declarations}: {:?}", checked.messages);
        assert!((1..ENDLESS_WORK_MAX).contains(&checked.work), "{declarations}: {}", checked.work);
    }
}

/// A type that holds itself behind a pointer over an ever larger argument is one error where the member writes it,
/// used or not, R-311; an argument that stays, trades its place or is given anew ends.
#[test]
fn a_type_that_grows_its_own_argument_is_one_error() {
    for (declarations, held) in [
        ("const Level := struct(T: type) { value: T; next: ?*Level(Pair(T)); };", "Level"),
        ("const Level := struct(T: type) { same: ?*Level(T); next: ?*Level(T[2]); };", "Level"),
        ("const Tree := union(T: type) { leaf: T; node: *Tree(*T); };", "Tree"),
        ("const Swap := struct(A: type, B: type) { next: ?*Swap(B, A[2]); };", "Swap"),
        ("const Call := struct(T: type) { next: ?fn(value: *Call(?T)); };", "Call"),
        (
            "const First := struct(T: type) { next: ?*Second(T[2]); };\n\
             const Second := struct(T: type) { next: ?*First(T); };",
            "Second",
        ),
    ] {
        assert_eq!(errors_marked(declarations, ""), [("N0050".to_owned(), held.to_owned())], "{declarations}");
    }
    for declarations in [
        "const List := struct(T: type) { value: T; next: ?*List(T); };",
        "const Swap := struct(A: type, B: type) { next: ?*Swap(B, A); pairs: ?*Pair(Pair(A)); };",
        "const Reset := struct(T: type) { value: T; next: ?*Reset(u8[2]); };",
        "const Outer := struct(T: type) { next: ?*Inner(T[2]); };\n\
         const Inner := struct(T: type) { value: T; back: ?*Outer(u8); };",
    ] {
        assert_eq!(errors_marked(declarations, ""), [], "{declarations}");
    }
}
