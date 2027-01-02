//! The instances of generics: which types they take and how often a body's error is reported.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::Code;
use harness::sim::{FileSystem, Platform, RealFileSystem, Seed, SimulatedConsole};

use super::super::check::{
    SOURCE_PATH, check_error_text, check_one_error, check_run, check_text, checked, codes_and_lines,
    diagnostic_location, diagnostic_text, errors_at, line_containing, one_error_at, platform_with_std, primary_line,
    program_run, severity_lines, source_line_of,
};
use super::super::meta::facts_hold;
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

/// An alias means what it names, R-210, so a parameter of a type `type` has by another name is a compile time one.
#[test]
fn an_alias_of_type_declares_a_compile_time_parameter() {
    let source = "scope main;

const io := scope \"std/io\";
const Kind := type;
const Again := Kind;
const Box := struct(T: Kind) { value: T; };
const Pair := union(T: (Again), U: type) { left: T; right: U; };
const Shape := struct {};
const Shape.Item: Kind;
const Row := struct { value: u32; };
const Row.Item := u32;
const same := fn(T: Kind, value: T) -> T requires T: Integer { return value; };
const shaped := fn(row: $T) -> T requires T: Shape { return row; };

const main := fn() {
    let box := Box(u32).{ value = 3 };
    let pair: Pair(u32, b8) = .left(4);
    let left: u32 = switch pair { case .left(value): value; case .right(_): 0; };
    let row := shaped(Row.{ value = 1 });
    if same(u32, box.value) + row.value + left == 8 { io.println(\"eight\"); }
};
";
    let run = program_run("alias_of_type", source);
    assert_eq!((run.code, run.stdout.as_str()), (0, "eight\n"), "{}", run.stderr);
    let platform = platform_with_std(Seed(0));
    let as_value = "scope main;\n\nconst Kind := type;\nconst main := fn() {\n    let kind := Kind;\n};\n";
    let message = one_error_at(&platform, as_value, "let kind");
    assert!(message.contains("`Kind` is a type, used as a value"), "{message}");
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
/// caller's place. One level is read: a pointer to a pointer binds the inner one.
#[test]
fn a_bare_parameter_binds_what_a_pointer_points_to() {
    let body = "    let mut x: u32 = 5;
    let inner: *u32 = &x;
    let holder := Holder.{ count = 1 };
    let from_reading := same(&x);
    let from_writing := same(&mut x);
    let from_method := holder.pass(&x);
    let held := same(&inner);
    x = 9;
";
    let copies = "from_reading == 5 and from_writing == 5 and from_method == 5";
    assert_pointer_program("bare_pointee", body, &format!("{copies} and *held == 9"));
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

const GENERIC_STACK: &str = "scope main;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity];
    top: T;
    count: u64;
};

const top_of := fn(stack: Stack(u32, 16)) -> u32 {
    return stack.top;
};

const top_again := fn(stack: Stack(u32, 16)) -> u32 {
    return top_of(stack);
};
";

const GENERIC_STACK_OTHER_CAPACITY: &str = "scope main;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity];
    top: T;
    count: u64;
};

const top_of := fn(stack: Stack(u32, 16)) -> u32 {
    return stack.top;
};

const top_small := fn(stack: Stack(u32, 8)) -> u32 {
    return top_of(stack);
};
";

const GENERIC_STACK_OTHER_ELEMENT: &str = "scope main;

const Stack := struct(T: type, capacity: u64) {
    items: T[capacity];
    top: T;
    count: u64;
};

const top_of := fn(stack: Stack(u64, 16)) -> u32 {
    return stack.top;
};
";

#[test]
fn r051_generic_struct_instantiates_once_per_set_of_type_and_value_arguments() {
    let (code, diagnostics) = check_text(GENERIC_STACK);
    assert_eq!((code, diagnostics.len()), (0, 0), "`Stack(u32, 16)` written twice is one instance: {diagnostics:?}");
    let (code, diagnostics) = check_text(GENERIC_STACK_OTHER_CAPACITY);
    assert_eq!((code, diagnostics.len()), (1, 1), "`Stack(u32, 8)` is another instance: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_STACK_OTHER_CAPACITY, "return top_of(stack);"))),
        "the error is at the argument"
    );
    let (code, diagnostics) = check_text(GENERIC_STACK_OTHER_ELEMENT);
    assert_eq!((code, diagnostics.len()), (1, 1), "`top` of `Stack(u64, 16)` is a u64, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_STACK_OTHER_ELEMENT, "return stack.top;"))),
        "the error is at the field read"
    );
}

const GENERIC_SHAPE: &str = "scope main;

const Shape := union(T: type) {
    circle: T;
    point;
};

const radius := fn(shape: Shape(u32)) -> u32 {
    return switch shape {
        case .circle(value): { value };
        case .point: { 0 };
    };
};

const radius_again := fn(shape: Shape(u32)) -> u32 {
    return radius(shape);
};
";

const GENERIC_SHAPE_WIDE: &str = "scope main;

const Shape := union(T: type) {
    circle: T;
    point;
};

const radius := fn(shape: Shape(u64)) -> u32 {
    switch shape {
        case .circle(value): {
            return value;
        };
        case .point: {};
    }
    return 0;
};
";

const GENERIC_SHAPE_OTHER_INSTANCE: &str = "scope main;

const Shape := union(T: type) {
    circle: T;
    point;
};

const radius := fn(shape: Shape(u32)) -> u32 {
    return switch shape {
        case .circle(value): { value };
        case .point: { 0 };
    };
};

const radius_flag := fn(shape: Shape(b8)) -> u32 {
    return radius(shape);
};
";

#[test]
fn r051_generic_union_instantiates_over_its_type_parameter() {
    let (code, diagnostics) = check_text(GENERIC_SHAPE);
    assert_eq!((code, diagnostics.len()), (0, 0), "`Shape(u32)` binds its payload as a u32: {diagnostics:?}");
    let (code, diagnostics) = check_text(GENERIC_SHAPE_WIDE);
    assert_eq!((code, diagnostics.len()), (1, 1), "the payload of `Shape(u64)` is a u64, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_SHAPE_WIDE, "return value;"))),
        "the error is at the payload's return"
    );
    let (code, diagnostics) = check_text(GENERIC_SHAPE_OTHER_INSTANCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "`Shape(b8)` is no `Shape(u32)`: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(GENERIC_SHAPE_OTHER_INSTANCE, "return radius(shape);"))),
        "the error is at the argument"
    );
}

const BOUND_FROM_ARGUMENT: &str = "scope main;

const Box := struct(T: type) {
    item: T;
};

const unbox := fn(box: Box($T)) -> T {
    return box.item;
};

const number := fn(box: Box(u32)) -> u32 {
    return unbox(box);
};

const flag := fn(box: Box(b8)) -> b8 {
    return unbox(box);
};
";

const BOUND_FROM_ARGUMENT_WIDE: &str = "scope main;

const Box := struct(T: type) {
    item: T;
};

const unbox := fn(box: Box($T)) -> T {
    return box.item;
};

const number := fn(box: Box(u64)) -> u32 {
    return unbox(box);
};
";

#[test]
fn r051_dollar_type_in_a_parameter_binds_from_the_argument_type() {
    let (code, diagnostics) = check_text(BOUND_FROM_ARGUMENT);
    assert_eq!((code, diagnostics.len()), (0, 0), "`Box($T)` binds `T` from each argument: {diagnostics:?}");
    let (code, diagnostics) = check_text(BOUND_FROM_ARGUMENT_WIDE);
    assert_eq!((code, diagnostics.len()), (1, 1), "`unbox` of a `Box(u64)` returns a u64, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(BOUND_FROM_ARGUMENT_WIDE, "return unbox(box);"))),
        "the error is at the call's return"
    );
}

#[test]
fn r048_phantom_parameters_make_distinct_types_of_one_layout() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Texture := struct {};
const Mesh := struct {};
const Euro := struct {};
const Dollar := struct {};

const Id := struct(T: type) {
    index: u32;
};

const Money := distinct(Currency: type) s64;

const layouts := fn() {
    assert meta.size_of(Id(Texture)) == meta.size_of(u32);
    assert meta.size_of(Id(Texture)) == meta.size_of(Id(Mesh));
    assert meta.size_of(Money(Euro)) == meta.size_of(s64);
};

const mixed := fn(texture: Id(Texture), price: Money(Euro)) {
    let same_texture: Id(Texture) = texture;
    let mesh: Id(Mesh) = texture;
    let same_price: Money(Euro) = price;
    let dollars: Money(Dollar) = price;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "two phantom instances never mix: {diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let mesh:"), source_line_of(source, "let dollars:")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "one error per mixed phantom, the layouts equal: {diagnostics:?}"
    );
}

