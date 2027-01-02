//! The entries of a `requires` that are expressions, R-082, R-052: evaluated for each instance, with the error at the
//! call or the type that names one an entry does not hold for.

use std::path::Path;

use harness::sim::Seed;

use super::super::check::{
    CORE_PATH, check_error_text, check_run, checked, codes_and_lines, diagnostic_text, errors_at, platform_with_std,
    severity_lines, source_line_of,
};

const DECLARATIONS: &str = "scope main;

const meta := scope \"std/meta\";

const LIMIT: u64 = 64;

const is_power_of_two := fn(value: u64) -> b8 {
    return value != 0 and (value & (value - 1)) == 0;
};

const Ring := struct(T: type, capacity: u64) {
    first: T;
} requires capacity > 0 and capacity <= LIMIT;

const Table := struct(slots: u64) {
    count: u32;
} requires is_power_of_two(slots) and not (slots == 2 or slots == 4);

const small := fn(value: $T) -> u64 requires meta.size_of(T) <= 8 {
    return meta.size_of(T);
};

const same := fn(left: $T, right: $U) -> b8 requires T == U {
    return true;
};

const NARROW := \"pass a pointer to it\";

const register := fn(value: $T) requires meta.require(meta.size_of(T) <= 8, \"a wide value takes two registers\") {};
const named := fn(value: $T) requires T != b1 and meta.require(meta.size_of(T) <= 8, NARROW) {};
const trapping := fn(value: $T) requires 8 / (meta.size_of(T) - 4) > 0 {};

";

/// An error's line within the checked body, counted from 1, its message and its help.
type Found = (u64, String, Vec<String>);

/// The exit code and each error of `main` with the given body.
fn body_check(body: &str) -> (u8, Vec<Found>) {
    let source = format!("{DECLARATIONS}const main := fn() {{\n{body}}};\n");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let line_before = DECLARATIONS.lines().count() as u64 + 1;
    let lines = codes_and_lines(&diagnostics).into_iter().map(|(_, line)| line.saturating_sub(line_before));
    let texts = diagnostics.iter().map(|diagnostic| {
        let notes = diagnostic["notes"].as_array().cloned().unwrap_or_default();
        let helps = notes.iter().filter(|note| note["kind"] == "help").filter_map(|note| note["text"].as_str());
        (diagnostic["message"].as_str().unwrap_or_default().to_owned(), helps.map(str::to_owned).collect())
    });
    (code, lines.zip(texts).map(|(line, (message, helps))| (line, message, helps)).collect())
}

/// The messages of a scope checked alone.
fn scope_check(declarations: &str) -> Vec<String> {
    let source = format!("scope main;\n\n{declarations}");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    assert_ne!(code, 2, "a form no phase supports yet: {declarations}");
    diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or_default().to_owned()).collect()
}

#[test]
fn an_entry_that_holds_lets_the_instance_through() {
    let (code, found) = body_check(
        "    let ring: Ring(u32, 64) = .{ first = 1 };
    let table: Table(8) = .{ count = 0 };
    let size := small(ring.first);
    let equal := same(size, size);
    register(size);
    named(size);
",
    );
    assert_eq!((code, found.len()), (0, 0), "{found:?}");
}

#[test]
fn an_entry_that_fails_is_one_error_that_names_it_alone() {
    let refused = [
        ("let ring: Ring(u32, 0) = .{ first = 1 };", "`Ring` requires `capacity > 0`, which is false here"),
        ("let ring: Ring(u32, 65) = .{ first = 1 };", "`Ring` requires `capacity <= LIMIT`, which is false here"),
        ("let table: Table(6) = .{ count = 0 };", "requires `is_power_of_two(slots)`, which is false here"),
        ("let table: Table(4) = .{ count = 0 };", "requires `not (slots == 2 or slots == 4)`, which is false here"),
        ("let size := small(wide);", "`small` requires `meta.size_of(T) <= 8`, which is false here"),
        ("let equal := same(wide, narrow);", "`same` requires `T == U`, which is false here"),
        ("trapping(narrow);", "which has no value: it traps with"),
    ];
    for (statement, wanted) in refused {
        let body = format!("    let wide: u128 = 1;\n    let narrow: u32 = 1;\n    {statement}\n");
        let (code, found) = body_check(&body);
        assert_eq!((code, found.len()), (1, 1), "{statement}: {found:?}");
        let (line, message, helps) = &found[0];
        assert_eq!((*line, helps.len()), (3, 0), "{statement}: {found:?}");
        assert!(message.contains(wanted), "{statement}: {message}");
    }
}

#[test]
fn a_failed_require_prints_its_help() {
    let calls = [("register(wide);", "a wide value takes two registers"), ("named(wide);", "pass a pointer to it")];
    for (call, help) in calls {
        let (code, found) = body_check(&format!("    let wide: u128 = 1;\n    {call}\n"));
        assert_eq!((code, found.len()), (1, 1), "{call}: {found:?}");
        assert_eq!((found[0].0, found[0].2.as_slice()), (2, &[help.to_owned()][..]), "{call}: {found:?}");
    }
}

#[test]
fn a_require_outside_a_clause_is_an_error() {
    let (code, found) = body_check("    let held := meta.require(true, \"no\");\n");
    assert_eq!((code, found.len()), (1, 1), "{found:?}");
    assert!(found[0].1.contains("an entry of a `requires` clause"), "{found:?}");
}

const TEXELS: &str = "const is_texel := fn(T: type) -> b8 {
    return is_sampled(T) or T == u32;
};

const is_sampled := fn(T: type) -> b8 {
    return T == f32 or T == f32x4;
};

const Image := struct(Texel: type) { texel: Texel; } requires is_texel(Texel);

const sampled := fn(image: *Image($Texel)) -> Texel requires is_sampled(Texel) {
    return image.texel;
};

const image_of := fn(texel: $T) -> Image(T) {
    return .{ texel = texel };
};

