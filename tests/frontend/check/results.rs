//! `Result` and the postfix `!`, R-035, R-036: error unions and what they widen to, R-253, and a program's own type that
//! propagates as they do, R-236.

use std::path::Path;

use harness::sim::{FileSystem, RealFileSystem, Seed};

use super::super::check::{
    ERRORS_EXIT_PROGRAM_WRONG, MAIN, check_run, errors_checks_clean, errors_diagnostic_text, errors_edits_apply,
    errors_line, errors_one_error_at, errors_only, errors_primary_line, errors_program, errors_run_prints,
    platform_with_std, primary_site, program, span_places,
};

/// `Result`, `?`, `!`, `|>` and `f"..."` in a file that imports nothing, lines 1 to 30.
const PRELUDE_USES: &[&str] = &[
    "scope main;",
    "",
    "const half := fn(value: u32) -> ?u32 {",
    "    if value % 2 == 1 {",
    "        return .none;",
    "    }",
    "    return value / 2;",
    "};",
    "",
    "const parse := fn(value: u32) -> Result(u32, union { odd; }) {",
    "    if value % 2 == 1 {",
    "        return .error(.odd);",
    "    }",
    "    return value / 2;",
    "};",
    "",
    "const quarter := fn(value: u32) -> ?u32 {",
    "    let halved := half(value)?;",
    "    return halved |> half()?;",
    "};",
    "",
    "const eighth := fn(value: u32) -> Result(u32, union { odd; }) {",
    "    let halved := parse(value)!;",
    "    let quartered := halved |> parse()!;",
    "    return parse(quartered)!;",
    "};",
    "",
    "const describe := fn(value: u32) -> String {",
    "    return f\"value {value}\";",
    "};",
];

#[test]
fn r258_prelude_gives_result_propagation_unwrap_pipe_and_format_without_import() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &program(PRELUDE_USES));
    assert_eq!((code, diagnostics.len()), (0, 0), "the prelude needs no import: {diagnostics:?}");
    for (shadowing, name) in [
        (["scope main;", "", "const Result := struct {", "    value: u32;", "};"], "Result"),
        (["scope main;", "", "const f := fn() -> u32 {", "    return 1;", "};"], "f"),
    ] {
        let (_, code, diagnostics) = check_run(&platform, &program(&shadowing));
        assert_eq!((code, diagnostics.len()), (1, 1), "binding `{name}` shadows the prelude: {diagnostics:?}");
        let (line, column, text) = primary_site(&diagnostics[0]);
        assert_eq!((line, column, text.as_str()), (3, 7, name), "the error is at the file's binding");
        let mut places = span_places(&diagnostics[0]);
        places.sort();
        let prelude = ("core.nl".to_owned(), core_line_declaring(name));
        assert_eq!(places, vec![prelude, (MAIN.to_owned(), 3)], "it names both bindings, R-210: {diagnostics:?}");
    }
}

/// The 1-based line of the checkout's language/core.nl that declares `pub const <name> :=`.
fn core_line_declaring(name: &str) -> u64 {
    let core = RealFileSystem::new().read(Path::new("lib/language/core.nl")).expect("language/core.nl reads");
    let core = String::from_utf8(core).expect("language/core.nl is UTF-8");
    let declaration = format!("pub const {name} :=");
    let index = core.lines().position(|line| line.trim_start().starts_with(&declaration));
    let index = index.unwrap_or_else(|| panic!("language/core.nl declares `{declaration}`"));
    u64::try_from(index + 1).expect("a line number fits u64")
}

const RESULT_READ: &str = r#"scope main;

const io := scope "std/io";

const Failure := union {
    empty;
    too_long: u64;
};

const checked_count := fn(text: String) -> Result(u64, Failure) {
    if text.count == 0 {
        return .error(.empty);
    }
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
    return text.count;
};

const require_short := fn(text: String) -> Result(void, Failure) {
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
};

const present := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const widened := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {
    return present(text)!;
};

const describe := fn(result: Result(u64, Failure)) {
    switch result {
        case .value(count): {
            if count == 5 {
                io.println("value 5");
            } else {
                io.println("wrong");
            }
        };
        case .error(.empty): {
            io.println("error empty");
        };
        case .error(.too_long(count)): {
            if count == 11 {
                io.println("error too_long 11");
            } else {
                io.println("wrong");
            }
        };
    }
};