#[test]
fn r051_dollar_parameters_bind_at_compile_time_from_arguments() {
    let source = r#"scope main;

const Stack := struct(T: type, capacity: u64) {
    count: u64;
};

const Meters := struct {};
const Seconds := struct {};
const Tagged := distinct(Tag: type) u64;

const capacity_of := fn(stack: *Stack($T, $capacity)) -> u64 {
    return capacity;
};

const repeat := fn($count: u64, $label: String) -> u64 {
    return count;
};

const geometry := scope {
    pub const area := fn(width: u64, height: u64) -> u64 {
        return width * height;
    };
};

const area_of := fn(shapes: scope, side: u64) -> u64 {
    return shapes.area(side, side);
};

const absent := fn() -> ?$T {
    return .none;
};

const calls := fn(runtime: u64) {
    let stack: Stack(u32, 16) = .{ count = 0 };
    let sixteen := capacity_of(&stack);
    let three := repeat(3, "three");
    let nine := area_of(geometry, 3);
    let nothing: ?u32 = absent();
    let length: Tagged(Meters) = 5;
    let time: Tagged(Seconds) = length;
    let unknown := repeat(runtime, "runtime");
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let time:"), source_line_of(source, "let unknown")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "distinct(...) instances differ, a `scope` parameter and a `$T` the expected type binds check, and a run time \
         value never binds a $ parameter: {diagnostics:?}"
    );
}