const count_of := fn(T: type, count: u32) -> u32 requires T != b1 {
    return if T == u32 { count } else { 0 };
};

";

#[test]
fn an_entry_calls_a_function_of_types() {
    let programs = [
        "const work := fn(image: Image(f32x4), depth: Image(f32)) {
    let color := sampled(&image);
    let near := sampled(&depth);
};",
        "const work := fn(counts: Image(u32)) {
    let made := image_of(counts.texel);
};",
        "const main := fn() {
    let counted := count_of(u32, 3) + count_of(f32, 3);
};",
    ];
    for program in programs {
        assert_eq!(scope_check(&format!("{TEXELS}{program}\n")), Vec::<String>::new(), "{program}");
    }
}

#[test]
fn a_function_of_types_that_denies_an_entry_is_one_error_at_the_call_or_the_type() {
    let refused = [
        (
            "const work := fn(image: *Image(u32)) { let mixed := sampled(image); };",
            "`sampled` requires `is_sampled(Texel)`, which is false here",
        ),
        ("const work := fn(image: *Image(u8)) {};", "`Image` requires `is_texel(Texel)`, which is false here"),
        (
            "const work := fn(small: u8) { let made := image_of(small); };",
            "`image_of` requires `is_texel(Texel)`, which is false here",
        ),
        ("const main := fn() { let counted := count_of(b1, 3); };", "`count_of` requires `T != b1`"),
        ("const main := fn() { let counted := count_of(u32); };", "this function takes 2 arguments, given 1"),
        ("const main := fn() { let counted := count_of(); };", "this function takes 2 arguments, given 0"),
        ("const twice := fn(T: type, T: type) -> b8 { return true; };", "already has a parameter `T`"),
    ];
    for (program, wanted) in refused {
        let found = scope_check(&format!("{TEXELS}{program}\n"));
        assert_eq!(found.len(), 1, "{program}: {found:?}");
        assert!(found[0].contains(wanted), "{program}: {found:?}");
    }
}

/// What no argument changes is checked where the clause stands, R-084, and a call adds no second error, R-380.
#[test]
fn an_entry_in_error_for_every_instance_is_one_error_where_it_is_written() {
    let refused = [
        ("missing(T)", "missing"),
        ("missing(1) and meta.size_of(T) > 0", "missing"),
        ("meta.size_of(T)", "expected `b8`"),
        ("meta.size_of(T, T) > 0", "arguments"),
        ("meta.size_of(T) > true", "b8"),
        ("is_wide(T, 3)", "this function takes 1 arguments, given 2"),
        ("wide_count(T)", "expected `b8`"),
        ("T", "`T` is a type, used as a value"),
    ];
    let calls = ["", "    f(true);\n", "    f(true);\n    f(1);\n"];
    for (entry, wanted) in refused {
        for call in calls {
            let found = scope_check(&format!(
                "const meta := scope \"std/meta\";
const is_wide := fn(T: type) -> b8 {{ return meta.size_of(T) > 8; }};
const wide_count := fn(T: type) -> u64 {{ return meta.size_of(T); }};
const f := fn(value: $T) requires {entry} {{}};
const main := fn() {{
{call}}};
"
            ));
            assert_eq!(found.len(), 1, "{entry} with {call:?}: {found:?}");
            assert!(found[0].contains(wanted), "{entry} with {call:?}: {found:?}");
        }
    }
}

#[test]
fn an_entry_of_a_type_is_checked_where_it_is_written() {
    let refused = [
        ("struct(T: type, count: u64) { first: T; } requires count", "expected `b8`"),
        ("struct(T: type, count: u64) { first: T; } requires count > missing", "missing"),
        ("union(T: type) { one: T; } requires missing(T)", "missing"),
    ];
    for (declared, wanted) in refused {
        let found = scope_check(&format!("const Held := {declared};\n"));
        assert_eq!(found.len(), 1, "{declared}: {found:?}");
        assert!(found[0].contains(wanted), "{declared}: {found:?}");
    }
}

#[test]
fn an_entry_in_error_for_one_argument_is_the_error_of_the_call() {
    let declarations = "const Metal := struct { mass: u32; };
const Metal.density: u32 = 8;
const Air := struct { mass: u32; };
const sink := fn(value: $T) requires T.density > 1 {};
";
    let call = |name: &str| {
        scope_check(&format!(
            "{declarations}const main := fn() {{\n    let value: {name} = .{{ mass = 1 }};\n    sink(value);\n}};\n"
        ))
    };
    assert_eq!(call("Metal"), Vec::<String>::new());
    let found = call("Air");
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("which is in error"), "{found:?}");
    assert!(found[0].contains("density"), "{found:?}");
}

/// Checking the clause of `f` for `s32` needs that of `f` for `*s32`, and so on: an error at R-311's depth.
#[test]
fn an_entry_that_needs_its_clause_over_ever_larger_types_ends_in_an_error() {
    let source = "scope main;

const f := fn(value: $T) requires g(T) {};
const g := fn(T: type) -> b8 {
    let held: ?T = .none;
    f(held);
    return true;
};
const main := fn() {
    f(1);
};
";
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
    let messages: Vec<&str> = diagnostics.iter().filter_map(|found| found["message"].as_str()).collect();
    assert_eq!((code, messages.len()), (1, 1), "{messages:?}");
    let reason = "which needs itself over ever larger types, and instances nest at most 128 deep";
    assert!(messages[0].ends_with(reason), "{messages:?}");
    assert!(messages[0].len() < 200, "{messages:?}");
}

/// `most` calls what only `most` allows, so neither has an answer: an error, and no endless check.
#[test]
fn an_entry_that_evaluates_the_body_around_its_call_is_an_error() {
    let found = scope_check(
        "const most := fn() -> u64 {
    shifted(true);
    return 32;
};
const shifted := fn(value: $T) requires most() > 8 {};
const main := fn() {
    let held := most();
};
",
    );
    let expected = "`most` needs itself to be computed: `most` needs `shifted`, `shifted` needs `most`";
    assert_eq!(found, [expected], "{found:?}");
}