const confirm := fn(result: Result(void, Failure)) {
    switch result {
        case .value(_): {
            io.println("void value");
        };
        case .error(_): {
            io.println("void error");
        };
    }
};

const main := fn() {
    describe(checked_count("hello"));
    describe(checked_count(""));
    describe(checked_count("hello world"));
    confirm(require_short("hi"));
    confirm(require_short("hello world"));
    switch widened("") {
        case .value(_): {
            io.println("wrong");
        };
        case .error(.empty): {
            io.println("widened empty");
        };
        case .error(.too_long(_)): {
            io.println("wrong");
        };
    }
};
"#;

/// `Result(T, E)` is an ordinary union read by pattern; `return x;` builds `.value(x)`, a `Result(void, E)` function
/// reaching its end returns `.value(.{})`, and `from_residual`'s `.error(residual)` widens into the caller's union at
/// the wrap site, R-035, R-120.
#[test]
fn r035_result_is_a_union_read_by_pattern_its_value_implicit_and_a_void_end_success() {
    errors_run_prints(
        "r035_result",
        RESULT_READ,
        "value 5\nerror empty\nerror too_long 11\nvoid value\nvoid error\nwidened empty\n",
    );
}

const RESULT_SHORTHAND: &str = r#"scope main;

const length := fn(text: String) -> u64 ! union { empty; } {
    return text.count;
};
"#;

/// `T ! E` does not exist: `!` is only the postfix unwrap, R-035.
#[test]
fn r035_result_has_no_type_shorthand() {
    errors_one_error_at(RESULT_SHORTHAND, "-> u64 ! union", &[], "`T ! E` is no type");
}

const BANG_CHAINED: &str = r#"scope main;

const io := scope "std/io";

const Pair := struct {
    first: u64;
    second: u64;
};

const pair_of := fn(text: String) -> Result(Pair, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    let pair: Pair = .{ first = text.count, second = 0 };
    return pair;
};

const first_doubled := fn(text: String) -> Result(u64, union { empty; }) {
    let first := pair_of(text)!.first;
    io.println("proceeded past the bang");
    return first * 2;
};

const main := fn() {
    switch first_doubled("abc") {
        case .value(doubled): {
            if doubled == 6 {
                io.println("value 6");
            } else {
                io.println("wrong");
            }
        };
        case .error(.empty): {
            io.println("wrong");
        };
    }
    switch first_doubled("") {
        case .value(_): {
            io.println("wrong");
        };
        case .error(.empty): {
            io.println("stopped with empty");
        };
    }
};
"#;

/// A postfix `!` binds as tightly as a field and chains; on `.proceed(v)` the function goes on with `v`, on
/// `.stop(r)` it returns `from_residual(r)` of its return type at once, R-036.
#[test]
fn r036_bang_proceeds_with_the_value_and_stops_through_from_residual_and_chains() {
    errors_run_prints("r036_bang", BANG_CHAINED, "proceeded past the bang\nvalue 6\nstopped with empty\n");
}

const QUESTION_ON_RESULT: &str = r#"scope main;

const io := scope "std/io";

const parsed := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const length := fn(text: String) -> ?u64 {
    return parsed(text)?;
};

const main := fn() {
    switch length("abc") {
        case .some(count): {
            if count == 3 {
                io.println("some 3");
            } else {
                io.println("wrong");
            }
        };
        case .none: {
            io.println("wrong");
        };
    }
    switch length("") {
        case .some(_): {
            io.println("wrong");
        };
        case .none: {
            io.println("none");
        };
    }
};
"#;

/// `Result`'s `(_?)` drops the error and stops with a `void` residual, so in a function returning `?T` it returns
/// `.none`, R-036, R-034.
#[test]
fn r036_question_mark_on_a_result_drops_the_error_and_returns_none() {
    errors_run_prints("r036_question", QUESTION_ON_RESULT, "some 3\nnone\n");
}

const BANG_PROPAGATED: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const Trail := struct {
    passes: u32;
    middle: b8;
    outer: b8;
};