/// R-051 makes `$` on a `scope` parameter an error too, but R-238 shows `$s: scope` as the way to pass a scope as a
/// compile time argument; that half waits for the designer's answer, `TODO.md`, Questions.
#[test]
fn r051_dollar_on_a_type_parameter_is_an_error_whose_fix_drops_it() {
    let source = "scope main;\n\nconst zero_sized := fn($T: type) -> u64 {\n    return 0;\n};\n";
    let (code, diagnostics) = checked(source);
    assert_eq!((code, severity_lines(&diagnostics)), (1, errors_at(&[3])), "`$T: type` is one error: {diagnostics:?}");
    let dollar = source.find("$T: type").expect("the source holds the parameter") as u64;
    let edits = diagnostics[0]["edits"].as_array().cloned().unwrap_or_default();
    assert_eq!(edits.len(), 1, "one fix: {diagnostics:?}");
    assert_eq!((edits[0]["applicability"].as_str(), edits[0]["text"].as_str()), (Some("certain"), Some("")));
    let span = &edits[0]["span"];
    assert_eq!(
        (span["byte_start"].as_u64(), span["byte_end"].as_u64()),
        (Some(dollar), Some(dollar + 1)),
        "the fix drops the `$` alone"
    );
}

#[test]
fn r052_generic_type_requires_trails_its_body_and_names_the_failed_entry() {
    let source = r#"scope main;

const Ring := struct(T: type, capacity: u64) {
    count: u64;
} requires capacity > 0 and capacity <= 64;

const Ranged := distinct(minimum: u32, maximum: u32) u32 requires minimum <= value and value <= maximum;

const Sorted := struct(T: type, n: u64) {
    count: u64;
} requires T: Ordered and n > 0;

const uses := fn() {
    let fine: Ring(u32, 8) = .{ count = 0 };
    let empty: Ring(u32, 0) = .{ count = 0 };
    let huge: Ring(u32, 65) = .{ count = 0 };
    let level: Ranged(1, 5) = 3;
    let past: Ranged(1, 5) = 7;
    let ordered: Sorted(u32, 4) = .{ count = 0 };
    let floats: Sorted(f32, 4) = .{ count = 0 };
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let empty:"),
        source_line_of(source, "let huge:"),
        source_line_of(source, "let past:"),
        source_line_of(source, "let floats:"),
    ]);
    assert_eq!(severity_lines(&diagnostics), expected, "each failing use is one error: {diagnostics:?}");
    let named = [
        ("capacity > 0", "capacity <= 64"),
        ("capacity <= 64", "capacity > 0"),
        ("value <= maximum", "minimum <= value"),
        ("T: Ordered", "n > 0"),
    ];
    for (diagnostic, (failed, held)) in diagnostics.iter().zip(named) {
        let text = diagnostic_text(diagnostic);
        assert!(text.contains(failed) && !text.contains(held), "the error names `{failed}` alone: {text}");
    }
}