/// Functions that call each other need nothing of each other, R-198, and a clause that names nothing on the way changes
/// that for neither: the cycle is the one through the constant.
#[test]
fn a_clause_beside_a_cycle_is_no_step_of_it() {
    for (of_f, of_g) in [("", ""), (" requires LIMIT > 0", ""), ("", " requires LIMIT > 0")] {
        let found = scope_check(&format!(
            "const LIMIT: u64 = 4;
const f := fn(n: u64) -> u64{of_f} {{
    return g(n);
}};
const g := fn(n: u64) -> u64{of_g} {{
    let list: u8[N] = .{{ 1, 2 }};
    return f(n);
}};
const N: u64 = f(1);
"
        ));
        let expected = "`N` needs itself to be computed: `N` needs `f`, `f` needs `g`, `g` needs `N`";
        assert_eq!(found, [expected], "{of_f:?} and {of_g:?}: {found:?}");
    }
}

/// A function named in a clause and in the body behind it is a step by the clause.
#[test]
fn an_entry_whose_function_the_body_names_too_is_a_step_of_the_cycle() {
    let found = scope_check(
        "const most := fn() -> u64 {
    shifted(true);
    return 32;
};
const shifted := fn(value: $T) requires most() > 8 {
    let held := most();
};
const main := fn() {
    let held := most();
};
",
    );
    let expected = "`most` needs itself to be computed: `most` needs `shifted`, `shifted` needs `most`";
    assert_eq!(found, [expected], "{found:?}");
}

/// A function that a clause evaluates and whose check needs itself has no value, and since nothing but the clause
/// reaches it, the call has the error.
#[test]
fn an_entry_that_evaluates_a_function_on_a_cycle_is_an_error_at_the_call() {
    let found = scope_check(
        "const meta := scope \"std/meta\";
const f := fn(value: $T) requires g(T) {};
const g := fn(T: type) -> b8 {
    let held: T = meta.default(T);
    f(held);
    return true;
};
const h := fn(value: $T) requires g(T) {};
const main := fn() {
    h(1);
};
",
    );
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(found[0].contains("requires `g(T)`") && found[0].contains("needs itself"), "{found:?}");
}

/// An entry whose error stands elsewhere, where its operators are folded or at a constant it names, adds none, R-380.
#[test]
fn an_entry_whose_error_stands_elsewhere_adds_none_at_the_call() {
    let programs = [
        (
            "const meta := scope \"std/meta\";
const f := fn(value: $T) requires meta.size_of(T) & 1 == 0 {};",
            "f(true);",
            "&",
        ),
        (
            "const LIMIT := 1 + missing;
const Ring := struct(T: type, capacity: u64) { first: T; } requires capacity <= LIMIT;",
            "let ring: Ring(u32, 4) = .{ first = 1 };",
            "missing",
        ),
        (
            "const is_even := fn(value: u64) -> b8 { return missing; };
const Table := struct(slots: u64) { count: u32; } requires is_even(slots);",
            "let table: Table(8) = .{ count = 0 };",
            "missing",
        ),
        (
            "const LIMIT: u64 = missing;
const Table := struct(slots: u64) { count: u32; } requires slots <= LIMIT;",
            "let table: Table(8) = .{ count = 0 };",
            "missing",
        ),
    ];
    for (declarations, statement, wanted) in programs {
        for body in ["", statement] {
            let found = scope_check(&format!("{declarations}\nconst main := fn() {{\n    {body}\n}};\n"));
            assert_eq!(found.len(), 1, "{declarations} with {body:?}: {found:?}");
            assert!(found[0].contains(wanted), "{declarations} with {body:?}: {found:?}");
        }
    }
}

/// No body calls `is_wide`, so the error at the call says what is wrong in it.
#[test]
fn a_function_of_types_in_error_that_only_a_clause_calls_is_named_with_its_error() {
    let declarations = "const is_wide := fn(T: type) -> b8 { return missing; };
const Held := struct(T: type) { first: T; } requires is_wide(T);
const f := fn(value: $T) requires is_wide(T) {};
";
    for statement in ["f(true);", "let held: Held(u32) = .{ first = 1 };"] {
        let found = scope_check(&format!("{declarations}const main := fn() {{\n    {statement}\n}};\n"));
        assert_eq!(found.len(), 1, "{statement}: {found:?}");
        assert!(found[0].contains("`is_wide` is in error: no value named `missing`"), "{statement}: {found:?}");
    }
}

/// A requirement may carry a clause, `Traversable.traverse`'s, R-256, which nothing asks yet: a refusal and no silence.
#[test]
fn a_clause_of_a_function_without_a_body_waits_for_its_phase() {
    let source = "scope main;

const Sized := struct {};
const Sized.measure: fn(value: Self) -> u32 requires missing(Self);
";
    let (code, text) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!((code, text.as_str()), (2, "nya check: not supported yet: P5\n"));
}

#[test]
fn an_entry_past_its_budget_and_a_misplaced_require_name_no_requirement_id() {
    let endless = scope_check(
        "const turned := fn(value: u64) -> b8 {
    let mut count := value;
    while true { count = count + 1; }
    return count == 0;
};
const Table := struct(slots: u64) { count: u32; } requires turned(slots);
const main := fn() {
    let table: Table(8) = .{ count = 0 };
};
",
    );
    assert_eq!(endless.len(), 1, "{endless:?}");
    assert!(endless[0].ends_with("which has no value: it passes what one evaluation may take"), "{endless:?}");
    let (_, misplaced) = body_check("    let held := meta.require(true, \"no\");\n");
    assert_eq!(misplaced.len(), 1, "{misplaced:?}");
    assert!(misplaced[0].1.ends_with("and stands nowhere else"), "{misplaced:?}");
}