const Fault := union {
    broken: Trail;
};

const Fault.propagated := fn(error: *mut Fault, site: meta.Location) {
    switch error {
        case .broken(trail): {
            trail.passes += 1;
            if site.line == 38 {
                trail.middle = true;
            }
            if site.line == 42 {
                trail.outer = true;
            }
        };
    }
};

const inner := fn(count: u32) -> Result(u32, Fault) {
    if count == 0 {
        return .error(.broken(.{ passes = 0, middle = false, outer = false }));
    }
    return count;
};

const middle := fn(count: u32) -> Result(u32, Fault) {
    return inner(count)! + 1;
};

const outer := fn(count: u32) -> Result(u32, Fault) {
    return middle(count)! + 1;
};

const main := fn() {
    switch outer(0) {
        case .value(_): {
            io.println("wrong");
        };
        case .error(.broken(trail)): {
            if trail.passes == 2 {
                io.println("broken after 2 passes");
            } else {
                io.println("wrong");
            }
            if trail.middle {
                io.println("passed the bang in middle");
            }
            if trail.outer {
                io.println("passed the bang in outer");
            }
        };
    }
    switch outer(1) {
        case .value(total): {
            if total == 3 {
                io.println("value 3");
            } else {
                io.println("wrong");
            }
        };
        case .error(_): {
            io.println("wrong");
        };
    }
};
"#;

/// On `.error(failure)` `std`'s `!` copies the error into a local, calls `propagated(&mut copy, site)` on it, `site`
/// being the `!`'s own location, and stops with the copy, so each `!` a failure passes reaches the error's own
/// `propagated` with its line, R-036, R-063.
#[test]
fn r036_bang_calls_propagated_on_a_copy_with_its_site_and_stops_with_the_copy() {
    assert_eq!(errors_line(BANG_PROPAGATED, "return inner(count)! + 1;"), 38, "`propagated` names the middle `!`");
    assert_eq!(errors_line(BANG_PROPAGATED, "return middle(count)! + 1;"), 42, "`propagated` names the outer `!`");
    errors_run_prints(
        "r036_propagated",
        BANG_PROPAGATED,
        "broken after 2 passes\npassed the bang in middle\npassed the bang in outer\nvalue 3\n",
    );
}

const BANG_NOT_IN_LATTICE: &str = r#"scope main;

const small := fn(count: u32) -> Result(u32, u8) {
    if count > 9 {
        return .error(1);
    }
    return count;
};

const doubled := fn(count: u32) -> Result(u32, u8) {
    return small(count)! * 2;
};
"#;

const BANG_NORETURN: &str = r#"scope main;

const always := fn(count: u32) -> Result(u32, noreturn) {
    return count;
};

const doubled := fn() -> u32 {
    return always(3)! * 2;
};
"#;

const BANG_RESIDUAL_REFUSED: &str = r#"scope main;

const parsed := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const length := fn(text: String) -> ?u64 {
    return parsed(text)!;
};
"#;

/// A `Result` whose error is neither a union, `error.Error` nor `noreturn` takes no `!`, the error at the `!` naming
/// the type; `noreturn` is a member, and a `noreturn` residual needs no `from_residual`, so `!` on
/// `Result(T, noreturn)` is the value in any function, R-215; and the enclosing return type must accept the residual,
/// R-036.
#[test]
fn r036_bang_needs_a_lattice_error_and_a_return_type_accepting_its_residual() {
    errors_one_error_at(BANG_NOT_IN_LATTICE, "return small(count)!", &["u8"], "a `u8` error takes no `!`");
    errors_checks_clean(BANG_NORETURN, "`!` on `Result(u32, noreturn)` in a `u32` function");
    errors_one_error_at(BANG_RESIDUAL_REFUSED, "return parsed(text)!;", &[], "`?u64` accepts no union residual");
}

const CONSTANT_BANG_SUCCEEDS: &str = r#"scope main;

const io := scope "std/io";

const digit := fn(value: u32) -> Result(u32, union { too_large; }) {
    if value > 9 {
        return .error(.too_large);
    }
    return value;
};

const SEVEN := digit(7)!;