#[test]
fn r084_bindings_from_arguments_then_expected_type_then_literals() {
    let source = r#"scope main;

const meta := scope "std/meta";

const pick := fn(first: $T, second: T) -> T {
    return second;
};

const made := fn() -> $Item {
    return meta.zero(Item);
};

const doubled := fn(value: $T) -> T {
    return value + value;
};

const calls := fn(narrow: u8, count: u32) {
    let picked: u8 = pick(1, narrow);
    let zero: u32 = made();
    let twice: u32 = doubled(count);
    let wide := pick(300, narrow);
    let unknown := made();
    let text := doubled("text");
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let mut lines = severity_lines(&diagnostics);
    lines.sort();
    let mut expected = errors_at(&[
        source_line_of(source, "return value + value"),
        source_line_of(source, "let wide"),
        source_line_of(source, "let unknown"),
    ]);
    expected.sort();
    assert_eq!(
        lines, expected,
        "300 meets `T` bound to u8, an unbound `$Item` is an error, and `String` has no `+` in its instance: \
         {diagnostics:?}"
    );
    let unbound =
        diagnostics.iter().find(|diagnostic| primary_line(diagnostic) == Some(source_line_of(source, "let unknown")));
    let unbound = unbound.map(diagnostic_text).unwrap_or_default();
    assert!(unbound.contains("Item"), "the error names the unbound parameter: {unbound}");
}

#[test]
fn r084_unbound_parameters_default_and_postponed_literals_wait_for_their_type() {
    let source = r#"scope main;

const pick := fn(first: $T, second: T) -> T {
    return second;
};

const mapped := fn(value: $T, $step: fn(item: T) -> T) -> T {
    return step(value);
};

const calls := fn(count: u32) {
    let defaulted := pick(1, 2);
    let same: s32 = defaulted;
    let narrow: s16 = defaulted;
    let stepped := mapped(count, fn(item) item + 1);
    let kept: u32 = stepped;
    let shrunk: u16 = stepped;
    let waited := mapped(5, fn(item) item + 1);
    let waited_same: s32 = waited;
    let waited_narrow: s16 = waited;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let narrow"),
        source_line_of(source, "let shrunk"),
        source_line_of(source, "let waited_narrow"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`T` left unbound by two literals defaults to `s32`; a postponed literal takes `u32` once `count` binds `T`; \
         one whose `T` no typed argument binds waits for the literal `5` to default it to `s32`: {diagnostics:?}"
    );
}

#[test]
fn r084_generic_body_checked_at_its_definition_without_instances() {
    let source = "scope main;\n\nconst never_called := fn(value: $T) -> T {\n    return missing;\n};\n";
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[4])),
        "names are checked once at the definition, with no instance: {diagnostics:?}"
    );
}

#[test]
fn r084_shape_entries_join_with_plus_and_a_failed_membership_names_the_missing_part() {
    let source = r#"scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;

const Named := struct {
    name: String;
};

const Rock := struct {
    mass: u32;
};

const Rock.weight := fn(item: *Rock) -> u32 {
    return item.mass;
};

const Feather := struct {
    name: String;
};

const unique := fn(value: $T) -> T
requires T: Ordered + Hashable
{
    return value;
};

const heaviest := fn(item: *$T) -> u32
requires T: Weighted
{
    return item.weight();
};

const label := fn(item: *$T) -> String
requires T: Named
{
    return item.name;
};

const calls := fn(rock: Rock, feather: Feather, ratio: f32) {
    let kept := unique(u32.(3));
    let lost := unique(ratio);
    let mass := heaviest(&rock);
    let weightless := heaviest(&feather);
    let named := label(&feather);
    let unnamed := label(&rock);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let lost"),
        source_line_of(source, "let weightless"),
        source_line_of(source, "let unnamed"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a call is checked by membership alone, one error per call a type fails: {diagnostics:?}"
    );
    let texts: Vec<String> = diagnostics.iter().map(diagnostic_text).collect();
    assert!(texts[0].contains("T: Ordered + Hashable"), "the failed entry is named: {}", texts[0]);
    assert!(
        texts[1].contains("Weighted") && texts[1].contains("weight"),
        "the error names the shape and the missing function: {}",
        texts[1]
    );
    assert!(
        texts[2].contains("Named") && texts[2].contains("name"),
        "the error names the shape and the missing field: {}",
        texts[2]
    );
}

#[test]
fn r084_shaped_body_checked_once_at_its_definition_against_what_its_shapes_grant() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Total := distinct(T: type) T requires T: Addable;

const Total.combine := fn(left: Total($T), right: Total(T)) -> Total(T) {
    return left + right;
};

const keep := fn(value: $T) -> T
requires T: Ordered
{
    return value;
};

const sized := fn(value: $T) -> u64
requires T: Ordered
{
    let copy := value;
    let passed := keep(copy);
    return meta.size_of(T);
};

const doubled := fn(value: $T) -> T
requires T: Ordered
{
    return value + value;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "return value + value")])),
        "`Total.combine` adds under its type's `requires T: Addable`, `type` grants copying, passing on and \
         `size_of`, and `+` under `T: Ordered` alone fails at the definition with no instance: {diagnostics:?}"
    );
}