/// `nya check` itself reports a mistake in a clause, whether or not anything calls the function, R-084.
#[test]
fn the_command_reports_a_mistake_in_a_clause_at_its_line() {
    for call in ["", "f(true);"] {
        let source = format!(
            "scope main;\n\nconst f := fn(value: $T) requires missing(T) {{}};\nconst main := fn() {{\n    {call}\n}};\n"
        );
        let platform = platform_with_std(Seed(0));
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (1, 1), "{call:?}: {diagnostics:?}");
        let message = diagnostics[0]["message"].as_str().unwrap_or_default();
        assert!(message.contains("no function named `missing`"), "{call:?}: {message}");
        assert_eq!(diagnostics[0]["spans"][0]["line"], 3, "{call:?}: {diagnostics:?}");
    }
}

/// A clause of a file read name by name is checked once where the program names its function, and not at all elsewhere.
#[test]
fn a_mistake_in_a_clause_of_std_is_one_error_where_the_program_names_it() {
    let core_path = Path::new(CORE_PATH);
    let platform = platform_with_std(Seed(0));
    let mut core = platform.files.read(core_path).expect("language/core.nl reads");
    let line = core.iter().filter(|&&byte| byte == b'\n').count() as u64 + 2;
    core.extend_from_slice(b"\npub const asked := fn(value: $T) -> T requires missing(T) { return value; };\n");
    platform.files.write(core_path, &core).expect("the simulated file system writes");
    let check = |body: &str| {
        let source = format!("scope main;\n\nconst main := fn() {{\n{body}}};\n");
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        (code, diagnostics)
    };
    let (code, unnamed) = check("");
    assert_eq!((code, unnamed.len()), (0, 0), "{unnamed:?}");
    for body in ["    let one := asked(true);\n", "    let one := asked(true);\n    let two := asked(one);\n"] {
        let (code, found) = check(body);
        assert_eq!((code, found.len()), (1, 1), "{body}: {found:?}");
        let span = &found[0]["spans"][0];
        assert_eq!((span["file"].as_str(), span["line"].as_u64()), (core_path.to_str(), Some(line)), "{found:?}");
    }
}

