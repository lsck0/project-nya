//! The instances of generics: which types they take and how often a body's error is reported.

use frontend::diagnostic::Code;
use harness::sim::Seed;

use super::super::check::{check_error_text, check_run, codes_and_lines, platform_with_std, program_run};
use super::depth::errors_marked;
use super::indexing::body_check;

/// A generic type that holds itself by value over an ever larger argument has no two instances that are one, so it is
/// no cycle of R-198: it instantiates itself without end, R-311.
#[test]
fn a_type_held_by_value_over_ever_larger_arguments_is_endless() {
    let platform = platform_with_std(Seed(0));
    let source = "scope main;\n\nconst Nest := struct(T: type) { inner: Nest(*T); };\n\
                  const f := fn(value: Nest(u8)) { };\n";
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec!["N0050".to_owned()]), "{diagnostics:?}");
}

/// An error in a generic body is one, at the body, however many instances the program reaches.
#[test]
fn a_generic_body_s_error_is_reported_once() {
    let platform = platform_with_std(Seed(0));
    let declarations = "const add := fn(value: $T) -> T { return value + missing; };\n";
    let body = "    let one: u8 = 1;\n    let two: s32 = 2;\n    let a := add(one);\n    let b := add(two);\n";
    let (code, diagnostics) = body_check(&platform, declarations, body);
    let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
    assert_eq!((code, codes), (1, vec!["N0008".to_owned()]), "{diagnostics:?}");
}

/// A mistake in a signature hides only what depends on it: a call is held to the parameters whose types are known, and
/// to their number, R-142.
#[test]
fn a_mistaken_signature_hides_no_independent_error_of_its_calls() {
    let source = "scope main;

const twice := fn(count: u64, other: Lost) -> Absent {
    return count;
};

const main := fn() {
    twice(true, 1);
    twice(1, true);
    twice(1);
};
";
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    let places = codes_and_lines(&diagnostics);
    let expected =
        [(Code::NameUnknown, 3), (Code::NameUnknown, 3), (Code::TypeMismatch, 8), (Code::ArgumentsInvalid, 10)];
    assert_eq!((code, places), (1, expected.map(|(code, line)| (code.to_string(), line)).to_vec()), "{diagnostics:?}");
}

/// A `T: type` is known at compile time and no local, R-051: a constant of the body that names it waits, also where its
/// type or its value stands further in.
#[test]
fn a_constant_of_a_body_that_names_a_type_parameter_waits() {
    for constant in
        ["const C := other(T);", "const C: T = 1;", "const C := struct { x: T; };", "const C := fn(x: T) { };"]
    {
        let source = format!(
            "scope main;\n\nconst other := fn(T: type) -> u64 {{\n    return 3;\n}};\n\n\
             const f := fn(T: type) {{\n    {constant}\n}};\n\nconst main := fn() {{\n    f(u8);\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P5\n"), "{constant}");
    }
}

/// A type a call gives waits where only a later phase tells which one it is: a compile time parameter around the
/// constant that holds the call, R-210, or a function that computes a type, whose own phase comes first. A number stays
/// no type.
#[test]
fn a_type_argument_known_only_later_waits() {
    const CALLED: &str = "const other := fn(T: type) -> u64 {\n    return 3;\n};\n\n";
    const KIND: &str = "const kind := fn(T: type) -> type {\n    return u8;\n};\n\n";
    for (kind, declared, phase) in [
        ("", "const f := fn(value: $T) {\n    const C := other(T);\n};", "P5"),
        (KIND, "const E := kind(u8);\nconst f := fn(value: $T) {\n    const C := other(E);\n};", "P3"),
        (KIND, "const f := fn(value: $T) {\n    const E := kind(T);\n    const C := other(E);\n};", "P3"),
    ] {
        let source = format!(
            "scope main;\n\n{CALLED}{kind}{declared}\n\n\
             const main := fn() {{\n    let value: u8 = 1;\n    f(value);\n}};\n"
        );
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors), (2, format!("nya check: not supported yet: {phase}\n")), "{declared}");
    }
    let source = format!("scope main;\n\n{CALLED}const E := 3;\nconst f := fn() {{\n    other(E);\n}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0017".to_owned(), 9)]), "{diagnostics:?}");
}

/// What stands where a type goes and is none is an error and no form of a later phase: a value given for a type
/// parameter, `$T` outside a signature, and a parameter of the result alone that the call's place does not bind, R-084.
#[test]
fn a_mistaken_type_of_a_generic_is_an_error_at_its_place() {
    let stack = "const Stack := struct(T: type, capacity: u64) { items: T[capacity] = .{}; };";
    let empty = format!("{stack}\nconst empty := fn() -> Stack($T, 8) {{ return .{{}}; }};");
    let keep = "const keep := fn(value: $T) -> T { let kept: $T = value; return kept; };";
    for (declarations, statements, mistakes) in [
        (stack, "let scores: Stack(\"four\", 8) = .{};", vec![("N0017", "\"four\"")]),
        (stack, "let scores: 4 = 4;", vec![("N0017", "4")]),
        (&empty, "let scores := empty();", vec![("N0042", "empty")]),
        (&empty, "let scores: Stack(u8, 8) = empty();", vec![]),
        (keep, "keep(true);", vec![("N0017", "$T")]),
        ("const Held := struct { value: $T; };", "", vec![("N0017", "$T")]),
    ] {
        let found = errors_marked(declarations, statements);
        let found: Vec<(&str, &str)> = found.iter().map(|(code, text)| (code.as_str(), text.as_str())).collect();
        assert_eq!(found, mistakes, "{declarations} {statements}");
    }
}