#[test]
fn r084_unroll_for_copies_and_compile_time_arms_resolve_per_instance() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Small := struct {
    low: u8;
    high: u16;
};

const Labelled := struct {
    count: u32;
    label: String;
};

const field_sum := fn(value: $T) -> u64
requires T: Structure
{
    let mut total: u64 = 0;
    unroll for field in meta.fields(T) {
        total += u64.(meta.field_get(value, field));
    }
    return total;
};

const describe := fn(value: u8) -> u64 {
    return 8;
};

const width := fn(value: $T) -> u64
requires T: Ordered
{
    if T == u8 {
        return describe(value);
    }
    return 0;
};

const main := fn() {
    let small: Small = .{ low = 1, high = 2 };
    let labelled: Labelled = .{ count = 3, label = "three" };
    let three := field_sum(small);
    let broken := field_sum(labelled);
    let eight := width(small.low);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "total += u64.(")])),
        "in bodies whose shapes make the definition check final, only the `label` copy of the `Labelled` instance \
         fails, and the `T == u8` arm resolves `describe(value)` to `describe(u8)` for the `u8` instance: \
         {diagnostics:?}"
    );
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("Labelled"), "the error names the instance: {text}");
    assert!(!text.contains("Small"), "the `Small` instance checks: {text}");
}

#[test]
fn r311_parameters_take_only_keyable_values() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Pointed := struct(target: *u8) {
    count: u64;
};

const Boxed := struct(value: meta.Any) {
    count: u64;
};

const Filter := struct(cutoff: f32) {
    gain: f32;
};

const Label := struct(name: String) {
    width: u32;
};

const Mode := enum u8 {
    fast;
    slow;
};

const Range := struct {
    low: u32;
    high: u32;
};

const geometry := scope {
    pub const unit := fn() -> u64 {
        return 1;
    };
};

const step := fn(value: u64) -> u64 {
    return value + 1;
};

const ByMode := struct(mode: Mode) {
    count: u64;
};

const ByFlag := struct(flag: b8) {
    count: u64;
};

const ByLetter := struct(letter: char) {
    count: u64;
};

const ByScope := struct(shapes: scope) {
    count: u64;
};

const ByFunction := struct(advance: fn(value: u64) -> u64) {
    count: u64;
};

const ByRange := struct(range: Range) {
    count: u64;
};

const ByPair := struct(pair: (u32, u32)) {
    count: u64;
};

const BySizes := struct(sizes: u32[2]) {
    count: u64;
};