/// What a field asks of its constructor's parameters is answered in an instance, which nothing asks yet: a refusal,
/// whether or not the argument would do.
#[test]
fn a_field_that_asks_something_of_a_type_parameter_waits_for_its_phase() {
    let declared = [
        "const Held := struct(T: type) { first: T.Item; };",
        "const Held := struct(T: type) { first: *T.Item; };",
        "const Held := union(T: type) { first: T.Item; };",
        "const Wide := struct(T: type) { first: T; } requires is_wide(T);
const Held := struct(T: type) { first: Wide(T); };",
    ];
    for declaration in declared {
        let source = format!(
            "scope main;\n\nconst is_wide := fn(T: type) -> b8 {{ return T == u64; }};\n{declaration}\n\
             const work := fn(held: *Held(b8)) {{}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!(code, 2, "{declaration}: {diagnostics:?}");
    }
}

/// A clause compares a type with a written one, `*T` and `?*T` among them, and asks an optional pointer what it asks any
/// type: its size is a pointer's, R-254, its kind a union's, and it has no function of what it points to.
#[test]
fn a_clause_asks_pointers_and_optional_ones() {
    const DECLARED: &str = "scope main;

const meta := scope \"std/meta\";

const Named := struct {};
const Named.name: fn(value: Self) -> u32;

const Point := struct { x: u32; };
const Point.name := fn(value: Point) -> u32 { return value.x; };

const pointer := fn(T: type, value: T) requires T == *u32 {};
const writing := fn(T: type, value: T) requires T == (*mut u32) {};
const bare := fn(T: type, value: T) requires T == *mut u32 {};
const optional := fn(value: $T) requires ?*u32 == T {};
const other := fn(T: type, value: T) requires T != ?*u32 and not (T == *u32) {};
const thin := fn(T: type, value: T) requires meta.size_of(T) == 8 {};
const united := fn(T: type, value: T) requires meta.kind(T) is .union {};
const named := fn(value: $T) requires T: Named {};
const Held := struct(T: type) { inner: T; } requires T == ?*u32;

const main := fn() {
    let mut number: u32 = 1;
    let point: Point = .{ x = 1 };
    let at: *u32 = &number;
    let maybe: ?*u32 = at;
    let place: ?*Point = &point;
";
    let holds = "    pointer(*u32, at);\n    writing(*mut u32, &mut number);\n    bare(*mut u32, &mut number);\n    optional(maybe);
    other(u32, number);\n    other(?*Point, place);
    thin(*u32, at);\n    thin(?*u32, maybe);\n    united(?*u32, maybe);\n    named(point);\n    let held: Held(?*u32) = .{ inner = maybe };\n";
    let refused = [
        ("pointer(?*u32, maybe);", "`pointer` requires `T == *u32`, which is false here"),
        ("writing(*u32, at);", "`writing` requires `T == (*mut u32)`, which is false here"),
        ("bare(*u32, at);", "`bare` requires `T == *mut u32`, which is false here"),
        ("optional(at);", "`optional` requires `?*u32 == T`, which is false here"),
        ("optional(place);", "`optional` requires `?*u32 == T`, which is false here"),
        ("other(?*u32, maybe);", "`other` requires `T != ?*u32`, which is false here"),
        ("other(*u32, at);", "`other` requires `not (T == *u32)`, which is false here"),
        ("united(*u32, at);", "requires `meta.kind(T) is .union`, which `*u32` does not meet"),
        ("named(place);", "does not meet `Named`: missing `name`"),
        ("let held: Held(*u32) = .{ inner = at };", "`Held` requires `T == ?*u32`, which is false here"),
    ];
    let errors = |statements: &str| {
        let source = format!("{DECLARED}{statements}}};\n");
        check_run(&platform_with_std(Seed(0)), source.as_bytes()).2
    };
    assert_eq!(errors(holds), Vec::<serde_json::Value>::new());
    for (statement, wanted) in refused {
        let found = errors(&format!("    {statement}\n"));
        assert_eq!(found.len(), 1, "{statement}: {found:?}");
        assert!(found[0]["message"].as_str().is_some_and(|message| message.contains(wanted)), "{statement}: {found:?}");
    }
}

const ALTERNATIVES: &str = "scope main;

const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;
const Named := struct { name: u32; };
const Rock := struct { mass: u32; };
const Rock.weight := fn(rock: *Rock) -> u32 { return rock.mass; };
const Label := struct { name: u32; };

const either := fn(item: $T) requires (T: Weighted or T == b8) {};
const swapped := fn(item: $T) requires (T == b8 or T: Weighted) {};
const nested := fn(item: $T) requires ((T: Weighted or T: Named) or T == b8) and T != b1 {};
const neither := fn(item: $T) requires not T: Weighted and not (T: Named or T == b8) {};
const both := fn(item: $T) requires (T: Weighted and T: Weighted + Named) {};
const Held := struct(T: type) { item: T; } requires (T: Weighted or T == b8);

";

/// A membership test is a boolean, which `not`, `and`, `or` and parentheses combine, R-084.
#[test]
fn a_membership_test_combines_as_any_boolean() {
    let errors = |statement: &str| {
        let locals = "    let rock: Rock = .{ mass = 1 };\n    let label: Label = .{ name = 1 };\n";
        let main = format!("const main := fn() {{\n{locals}    let count: u32 = 1;\n    {statement}\n}};\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), format!("{ALTERNATIVES}{main}").as_bytes());
        assert_ne!(code, 2, "a form no phase supports yet: {statement}");
        let messages = diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or_default());
        messages.map(str::to_owned).collect::<Vec<String>>()
    };
    let held = [
        "either(rock);",
        "either(true);",
        "swapped(rock);",
        "swapped(true);",
        "nested(rock);",
        "nested(label);",
        "nested(true);",
        "neither(count);",
        "let kept: Held(Rock) = .{ item = rock };",
    ];
    for statement in held {
        assert_eq!(errors(statement), Vec::<String>::new(), "{statement}");
    }
    let refused = [
        ("either(count);", "`either` requires `(T: Weighted or T == b8)`, which is false here"),
        ("swapped(label);", "`swapped` requires `(T == b8 or T: Weighted)`, which is false here"),
        ("nested(count);", "requires `((T: Weighted or T: Named) or T == b8)`, which is false here"),
        ("neither(rock);", "`neither` requires `not T: Weighted`, which is false here"),
        ("neither(label);", "`neither` requires `not (T: Named or T == b8)`, which is false here"),
        ("both(rock);", "requires `(T: Weighted and T: Weighted + Named)`, which is false here"),
        ("let kept: Held(u32) = .{ item = count };", "`Held` requires `(T: Weighted or T == b8)`, which is false here"),
    ];
    for (statement, wanted) in refused {
        let found = errors(statement);
        assert_eq!(found.len(), 1, "{statement}: {found:?}");
        assert!(found[0].contains(wanted), "{statement}: {found:?}");
    }
}

#[test]
fn a_membership_test_that_names_no_shape_is_one_error_in_its_clause() {
    let calls = "const main := fn() { taken(u32.(1)); taken(true); };\n";
    for clause in ["(T: Nothing or T == b8)", "not T: Nothing", "(T == b8 or T: Nothing)"] {
        let found = scope_check(&format!("const taken := fn(item: $T) requires {clause} {{}};\n{calls}"));
        assert_eq!(found, ["no shape named `Nothing`"], "{clause}");
    }
}

/// A function without compile time parameters has one answer for its clause, which every use of it asks for, R-240.
#[test]
fn a_clause_that_is_false_without_parameters_is_an_error_at_each_use() {
    let errors = |clause: &str, statement: &str| {
        let locals = "    let rock: Rock = .{ mass = 1 };\n    let gem: Gem = .{ mass = 1 };\n";
        let main = format!("const main := fn() {{\n{locals}    {statement}\n}};\n");
        scope_check(&format!(
            "const Weighted := struct {{}};
const Weighted.weight: fn(item: *Self) -> u32;
const Rock := struct {{ mass: u32; }};
const Rock.weight := fn(rock: *Rock) -> u32 {{ return rock.mass; }};
const Label := struct {{ name: u32; }};
const Gem := struct {{ mass: u32; }};
const LIMIT: u32 = 3;
const taken := fn(item: u32) -> u32 requires {clause} {{ return item; }};
const either := fn(item: u32) -> u32 requires {clause} {{ return item; }};
const either := fn(item: b8) -> u32 {{ return 1; }};
const Gem.cut := fn(gem: *Gem) -> u32 requires {clause} {{ return gem.mass; }};
const Gem.(_) := fn(mass: u32) -> Gem requires {clause} {{ return .{{ mass = mass }}; }};
const applied := fn($step: fn(item: u32) -> u32) -> u32 {{ return step(1); }};
{main}"
        ))
    };
    let uses = [
        ("let found := taken(1);", "`taken`"),
        ("let found := either(LIMIT);", "`either`"),
        ("let found := gem.cut();", "`Gem.cut`"),
        ("let found := Gem.(LIMIT);", "this operator"),
        ("let step := taken;", "`taken`"),
        ("let step: fn(item: u32) -> u32 = either;", "`either`"),
        ("let found := applied(taken);", "`taken`"),
    ];
    for clause in ["not Rock: Weighted", "(Label: Weighted)", "1 > 2", "LIMIT > 1 and LIMIT > 3"] {
        let failing = clause.rsplit(" and ").next().unwrap_or_default();
        for (statement, named) in uses {
            let found = errors(clause, statement);
            assert_eq!(found, [format!("{named} requires `{failing}`, which is false here")], "{clause}: {statement}");
        }
    }
    for literal in ["let step := {};", "let found := applied({});"] {
        let written = "fn(item: u32) -> u32 requires 1 > 2 { return item; }";
        let found = errors("2 > 1", &literal.replace("{}", written));
        assert_eq!(found, ["this function requires `1 > 2`, which is false here"], "{literal}");
    }
    for clause in ["not Label: Weighted", "(Rock: Weighted)", "2 > 1", "LIMIT > 1 and LIMIT > 2"] {
        for (statement, _) in uses {
            assert_eq!(errors(clause, statement), Vec::<String>::new(), "{clause}: {statement}");
        }
    }
}

/// An overload whose clause fails is no candidate, R-186, so one that takes the argument by a conversion is tried next:
/// the choice R-282 makes, and no error of the overload left out.
#[test]
fn an_overload_whose_clause_fails_leaves_the_call_to_one_that_converts() {
    let check = |clause: &str, statement: &str| {
        let source = format!(
            "scope main;

const Rock := struct {{ mass: u32; }};
const widened := fn(item: u8) -> u32 requires {clause} {{ return 1; }};
const widened := fn(item: u32) -> u32 {{ return 2; }};
const read := fn(rock: *mut Rock) -> u32 requires {clause} {{ return 1; }};
const read := fn(rock: *Rock) -> u32 {{ return 2; }};
const apart := fn(item: u8) -> u32 requires {clause} {{ return 1; }};
const apart := fn(item: b8) -> u32 {{ return 2; }};
const main := fn() {{
    let small: u8 = 1;
    let mut rock: Rock = .{{ mass = 1 }};
    {statement}
}};
"
        );
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        let messages = diagnostics.iter().map(|diagnostic| diagnostic["message"].as_str().unwrap_or_default());
        (code, messages.map(str::to_owned).collect::<Vec<String>>())
    };
    let nothing = Vec::<String>::new;
    for statement in ["let found := widened(small);", "let found := read(&mut rock);"] {
        assert_eq!(check("1 > 2", statement), (0, nothing()), "{statement}");
        assert_eq!(check("2 > 1", statement), (0, nothing()), "{statement}");
    }
    let refused = "`apart` requires `1 > 2`, which is false here".to_owned();
    assert_eq!(check("1 > 2", "let found := apart(small);"), (1, vec![refused]));
    assert_eq!(check("1 > 2", "let found := apart(true);"), (0, nothing()));
}

/// A type without compile time parameters is its own one instance, so its declaration has the error, once and whether or
/// not the program names it.
#[test]
fn a_clause_that_is_false_on_a_type_without_parameters_is_one_error_at_its_entry() {
    let shapes = "const Weighted := struct {};
const Weighted.weight: fn(item: *Self) -> u32;
const Rock := struct { mass: u32; };
const Rock.weight := fn(rock: *Rock) -> u32 { return rock.mass; };
const Label := struct { name: u32; };
";
    let uses = "const kept := fn(held: *Held) -> u32 { return 1; };
const main := fn() {
    let held: Held = .{ size = 1 };
    let size := kept(&held);
};
";
    for value in ["struct { size: u32; }", "union { size: u32; other: u8; }"] {
        for (clause, failing) in [
            ("not Rock: Weighted", "not Rock: Weighted"),
            ("(Label: Weighted)", "(Label: Weighted)"),
            ("1 < 2 and 1 > 2", "1 > 2"),
        ] {
            let declared = format!("{shapes}const Held := {value} requires {clause};\n");
            let wanted = [format!("`Held` requires `{failing}`, which is false here")];
            assert_eq!(scope_check(&declared), wanted, "{value}: {clause}");
            if value.starts_with("struct") {
                assert_eq!(scope_check(&format!("{declared}{uses}")), wanted, "{value}: {clause}");
            }
        }
        for clause in ["not Label: Weighted", "(Rock: Weighted)", "1 < 2"] {
            let declared = format!("{shapes}const Held := {value} requires {clause};\n");
            assert_eq!(scope_check(&declared), Vec::<String>::new(), "{value}: {clause}");
        }
    }
}

/// What only run time knows is no error of the check and never passes in silence.
#[test]
fn a_clause_over_run_time_values_without_parameters_waits() {
    let uses = [
        "const taken := fn(item: u32) -> u32 requires item > 0 { return item; };
const main := fn() { let found := taken(1); };",
        "@c_import(.{ symbol = \"rand\" }) const rand: fn() -> s32;
const taken := fn(item: u32) -> u32 requires rand() > 0 { return item; };
const main := fn() { let found := taken(1); };",
        "@c_import(.{ symbol = \"rand\" }) const rand: fn() -> s32;
const Held := struct { size: u32; } requires rand() > 0;
const main := fn() {};",
        "const Held := struct { size: u32; } requires size > 0;
const main := fn() {};",
    ];
    for source in uses {
        let source = format!("scope main;\n\n{source}\n");
        let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, diagnostics.len()), (2, 0), "{source}: {diagnostics:?}");
    }
}