/// The arguments of a type constructor in another order than it declares them are told which order that is.
#[test]
fn a_value_for_a_type_parameter_names_the_parameter() {
    let source = "scope main;\n\nconst Stack := struct(T: type, capacity: u64) { items: T[capacity] = .{}; };\n\n\
                  const main := fn() {\n    let scores: Stack(4, u32) = .{};\n};\n";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(code, 1, "{diagnostics:?}");
    assert_eq!(diagnostics[0]["message"], "`Stack` takes a type for `T`, found `4`");
    let help = "`Stack` is declared over `(T: type, capacity: u64)`, in this order";
    assert!(diagnostics[0].to_string().contains(help), "{diagnostics:?}");
}

/// Runs `source` as the program `name` and asserts that it prints `ok` alone.
pub(super) fn assert_prints_ok(name: &str, source: &str) {
    let run = program_run(name, source);
    assert_eq!((run.code, run.stdout.as_str()), (0, "ok\n"), "{source}\n{}", run.stderr);
}

const POINTER_FUNCTIONS: &str = "scope main;

const io := scope \"std/io\";

const same := fn(value: $T) -> T {
    return value;
};

const second := fn(left: $T, right: T) -> T {
    return right;
};

const last := fn(left: $T, right: $T) -> T {
    return right;
};

const typed := fn(T: type, value: T) -> T {
    return value;
};

const in_slice := fn(held: Slice($T), value: T) -> T {
    return value;
};

const Holder := struct { count: u32; };

const Holder.pass := fn(holder: *Holder, value: $T) -> T {
    return value;
};

";

/// Runs `body` over `POINTER_FUNCTIONS`, printing `ok` where `condition` holds.
fn assert_pointer_program(name: &str, body: &str, condition: &str) {
    let report = format!("    if {condition} {{\n        io.println(\"ok\");\n    }}\n");
    assert_prints_ok(name, &format!("{POINTER_FUNCTIONS}const main := fn() {{\n{body}{report}}};\n"));
}

/// A bare `$T` given a pointer binds what it points to and reads it, R-283, so the function holds a copy and never the
/// caller's place.
#[test]
fn a_bare_parameter_binds_what_a_pointer_points_to() {
    let body = "    let mut x: u32 = 5;
    let holder := Holder.{ count = 1 };
    let from_reading := same(&x);
    let from_writing := same(&mut x);
    let from_method := holder.pass(&x);
    x = 9;
";
    assert_pointer_program("bare_pointee", body, "from_reading == 5 and from_writing == 5 and from_method == 5");
}

/// One level is read, R-283: a pointer to a pointer binds the inner one.
#[test]
fn a_bare_parameter_reads_one_pointer() {
    let body = "    let mut x: u32 = 5;
    let inner: *u32 = &x;
    let held := same(&inner);
    x = 9;
";
    assert_pointer_program("bare_one_level", body, "*held == 9");
}

/// An argument is held against the type its `T` is bound to already, in either order, R-283; a `T` that is a pointer
/// takes the pointer itself.
#[test]
fn a_pointer_is_read_where_its_parameter_is_bound() {
    let body = "    let mut x: u32 = 5;
    let y: u32 = 7;
    let p: *u32 = &y;
    let values: Array(u32, 1) = .{ 3 };
    let held := typed(*u32, &x);
    let of_slice := in_slice(values[..], &x);
    x = 9;
    let sum := second(y, p) + second(p, x) + last(x, p) + last(p, p);
";
    assert_pointer_program("bare_bound", body, "sum == 30 and *held == 9 and *of_slice == 9");
}

/// The variable of a `for` over a slice is a pointer, R-194, which a bound `T` reads beside a literal and a value.
#[test]
fn the_pointer_of_a_loop_is_read_where_its_parameter_is_bound() {
    let body = "    let values: Array(u32, 3) = .{ 4, 9, 2 };
    let mut sum: u32 = 0;
    for value in values {
        sum = sum + second(sum, value) + second(value, 1);
    }
";
    assert_pointer_program("bare_loop", body, "sum == 18");
}

/// A type's parameter is of `type`, written as itself, or of `u64` under any name, in parentheses or not.
#[test]
fn the_type_of_a_type_s_parameter_is_resolved() {
    let platform = platform_with_std(Seed(0));
    let program = |declarations: &str| {
        format!(
            "scope main;\n\n{declarations}\n\nconst main := fn() {{\n    let held := Held(u8, 3).{{ x = 1 }};\n}};\n"
        )
    };
    for declarations in [
        "const Size := u64;\nconst Held := struct(T: type, count: Size) { x: T; };",
        "const Held := struct(T: (type), count: (u64)) { x: T; };",
    ] {
        let (_, code, diagnostics) = check_run(&platform, program(declarations).as_bytes());
        assert_eq!((code, diagnostics.len()), (0, 0), "{declarations}: {diagnostics:?}");
    }
    let taken = program("const type := u32;\nconst Held := struct(T: type, count: u64) { x: T; };");
    let (_, code, diagnostics) = check_run(&platform, taken.as_bytes());
    assert_eq!((code, codes_and_lines(&diagnostics)), (1, vec![("N0030".to_owned(), 3)]), "{diagnostics:?}");
}