const uses := fn() {
    let mode: ByMode(.fast) = .{ count = 1 };
    let flag: ByFlag(true) = .{ count = 1 };
    let letter: ByLetter('a') = .{ count = 1 };
    let scoped: ByScope(geometry) = .{ count = 1 };
    let advanced: ByFunction(step) = .{ count = 1 };
    let ranged: ByRange(.{ low = 1, high = 2 }) = .{ count = 1 };
    let paired: ByPair((1, 2)) = .{ count = 1 };
    let sized: BySizes(.{ 1, 2 }) = .{ count = 1 };
    let filtered: Filter(0.5) = .{ gain = 1.0 };
    let labelled: Label("ok") = .{ width = 2 };
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected =
        errors_at(&[source_line_of(source, "struct(target: *u8)"), source_line_of(source, "struct(value: meta.Any)")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a raw pointer and a `meta.Any` parameter are errors at the declaration, and an enum, `b8`, `char`, \
         `scope`, a function by its declaration, a float, a `String`, and a struct, tuple and array of keyable \
         values each key a type: {diagnostics:?}"
    );
}

#[test]
fn r311_float_and_string_arguments_key_by_content_and_bits() {
    let source = r#"scope main;

const Filter := struct(cutoff: f32) {
    gain: f32;
};

const Label := struct(name: String) {
    width: u32;
};

const ZERO: f32 = 0.0;
const NAN_POSITIVE: f32 = ZERO / ZERO;
const NAN_NEGATIVE: f32 = -NAN_POSITIVE;

const identities := fn() {
    let zero: Filter(0.0) = .{ gain = 1.0 };
    let same: Filter(0.0) = zero;
    let negative: Filter(-0.0) = zero;
    let quiet: Filter(NAN_POSITIVE) = .{ gain = 1.0 };
    let signed: Filter(NAN_NEGATIVE) = quiet;
    let named: Label("ok") = .{ width = 2 };
    let renamed: Label("ok") = named;
    let other: Label("no") = named;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let negative"), source_line_of(source, "let other")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`Filter(0.0)` and `Filter(-0.0)` are two types, two NaNs of different sign bits one, equal strings one: \
         {diagnostics:?}"
    );
}

#[test]
fn r311_function_arguments_key_by_declaration_and_instance() {
    let source = r#"scope main;

const identity := fn(value: $T) -> T {
    return value;
};

const step := fn(value: u64) -> u64 {
    return value + 1;
};

const ByFunction := struct(advance: fn(value: u64) -> u64) {
    count: u64;
};

const ByUnary := struct(T: type, advance: fn(value: T) -> T) {
    count: u64;
};

const identities := fn() {
    let kept: ByFunction(identity) = .{ count = 1 };
    let same: ByFunction(identity) = kept;
    let stepped: ByFunction(step) = kept;
    let wide: ByUnary(u64, identity) = .{ count = 1 };
    let again: ByUnary(u64, identity) = wide;
    let narrow: ByUnary(u32, identity) = wide;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let stepped"), source_line_of(source, "let narrow")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a generic function's instance keys a type as a plain function does: one instance one type, another \
         declaration or another instance of `identity` another type: {diagnostics:?}"
    );
}

/// Holds that `diagnostic` is its code's golden, R-145: `tests/diagnostics/<code>.nl` holds `source`, and checking it
/// `-format human`, as `tests/diagnostics.rs` renders every golden, gives `<code>.expected` byte for byte. The code is
/// allocated at first use, R-145, so the gate cannot name the file's text ahead of it; what the rendering must hold is
/// stated here instead: one error, its `-->` line at `line` of the golden, naming the depth `64` and the growing
/// argument `Element[2]`.
fn depth_error_matches_its_golden(diagnostic: &serde_json::Value, source: &str, line: u64) {
    let code = diagnostic["code"].as_str().expect("the diagnostic has a code");
    let files = RealFileSystem::new();
    let golden = Path::new("tests/diagnostics").join(format!("{code}.nl"));
    let golden_source = files.read(&golden).unwrap_or_else(|_| panic!("{} holds the golden", golden.display()));
    assert_eq!(String::from_utf8_lossy(&golden_source), source, "the golden of {code} is this program");
    let expected = files.read(&golden.with_extension("expected")).unwrap_or_default();
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(&golden, source.as_bytes()).expect("the simulated file system writes");
    let path = golden.to_string_lossy().into_owned();
    cli::run(&["check".to_owned(), path.clone(), "-format".to_owned(), "human".to_owned()], &platform);
    let rendered = String::from_utf8_lossy(&console.output()).into_owned();
    assert_eq!(rendered, String::from_utf8_lossy(&expected), "the depth error renders as its golden");
    let head = format!("error[{code}]: ");
    assert_eq!(rendered.matches("error[").count(), 1, "the golden renders one error: {rendered}");
    assert!(rendered.starts_with(&head), "the golden opens with its error: {rendered}");
    assert!(
        rendered.contains(&format!(" --> {path}:{line}:")),
        "the error points at the growing argument's line: {rendered}"
    );
    assert!(
        rendered.contains("64") && rendered.contains("Element[2]"),
        "the rendering names the depth 64 and the growing argument `Element[2]`: {rendered}"
    );
}

#[test]
fn r311_instantiation_nests_at_most_64_unless_limit_depth_raises_it() {
    let growing = r#"scope main;

const Nested := struct(Element: type) {
    inner: ?*Nested(Element[2]);
};

const deep := fn() {
    let nested: Nested(u8) = .{ inner = .none };
};
"#;
    let (code, diagnostics) = checked(growing);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(growing, "inner: ?*Nested(Element[2])")])),
        "polymorphic recursion is one error at the growing argument: {diagnostics:?}"
    );
    let text = diagnostic_text(&diagnostics[0]);
    assert!(
        text.contains("64") && text.contains("Element[2]"),
        "the error names the depth and the growing argument: {text}"
    );
    depth_error_matches_its_golden(&diagnostics[0], growing, source_line_of(growing, "inner: ?*Nested(Element[2])"));
    let limited = growing.replace("};\n\nconst deep", "} limit depth 12;\n\nconst deep");
    let (code, diagnostics) = checked(&limited);
    assert_eq!((code, diagnostics.len()), (1, 1), "the lowered bound fails the same way: {diagnostics:?}");
    let text = diagnostic_text(&diagnostics[0]);
    assert!(
        text.contains("12") && !text.contains("64") && text.contains("Element[2]"),
        "`limit depth 12` sets the bound the error names: {text}"
    );
}