const main := fn() {
    if SEVEN == 7 {
        io.println("seven");
    } else {
        io.println("wrong");
    }
};
"#;

const CONSTANT_BANG_FAILS: &str = r#"scope main;

const io := scope "std/io";

const digit := fn(value: u32) -> Result(u32, union { too_large; }) {
    if value > 9 {
        return .error(.too_large);
    }
    return value;
};

const TWELVE := digit(12)!;

const main := fn() {
    if TWELVE == 12 {
        io.println("twelve");
    }
};
"#;

const CONSTANT_QUESTION_FAILS: &str = r#"scope main;

const io := scope "std/io";

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 1 {
        return .none;
    }
    return count / 2;
};

const HALF := halve(3)?;

const main := fn() {
    if HALF == 1 {
        io.println("half");
    }
};
"#;

/// At compile time, in a constant's initializer, a `!` or `?` on a success gives the value and on a failure fails the
/// build, the error at that initializer, R-036. The trace the failure carries is R-242's ring, which the Plan places at
/// P10; which phase checks that clause is a question to the designer, and this test asserts the failed build alone.
#[test]
fn r036_bang_or_question_mark_on_a_failure_in_a_constant_initializer_fails_the_build() {
    errors_run_prints("r036_constant_success", CONSTANT_BANG_SUCCEEDS, "seven\n");
    for (name, source, needle) in [
        ("r036_constant_bang", CONSTANT_BANG_FAILS, "const TWELVE := digit(12)!;"),
        ("r036_constant_question", CONSTANT_QUESTION_FAILS, "const HALF := halve(3)?;"),
    ] {
        let (code, _, diagnostics) = errors_program("build", name, source);
        assert_eq!(code, ERRORS_EXIT_PROGRAM_WRONG, "{name}: the build fails: {diagnostics:?}");
        let errors = errors_only(&diagnostics);
        assert_eq!(errors.len(), 1, "{name}: one error: {diagnostics:?}");
        assert_eq!(errors_primary_line(&errors[0]), Some(errors_line(source, needle)), "{name}: at `{needle}`");
    }
}

const STRUCTURAL_SAME: &str = r#"scope main;

const reordered := fn(error: *union { b; a; }) -> *union { a; b; } {
    return error;
};

const widened := fn(error: union { a; b; }) -> union { a; b; c; } {
    return error;
};
"#;

const STRUCTURAL_POINTER_WIDER: &str = r#"scope main;

const wider := fn(error: *union { a; b; }) -> *union { a; b; c; } {
    return error;
};
"#;

const STRUCTURAL_OTHER_PAYLOAD: &str = r#"scope main;

const other_payload := fn(error: union { a: u8; }) -> union { a: u32; b; } {
    return error;
};
"#;

/// Anonymous unions are structural: the same variants in any order are one type of one layout, so a pointer to one is
/// a pointer to the other, and a union converts at a wrap site only into a union holding all its variants with the same
/// payloads, R-253.
#[test]
fn r253_error_unions_are_structural_one_type_in_any_order_and_widen_by_variants() {
    errors_one_error_at(STRUCTURAL_POINTER_WIDER, "return error;", &[], "a wider union is another pointee type");
    errors_one_error_at(STRUCTURAL_OTHER_PAYLOAD, "return error;", &[], "`a: u8` is not `a: u32`");
    errors_checks_clean(STRUCTURAL_SAME, "one type in either order, widened by its variants at a return");
}

const LATTICE_BELOW: &str = r#"scope main;

const error := scope "std/error";

const parse := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
    return text.count;
};

const handled := fn(text: String) -> Result(u64, union { empty; }) {
    return switch parse(text) {
        case .value(count): { count };
        case .error(.empty): { .error(.empty) };
        case .error(.too_long(_)): { 8 };
    };
};

const listed := fn(text: String) -> Result(u64, union { empty; too_long: u64; not_ascii; }) {
    return parse(text)!;
};

const reported := fn(text: String) -> Result(u64, error.Error) {
    return parse(text)!;
};
"#;

/// `LATTICE_BELOW` with one more function, whose `!` meets a callee error the caller's union does not lie above.
fn lattice_with(function: &str) -> String {
    format!("{LATTICE_BELOW}\n{function}")
}