/// Parentheses around one test change nothing: it names the missing part and grants the shape.
#[test]
fn a_membership_test_alone_in_parentheses_reads_as_one_without_them() {
    let found = |clause: &str| {
        scope_check(&format!(
            "const Weighted := struct {{}};
const Weighted.weight: fn(item: *Self) -> u32;
const taken := fn(item: $T) requires {clause} {{}};
const main := fn() {{ taken(true); }};
"
        ))
    };
    for clause in ["T: Weighted", "(T: Weighted)", "((T: Weighted))"] {
        let wanted = format!("`taken` requires `{clause}`; `b8` does not meet `Weighted`: missing `weight`");
        assert_eq!(found(clause), [wanted]);
    }
}

/// One instance answers every file that names it, so a type that meets a shape for some of them alone has no answer
/// yet, and none that is wrong for the others.
#[test]
fn a_membership_test_waits_where_its_answer_depends_on_the_file_that_asks() {
    let library = |public: &str| {
        format!(
            "scope library;

const shapes := scope \"shapes\";
pub const Badge := struct {{ number: u32; }};
{public}const Badge.weight := fn(item: *Badge) -> u32 {{ return 1; }};
"
        )
    };
    let shapes = "scope shapes;

pub const Weighted := struct {};
pub const Weighted.weight: fn(item: *Self) -> u32;
pub const taken := fn(item: *$T) requires (T: Weighted or T == b8) {};
";
    let source = "scope main;

const shapes := scope \"shapes\";
const library := scope \"library\";
const main := fn() {
    let badge: library.Badge = .{ number = 1 };
    shapes.taken(&badge);
};
";
    for (public, expected) in [("pub ", 0), ("", 2)] {
        let platform = platform_with_std(Seed(0));
        for (path, text) in [("/project/shapes.nl", shapes), ("/project/library.nl", &library(public))] {
            platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
        }
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        assert_eq!((code, diagnostics.len()), (expected, 0), "{public}: {diagnostics:?}");
    }
}