#[test]
fn r311_error_inside_an_instance_names_innermost_four_and_outermost() {
    let source = r#"scope main;

const level_one := fn(value: $T) -> T {
    return level_two(value);
};

const level_two := fn(value: $T) -> T {
    return level_three(value);
};

const level_three := fn(value: $T) -> T {
    return level_four(value);
};

const level_four := fn(value: $T) -> T {
    return level_five(value);
};

const level_five := fn(value: $T) -> T {
    return level_six(value);
};

const level_six := fn(value: $T) -> T {
    return value + value;
};

const main := fn() {
    let text := level_one("text");
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "return value + value")])),
        "the error is found inside the innermost instance: {diagnostics:?}"
    );
    let notes: Vec<String> = diagnostics[0]["notes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter_map(|note| note["text"].as_str().map(str::to_owned))
        .filter(|text| text.contains("level_"))
        .collect();
    assert_eq!(notes.len(), 5, "one instantiation note each for the innermost four and the outermost: {notes:?}");
    let mut instances: Vec<String> = notes
        .iter()
        .map(|note| {
            let start = note.find("level_").expect("the note names a level");
            note[start..]
                .chars()
                .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
                .collect()
        })
        .collect();
    instances.sort();
    assert_eq!(
        instances,
        ["level_five", "level_four", "level_one", "level_six", "level_three"],
        "each note names, first, one instance of the innermost four and the outermost, and none `level_two`'s, which \
         lies between: {notes:?}"
    );
}

#[test]
fn r374_underscore_leaves_a_parameter_open_as_a_constructor() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Pair := struct(A: type, B: type) {
    first: A;
    second: B;
};

const WithCount := Pair(_, u64);
const Both := Pair(_, _);

const Lift := fn(M: fn(T: type) -> type, A: type) -> type {
    return M(A);
};

const rewrapped := fn(value: $M($A)) -> M(u16) {
    return meta.zero(M(u16));
};

const payload := fn(value: $M($A)) -> A {
    return meta.zero(A);
};

const sections := fn(pair: Pair(u8, u64)) {
    let counted: WithCount(u8) = pair;
    let applied: Pair(_, u64)(u8) = pair;
    let both: Both(u8, u64) = pair;
    let lifted: Lift(WithCount, u8) = pair;
    let swapped: Both(u64, u8) = pair;
    let unary: Lift(Both, u8) = pair;
    let wide: Pair(u16, u64) = rewrapped(pair);
    let narrow: Pair(u16, u8) = rewrapped(pair);
    let first: u8 = payload(pair);
    let second: s8 = payload(pair);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let swapped"),
        source_line_of(source, "let unary"),
        source_line_of(source, "let narrow"),
        source_line_of(source, "let second"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a section applies as its constructor, two `_` keep their order, a two-parameter section is no \
         `fn(T: type) -> type`, and `$M($A)` over a `Pair(u8, u64)` binds `M` to `Pair(_, u64)` and `A` to the \
         first `type` parameter, `u8`: {diagnostics:?}"
    );
}