/// A `!` needs the callee's error below the caller's: a caller lacking a variant is a compile error naming it, so it
/// either handles it in a `switch` or lists it, and a callee failing with `error.Error` under a caller listing its
/// union in full is the same error, R-253.
#[test]
fn r253_bang_needs_the_callee_error_below_the_callers_naming_the_missing_variant() {
    let narrow = lattice_with(
        "const narrow := fn(text: String) -> Result(u64, union { empty; }) {\n    let count := parse(text)!;\n    \
         return count;\n};\n",
    );
    errors_one_error_at(&narrow, "let count := parse(text)!;", &["too_long"], "the caller lacks `too_long`");
    let from_error = lattice_with(
        "const unlisted := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {\n    \
         let count := reported(text)!;\n    return count;\n};\n",
    );
    errors_one_error_at(&from_error, "let count := reported(text)!;", &[], "`error.Error` lies above every union");
    errors_checks_clean(LATTICE_BELOW, "handled in a `switch`, listed, or reported as `error.Error`");
}

const ERROR_SWITCH_PARSE: &str = r#"scope main;

const parse := fn(text: String) -> Result(u64, union { empty; too_long: u64; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    if text.count > 8 {
        return .error(.too_long(text.count));
    }
    return text.count;
};

const failure_code := fn(failure: union { empty; too_long: u64; }) -> u64 {
    return switch failure {
        case .empty: { 0 };
        case .too_long(count): { count };
    };
};

const any_failure := fn(text: String) -> u64 {
    return switch parse(text) {
        case .value(count): { count };
        case .error(failure): { failure_code(failure) };
    };
};
"#;

/// A `switch` over an error union names every variant, the error naming the one left out, and an arm
/// `.error(failure)` binds the whole union and covers every variant, R-253.
#[test]
fn r253_switch_over_an_error_union_names_every_variant_and_an_error_arm_covers_all() {
    let partial = format!(
        "{ERROR_SWITCH_PARSE}\nconst partial := fn(text: String) -> u64 {{\n    let code := switch parse(text) {{\n        \
         case .value(count): {{ count }};\n        case .error(.empty): {{ 0 }};\n    }};\n    return code;\n}};\n"
    );
    let needle = "let code := switch parse(text) {";
    errors_one_error_at(&partial, needle, &["too_long"], "the switch leaves out `too_long`");
    errors_checks_clean(ERROR_SWITCH_PARSE, "`.error(failure)` covers every variant");
}

const INFERRED_JOIN: &str = r#"scope main;

const digit := fn(byte: u8) -> Result(u8, _) {
    if byte < 48 {
        return .error(.below(byte));
    }
    if byte > 57 {
        return .error(.above(byte));
    }
    return byte - 48;
};

const two_digits := fn(high: u8, low: u8) -> Result(u8, _) {
    if high == 48 {
        return .error(.leading_zero);
    }
    return digit(high)! * 10 + digit(low)!;
};

pub const listed := fn(high: u8, low: u8) -> Result(u8, union { above: u8; below: u8; leading_zero; }) {
    return two_digits(high, low)!;
};
"#;

/// A function that is not `pub` writes `Result(T, _)` and its error union is the join of everything its body
/// returns, its own `.error(...)` variants and every `!` it passes, R-253.
#[test]
fn r253_an_inferred_error_union_is_the_join_of_what_the_body_returns() {
    let short = format!(
        "{INFERRED_JOIN}\npub const short := fn(high: u8, low: u8) -> Result(u8, union {{ above: u8; below: u8; }}) {{\n    \
         let number := two_digits(high, low)!;\n    return number;\n}};\n"
    );
    let needle = "let number := two_digits(high, low)!;";
    errors_one_error_at(&short, needle, &["leading_zero"], "the inferred join holds `leading_zero`");
    errors_checks_clean(INFERRED_JOIN, "the inferred join is `above`, `below` and `leading_zero`");
}

const INFERRED_WITH_ERROR: &str = r#"scope main;

const error := scope "std/error";

const opened := fn(code: u32) -> Result(u32, _) {
    if code == 2 {
        return .error(.locked);
    }
    if code == 0 {
        return 1;
    }
    return .error(error.create(.box_missing, "the box is missing"));
};

const opened_twice := fn(code: u32) -> Result(u32, error.Error) {
    return opened(code)! + opened(code)!;
};
"#;

const INFERRED_TWO_PAYLOADS: &str = r#"scope main;

const mixed := fn(count: u32) -> Result(u32, _) {
    if count == 0 {
        return .error(.bad(count));
    }
    if count > 9 {
        return .error(.bad("too large"));
    }
    return count;
};
"#;

/// An `error.Error` among what an inferred body returns makes its error `error.Error`, which no listed union lies
/// above, and one variant name with two payload types is an error naming both, R-253.
#[test]
fn r253_an_inferred_join_with_error_error_is_error_error_and_one_name_with_two_payloads_errors() {
    let listed = format!(
        "{INFERRED_WITH_ERROR}\nconst listed := fn(code: u32) -> Result(u32, union {{ locked; box_missing; }}) {{\n    \
         let count := opened(code)!;\n    return count;\n}};\n"
    );
    let needle = "let count := opened(code)!;";
    errors_one_error_at(&listed, needle, &[], "the join is `error.Error`, above every listed union");
    errors_checks_clean(INFERRED_WITH_ERROR, "the join is `error.Error`");
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), INFERRED_TWO_PAYLOADS.as_bytes());
    let errors = errors_only(&diagnostics);
    assert_eq!((code, errors.len()), (ERRORS_EXIT_PROGRAM_WRONG, 1), "`bad` with two payloads: {diagnostics:?}");
    let text = errors_diagnostic_text(&errors[0]);
    for word in ["bad", "u32", "String"] {
        assert!(text.contains(word), "the error names `{word}`: {text}");
    }
}