/// A clause asks the kind of a type by the function it calls and not by how the call is written: `std/meta`'s under any
/// name, and never another function that a program names `meta.kind`.
#[test]
fn the_kind_a_clause_asks_for_is_known_by_its_declaration() {
    let platform = platform_with_std(Seed(0));
    let checked = |declarations: &str, called: &str, argument: &str| {
        let source = format!(
            "scope main;\n\n{declarations}\n\nconst f := fn(T: type) requires {called}(T) is .pointer {{ }};\n\n\
             const main := fn() {{\n    f({argument});\n}};\n"
        );
        let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
        let codes: Vec<String> = codes_and_lines(&diagnostics).into_iter().map(|(code, _)| code).collect();
        (code, codes)
    };
    let named = "const types := scope \"std/meta\";";
    let alias = "const meta := scope \"std/meta\";\nconst kind := meta.kind;";
    for (declarations, called) in [(named, "types.kind"), (alias, "kind"), (alias, "meta.kind")] {
        assert_eq!(checked(declarations, called, "*u8"), (0, Vec::new()), "`{called}` of a pointer");
        assert_eq!(checked(declarations, called, "u8"), (1, vec!["N0012".to_owned()]), "`{called}` of a `u8`");
    }
    assert_eq!(checked("", "meta.kind", "*u8"), (1, vec!["N0008".to_owned()]), "`meta` names nothing here");
    let of_value = "scope main;\n\nconst f := fn(shape: *u8) requires shape.kind() is .pointer { };\n";
    let (code, errors) = check_error_text(&platform, of_value.as_bytes());
    assert_eq!((code, errors.as_str()), (2, "nya check: not supported yet: P6\n"), "a test of a run time value waits");
    let own = "const Shape := enum {\n    pointer;\n    round;\n};\n\nconst meta := struct { };\n\n\
               const meta.kind := fn(T: type) -> Shape {\n    return .round;\n};";
    assert_eq!(checked(own, "meta.kind", "*u8"), (2, Vec::new()), "the program's own function waits for its phase, P6");
}

#[test]
fn r082_compile_time_requires_fails_at_the_call_naming_the_clause() {
    let source = r#"scope main;

const meta := scope "std/meta";

const shifted := fn(value: u32, $amount: u32) -> u32
requires amount < 32
{
    return value;
};

const width_of := fn(T: type) -> u64
requires meta.require(meta.size_of(T) <= 8, "a T of more than eight bytes takes two registers")
{
    return meta.size_of(T);
};

const indexes := fn(text: String) {
    let fine := shifted(1, 3);
    let wide := width_of(u64);
    let broken := shifted(1, 40);
    let too_wide := width_of(u128);
    let byte := text[1];
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let broken"),
        source_line_of(source, "let too_wide"),
        source_line_of(source, "let byte"),
    ]);
    assert_eq!(severity_lines(&diagnostics), expected, "each failing call is one error at the call: {diagnostics:?}");
    assert!(diagnostic_text(&diagnostics[0]).contains("amount < 32"), "the error names the clause: {diagnostics:?}");
    assert!(
        diagnostic_text(&diagnostics[1]).contains("a T of more than eight bytes takes two registers"),
        "a failed `meta.require` prints its help: {diagnostics:?}"
    );
    let helps: Vec<String> = diagnostics[2]["notes"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|note| note["kind"] == "help")
        .filter_map(|note| note["text"].as_str().map(str::to_owned))
        .collect();
    assert!(
        helps.len() == 1 && !helps[0].is_empty(),
        "`String`'s integer `(_[_])`, whose entry is always false, fails at the index with its one help: {diagnostics:?}"
    );
}

#[test]
fn r154_predicate_on_a_literal_is_checked_while_compiling() {
    let source = r#"scope main;

const Celsius := distinct s32 requires value <= 100;

const value: u8 = 1;
const Small := distinct u8 requires value < 4;

const readings := fn() {
    let boiling: Celsius = 100;
    let converted := Celsius.(200);
    let assigned: Celsius = 200;
    let three: Small = 3;
    let five: Small = 5;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let converted"),
        source_line_of(source, "let assigned"),
        source_line_of(source, "let five"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "each literal the predicate rejects is one error, `value` shadowing the constant: {diagnostics:?}"
    );
    for diagnostic in &diagnostics[..2] {
        assert!(diagnostic_text(diagnostic).contains("value <= 100"), "the error names the clause: {diagnostic:?}");
    }
    assert!(diagnostic_text(&diagnostics[2]).contains("value < 4"), "the error names the clause: {diagnostics:?}");
}

#[test]
fn r154_predicate_never_over_mut_and_no_range_or_failing_zero() {
    let views = r#"scope main;

const Cursor := distinct *mut u8 requires true;
const Window := distinct Slice(*mut u8) requires true;
const Sorted := distinct Slice(*u8) requires true;
"#;
    let (code, diagnostics) = checked(views);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(views, "const Cursor"), source_line_of(views, "const Window")])),
        "a predicate over a `*mut` or a writing view is one error at the declaration, one over a read-only view \
         checks: {diagnostics:?}"
    );
    let source = r#"scope main;