#[test]
fn r374_section_leaves_a_later_or_a_type_parameter_open_beside_values() {
    let source = r#"scope main;

const meta := scope "std/meta";

const Pair := struct(A: type, B: type) {
    first: A;
    second: B;
};

const Stack := struct(T: type, capacity: u64) {
    count: u64;
    top: T;
};

const Trailing := Pair(u8, _);
const Four := Stack(_, 4);

const rewrapped := fn(value: $M($A)) -> M(u16) {
    return meta.zero(M(u16));
};

const payload := fn(value: $M($A)) -> A {
    return meta.zero(A);
};

const sections := fn(pair: Pair(u8, u64), stack: Stack(u32, 4)) {
    let trailing: Trailing(u64) = pair;
    let applied: Pair(u8, _)(u64) = pair;
    let mismatched: Pair(u8, _)(u8) = pair;
    let four: Four(u32) = stack;
    let direct: Stack(_, 4)(u32) = stack;
    let eight: Stack(_, 8)(u32) = stack;
    let top: u32 = payload(stack);
    let wrong_top: s32 = payload(stack);
    let widened: Stack(u16, 4) = rewrapped(stack);
    let resized: Stack(u16, 8) = rewrapped(stack);
    let first: u8 = payload(pair);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let mismatched"),
        source_line_of(source, "let eight"),
        source_line_of(source, "let wrong_top"),
        source_line_of(source, "let resized"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`Pair(u8, _)(u64)` is `Pair(u8, u64)`, `Stack(_, 4)(u32)` is `Stack(u32, 4)`, and `$M($A)` over a \
         `Stack(u32, 4)` binds `A` to its one `type` parameter, `u32`, and `M` to `Stack(_, 4)`: {diagnostics:?}"
    );
}

#[test]
fn r083_two_tables_give_two_types_and_one_table_one() {
    let source = b"scope main;

const Order := struct {
    less: fn(left: u32, right: u32) -> b8;
};

const Ranked := struct(order: Order) {
    best: u32 = 0;
};

const ascending: Order = .{ less = fn(left, right) left < right };
const descending: Order = .{ less = fn(left, right) left > right };

const keep := fn(ranked: Ranked(ascending)) -> u32 {
    return ranked.best;
};

const total := fn() -> u32 {
    let low: Ranked(ascending) = .{};
    let high: Ranked(descending) = .{};
    return keep(low) + keep(high);
};
";
    let outcome = crate::check_source(source);
    assert_eq!(
        (outcome.code, outcome.error_lines()),
        (1, vec![21]),
        "a descending table for an ascending one: {:?}",
        outcome.errors()
    );
}

#[test]
fn r083_a_type_built_around_a_table_calls_that_tables_functions() {
    let source = b"scope main;

const io := scope \"std/io\";

const Order := struct {
    less: fn(left: u32, right: u32) -> b8;
};

const Ranked := struct(order: Order) {
    best: u32 = 0;
};

const Ranked.pick := fn(ranked: *Ranked($order), left: u32, right: u32) -> u32 {
    if order.less(left, right) {
        return left;
    }
    return right + ranked.best;
};

const ascending: Order = .{ less = fn(left, right) left < right };
const descending: Order = .{ less = fn(left, right) left > right };

const main := fn() {
    let low: Ranked(ascending) = .{};
    let high: Ranked(descending) = .{};
    io.println(f\"{low.pick(3, 5)} {high.pick(3, 5)}\");
};
";
    let outcome = crate::run_source("r083_table", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "3 5\n"), "{:?}", outcome.errors());
}

const UNROLLED: &str = "const Counted := struct {};

const Pair := struct {
    #Counted.{}
    count: u32;
    flag: b8;
};

const counted_sum := fn(pair: Pair) -> u32 {
    let mut total: u32 = 0;
    unroll for field in meta.fields(Pair) {
        if let .some(_) := meta.tag_find(field, Counted) {
            total += meta.field_get(pair, field);
        }
    }
    return total;
};

const Triple := struct {
    first: u8;
    second: u16;
    third: u32;
};

const before_second := fn() -> u64 {
    let mut seen: u64 = 0;
    unroll for field in meta.fields(Triple) {
        if field.name == \"second\" {
            break;
        }
        seen += 1;
    }
    return seen;
};

const except_second := fn() -> u64 {
    let mut seen: u64 = 0;
    unroll for field in meta.fields(Triple) {
        if field.name == \"second\" {
            continue;
        }
        seen += 1;
    }
    return seen;
};
";

#[test]
fn r075_unroll_for_copies_its_body_per_element_and_drops_a_compile_time_none_arm() {
    let platform = platform_with_std(Seed(0));
    facts_hold(
        &platform,
        UNROLLED,
        &["before_second() == 1", "except_second() == 2", "counted_sum(.{ count = 4, flag = true }) == 4"],
    );
    let head = "scope main;\n\nconst meta := scope \"std/meta\";\n\n";
    let checked_arm = format!(
        "{head}{}",
        UNROLLED.replacen(
            "if let .some(_) := meta.tag_find(field, Counted) {",
            "if meta.tag_find(field, Counted) is .some(_) {",
            1
        )
    );
    check_one_error(&platform, checked_arm.as_bytes(), "total += meta.field_get", "the `flag` copy adds a b8 to a u32");
    let plain = format!(
        "{head}{UNROLLED}\nconst plain_sum := fn(pair: Pair) -> u32 {{\n    let mut sum: u32 = 0;\n    \
         for field in meta.fields(Pair) {{\n        sum += meta.field_get(pair, field);\n    }}\n    return sum;\n}};\n"
    );
    check_one_error(
        &platform,
        plain.as_bytes(),
        "sum += meta.field_get",
        "a plain `for` over a constant stays a run time loop",
    );
}