const UNDERSCORE_PUB: &str = r#"scope main;

pub const parse := fn(text: String) -> Result(u64, _) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};
"#;

const UNDERSCORE_FUNCTION_TYPE: &str = r#"scope main;

const each := fn(text: String, handler: fn(text: String) -> Result(void, _)) {
    _ = handler(text);
};
"#;

const UNDERSCORE_FIELD: &str = r#"scope main;

const Job := struct {
    outcome: Result(u32, _);
};
"#;

const UNDERSCORE_GENERIC_ARGUMENT: &str = r#"scope main;

const first := fn(count: u32) -> Option(Result(u32, _)) {
    if count == 0 {
        return .none;
    }
    let outcome: Result(u32, union { empty; }) = .error(.empty);
    return outcome;
};
"#;

const UNDERSCORE_CYCLE: &str = r#"scope main;

const countdown := fn(count: u32) -> Result(u32, _)
limit depth 16
{
    if count == 0 {
        return .error(.exhausted);
    }
    if count == 1 {
        return 1;
    }
    return countdown(count - 1)!;
};
"#;

/// `_` stands only in the signature of a declared function that is not `pub` and on no call cycle: a `pub` function
/// spells its union out, a function value's type, a generic type's argument and a field type write it in full, the
/// argument refused even in a return type whose body returns one union to infer, and a function on a cycle is an error
/// offering the inferred union, whose fix checks, R-253.
#[test]
fn r253_underscore_stands_only_in_a_non_pub_acyclic_declared_signature() {
    errors_one_error_at(UNDERSCORE_PUB, "pub const parse", &[], "a `pub` function spells its union out");
    errors_one_error_at(UNDERSCORE_FUNCTION_TYPE, "handler: fn(", &[], "a function value's type writes its union");
    let needle = "-> Option(Result(u32, _))";
    errors_one_error_at(UNDERSCORE_GENERIC_ARGUMENT, needle, &[], "a generic type's argument writes its union");
    errors_one_error_at(UNDERSCORE_FIELD, "outcome: Result", &[], "a field type writes its union");
    let diagnostic = errors_one_error_at(UNDERSCORE_CYCLE, "const countdown", &[], "a function on a cycle");
    let fixed = errors_edits_apply(UNDERSCORE_CYCLE, &diagnostic);
    assert!(!fixed.contains("Result(u32, _)"), "the fix writes the inferred union: {fixed}");
    errors_checks_clean(&fixed, "the union the error offers checks");
}