const meta := scope "std/meta";

const Score := distinct u8 requires value <= 10;
const Positive := distinct u8 requires value > 0;

const Holder := struct {
    positive: Positive;
};

const uses := fn() {
    let zero := meta.zero(Score);
    let empty := meta.zero(Positive);
    let defaulted := meta.default(Positive);
    let held := meta.zero(Holder);
    for score in Score.(0)..Score.(10) {
    }
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "let empty"),
        source_line_of(source, "let defaulted"),
        source_line_of(source, "let held"),
        source_line_of(source, "for score"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "a zero or default the clause rejects, of the type or of a type holding it, fails at the use, and a \
         predicated type has no range: {diagnostics:?}"
    );
}

#[test]
fn r154_checked_constructor_converts_in_any_module() {
    let platform = platform_with_std(Seed(0));
    let score =
        b"scope score;\n\npub const Score := distinct u8 requires value <= 10;\npub const Plain := distinct u8;\n";
    platform.files.write(Path::new("/project/score.nl"), score).expect("the simulated file system writes");
    let source = r#"scope main;

const score := scope "score";

const conversions := fn(raw: u8) {
    let checked := score.Score.(raw);
    let plain := score.Plain.(raw);
};
"#;
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "let plain")])),
        "a predicated type converts a run time value outside its module, a plain distinct only inside it: \
         {diagnostics:?}"
    );
}

#[test]
fn r240_clause_is_one_pure_conjunction() {
    let source = r#"scope main;

const Counter := struct {
    hits: u32;
};

const touch := fn(counter: *mut Counter) -> b8 {
    counter.hits = counter.hits + 1;
    return true;
};

const either := fn(left: u32, right: u32) -> u32
requires left > 0 or right > 0
{
    return left;
};

const grouped := fn(left: u32, right: u32) -> u32
requires (left > 0 or right > 0) and left < 100
{
    return left;
};

const guarded := fn(counter: *mut Counter) -> u32
requires touch(counter)
{
    return counter.hits;
};

const decided_at_run_time := fn() -> u32 {
    let mut health: u32 = 150 requires health <= 100;
    return health;
};

#context.State
const Clicks := struct {
    clicks: u32 = 0;
};

const clicked := fn() -> b8 {
    context.state.clicks += 1;
    return true;
};

const counted := fn(value: u32) -> u32
requires clicked()
{
    return value;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[
        source_line_of(source, "requires left > 0 or right > 0"),
        source_line_of(source, "requires touch(counter)"),
        source_line_of(source, "requires clicked()"),
    ]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "an `or` outside parentheses, a clause taking a `*mut` and one writing the context are errors, and an entry \
         reading a variable is left to run time: {diagnostics:?}"
    );
}

#[test]
fn r240_mut_borrow_of_a_clause_read_place_only_as_call_argument() {
    let source = r#"scope main;

const Stock := struct {
    count: u32;
    capacity: u32;
} requires count <= capacity;

const heal := fn(health: *mut u32) {
    *health = 100;
};

const fill := fn(count: *mut u32) {
    *count = 1;
};

const borrows := fn() {
    let mut health: u32 = 100 requires health <= 100;
    heal(&mut health);
    let held := &mut health;
    let mut stock: Stock = .{ count = 1, capacity = 4 };
    fill(&mut stock.count);
    let field := &mut stock.count;
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(code, 1, "{diagnostics:?}");
    let expected = errors_at(&[source_line_of(source, "let held"), source_line_of(source, "let field")]);
    assert_eq!(
        severity_lines(&diagnostics),
        expected,
        "`&mut` of a clause's variable or of a field its struct's clause reads stands only as a call argument: \
         {diagnostics:?}"
    );
}

#[test]
fn r240_scope_parameter_clause_fails_at_the_import_that_sets_it() {
    let platform = platform_with_std(Seed(0));
    let job = b"scope job(workers_max: u64 = 8) requires workers_max > 0;\n\npub const workers := fn() -> u64 {\n    return workers_max;\n};\n";
    platform.files.write(Path::new("/project/job.nl"), job).expect("the simulated file system writes");
    let source = r#"scope main;

const defaulted := scope "job"(.{});
const four := scope "job"(.{ workers_max = 4 });
const none := scope "job"(.{ workers_max = 0 });

const main := fn() {
    let eight := defaulted.workers();
    let counted := four.workers();
};
"#;
    let (_, code, diagnostics) = check_run(&platform, source.as_bytes());
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "const none")])),
        "the clause holds for the default and for 4, and fails at the import setting 0: {diagnostics:?}"
    );
    let text = diagnostic_text(&diagnostics[0]);
    assert!(text.contains("workers_max > 0"), "the error names the entry: {text}");
}

#[test]
fn r240_function_clause_stands_between_signature_and_body() {
    let source = r#"scope main;

const early := fn(value: u32) -> u32
requires value > 0
{
    return value;
};

const late := fn(value: u32) -> u32 {
    return value;
} requires value > 0;
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "} requires value > 0")])),
        "a function's clause trailing its body is an error: {diagnostics:?}"
    );
}

#[test]
fn r240_assert_condition_is_pure() {
    let source = r#"scope main;

const Counter := struct {
    hits: u32;
};

const touch := fn(counter: *mut Counter) -> b8 {
    counter.hits = counter.hits + 1;
    return true;
};

const asserts := fn(counter: *mut Counter) {
    assert counter.hits < 100;
    assert touch(counter);
};
"#;
    let (code, diagnostics) = checked(source);
    assert_eq!(
        (code, severity_lines(&diagnostics)),
        (1, errors_at(&[source_line_of(source, "assert touch(counter)")])),
        "an `assert` whose condition takes a `*mut` is an error: {diagnostics:?}"
    );
}