const INTO_ERROR_ERROR: &str = r#"scope main;

const io := scope "std/io";
const error := scope "std/error";

const Malformed := struct {
    offset: u32;
};

const Malformed.exit_code: u8 = 65;

const unsealed := fn(step: u32) -> Result(void, union { sealed; }) {
    if step == 1 {
        return .error(.sealed);
    }
};

const box_open := fn(step: u32) -> Result(void, error.Error) {
    if step == 2 {
        return .error(.box_missing);
    }
};

const lid_open := fn(step: u32) -> Result(void, error.Error) {
    if step == 3 {
        return .error(error.create(.lid_stuck, "the lid is stuck"));
    }
};

const label_read := fn(step: u32) -> Result(void, union { malformed: Malformed; too_long: u64; }) {
    if step == 4 {
        return .error(.malformed(.{ offset = 7 }));
    }
    if step == 5 {
        return .error(.too_long(300));
    }
};

const opened := fn(step: u32) -> Result(void, error.Error) {
    unsealed(step)!;
    box_open(step)!;
    lid_open(step)!;
    label_read(step)!;
};

const report := fn(outcome: Result(void, error.Error)) {
    switch outcome {
        case .value(_): {
            io.println("opened");
        };
        case .error(failure): {
            io.println(failure.name);
            switch failure.exit_code {
                case 1: {
                    io.println("exit code 1");
                };
                case 65: {
                    io.println("exit code 65");
                };
                case _: {
                    io.println("wrong");
                };
            }
        };
    }
};

const main := fn() {
    report(opened(0));
    report(opened(1));
    report(opened(2));
    report(opened(3));
    report(opened(4));
    report(opened(5));
    switch opened(3) {
        case .value(_): {
            io.println("wrong");
        };
        case .error(failure): {
            io.println(failure.message);
        };
    }
};
"#;

/// Every error union converts to `error.Error` at a wrap site keeping its variant's static `name`, a function
/// returning `error.Error` builds `.error(.box_missing)` directly, and `error.create(.name, message)` builds one with
/// that name and message; its `exit_code` is the failing variant's payload type's, 65 for `Malformed`, and 1 for a
/// variant without a payload or whose payload, `u64`, attaches none, R-253, R-242.
#[test]
fn r253_every_error_union_converts_to_error_error_and_error_create_builds_one() {
    errors_run_prints(
        "r253_error_error",
        INTO_ERROR_ERROR,
        "opened\nsealed\nexit code 1\nbox_missing\nexit code 1\nlid_stuck\nexit code 1\nmalformed\nexit code 65\n\
         too_long\nexit code 1\nthe lid is stuck\n",
    );
}

const VALIDATED: &str = r#"const Validated := union(T: type) {
    @implicit valid: T;
    invalid: String;
};

const Validated.(_!) := fn(checked: Validated($T)) -> Branch(T, String) {
    return switch checked {
        case .valid(value): { .proceed(value) };
        case .invalid(reason): { .stop(reason) };
    };
};

const Validated.from_residual := fn(reason: String) -> Validated($T) {
    return .invalid(reason);
};

const age_check := fn(age: u32) -> Validated(u32) {
    if age > 150 {
        return .invalid("age past 150");
    }
    return age;
};
"#;

/// A program of the scope line, `imports`, `VALIDATED` and `rest`.
fn validated_program(imports: &str, rest: &str) -> String {
    format!("scope main;\n\n{imports}{VALIDATED}\n{rest}")
}

/// The import of `std/io` the programs printing their outcome make.
const IO_IMPORT: &str = "const io := scope \"std/io\";\n\n";

const VALIDATED_MAIN: &str = r#"const ages_sum := fn(first: u32, second: u32) -> Validated(u32) {
    return age_check(first)! + age_check(second)!;
};

const report := fn(checked: Validated(u32)) {
    switch checked {
        case .valid(total): {
            if total == 70 {
                io.println("valid 70");
            } else {
                io.println("wrong");
            }
        };
        case .invalid(reason): {
            io.println(reason);
        };
    }
};

const main := fn() {
    report(ages_sum(30, 40));
    report(ages_sum(30, 200));
};
"#;

/// A program's own `Validated(T)` attaches `(_!)` returning a `Branch` and `from_residual`, and reads, wraps by its
/// `@implicit` variant and propagates exactly as `Result(T, E)` does, R-236.
#[test]
fn r236_a_programs_own_validated_reads_wraps_and_propagates_as_result_does() {
    errors_run_prints("r236_validated", &validated_program(IO_IMPORT, VALIDATED_MAIN), "valid 70\nage past 150\n");
}

const OUTCOME: &str = r#"const Outcome := union(T: type) {
    @implicit done: T;
    missing;
    failed: String;
};

const Outcome.from_residual := fn(residual: void) -> Outcome($T) {
    return .missing;
};

const Outcome.from_residual := fn(residual: String) -> Outcome($T) {
    return .failed(residual);
};

const checked_age := fn(age: ?u32) -> Outcome(u32) {
    let present := age?;
    let checked := age_check(present)!;
    return checked;
};

const report := fn(outcome: Outcome(u32)) {
    switch outcome {
        case .done(age): {
            if age == 30 {
                io.println("done 30");
            } else {
                io.println("wrong");
            }
        };
        case .missing: {
            io.println("missing");
        };
        case .failed(reason): {
            io.println(reason);
        };
    }
};

const main := fn() {
    report(checked_age(30));
    report(checked_age(.none));
    report(checked_age(200));
};
"#;

const OUTCOME_RESIDUAL_REFUSED: &str = r#"const parsed := fn(text: String) -> Result(u64, union { empty; }) {
    if text.count == 0 {
        return .error(.empty);
    }
    return text.count;
};

const Outcome := union(T: type) {
    @implicit done: T;
    failed: String;
};

const Outcome.from_residual := fn(residual: String) -> Outcome($T) {
    return .failed(residual);
};

const length := fn(text: String) -> Outcome(u64) {
    let count := parsed(text)!;
    return count;
};

const main := fn() {
    switch length("abc") {
        case .done(_): {
            io.println("done");
        };
        case .failed(reason): {
            io.println(reason);
        };
    }
};
"#;

/// The early return calls `from_residual` of the enclosing function's return type, resolved over the residual's type
/// like any overloaded call: one overload per residual it accepts, and a residual no overload takes is an error at the
/// operator, R-236.
#[test]
fn r236_from_residual_resolves_over_the_residual_type_one_overload_per_residual() {
    errors_run_prints("r236_overloads", &validated_program(IO_IMPORT, OUTCOME), "done 30\nmissing\nage past 150\n");
    let refused = validated_program(IO_IMPORT, OUTCOME_RESIDUAL_REFUSED);
    errors_one_error_at(&refused, "let count := parsed(text)!;", &[], "`Outcome` takes no union residual");
}

const TALLY: &str = r#"const Coded := union(T: type) {
    @implicit fine: T;
    code: u8;
};

const Coded.(_!) := fn(coded: Coded($T)) -> Branch(T, u8) {
    return switch coded {
        case .fine(value): { .proceed(value) };
        case .code(code): { .stop(code) };
    };
};

const Tally := union(T: type) {
    @implicit counted: T;
    failed;
};

const Tally.from_residual := fn(residual: $R) -> Tally($T)
requires R: Integer
{
    return .failed;
};

const coded_age := fn(age: u32) -> Coded(u32) {
    if age > 150 {
        return .code(1);
    }
    return age;
};

const tallied := fn(age: u32) -> Tally(u32) {
    let checked := coded_age(age)!;
    return checked;
};
"#;

/// One `from_residual` generic in `$R` accepts every residual meeting what it states, and a residual that fails its
/// `requires` is an error at the operator, R-236.
#[test]
fn r236_a_generic_from_residual_states_what_its_residual_must_be() {
    let refused = validated_program(
        "",
        &format!(
            "{TALLY}\nconst refused := fn(age: u32) -> Tally(u32) {{\n    let validated := age_check(age)!;\n    \
         return validated;\n}};\n"
        ),
    );
    errors_one_error_at(&refused, "let validated := age_check(age)!;", &["Integer"], "a `String` residual");
    let accepted = format!("scope main;\n\n{TALLY}");
    errors_checks_clean(&accepted, "a `u8` residual meets `Integer`");
}
