//! `Option`, R-034: how one is written, built and read, `or`, the postfix `?` and its rewrites.

use std::path::Path;
use std::sync::Arc;

use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{
    ERRORS_EXIT_PROGRAM_WRONG, SOURCE_PATH, check_run, check_text, diagnostic_location, errors_checks_clean,
    errors_edits_apply, errors_line, errors_one_error_at, errors_only, errors_primary_line, errors_run_prints,
    line_containing, platform_with_std,
};

const OPTION_BUILT_AND_READ: &str = "scope main;

const first_unless_equal := fn(low: u32, high: u32) -> ?u32 {
    return if low == high { .none } else { .some(low) };
};

const or_zero := fn(found: Option(u32)) -> u32 {
    return switch found {
        case .some(value): { value };
        case .none: { 0 };
    };
};

const found_or_zero := fn(low: u32, high: u32) -> u32 {
    return or_zero(first_unless_equal(low, high));
};
";

const OPTION_OTHER_PAYLOAD: &str = "scope main;

const rewrap := fn(found: ?u64) -> Option(u32) {
    return found;
};
";

const OPTION_VARIANT_UNKNOWN: &str = "scope main;

const or_zero := fn(found: ?u32) -> u32 {
    return switch found {
        case .some(value): { value };
        case .nothing: { 0 };
        case .none: { 0 };
    };
};
";

#[test]
fn r034_question_type_is_std_core_option_built_by_variant_and_read_by_switch() {
    let (code, diagnostics) = check_text(OPTION_BUILT_AND_READ);
    assert_eq!((code, diagnostics.len()), (0, 0), "`?u32` is `Option(u32)`, built and switched: {diagnostics:?}");
    let (code, diagnostics) = check_text(OPTION_OTHER_PAYLOAD);
    assert_eq!((code, diagnostics.len()), (1, 1), "`?u64` is no `Option(u32)`, u64 never narrows: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(OPTION_OTHER_PAYLOAD, "return found;"))),
        "the error is at the return"
    );
    let (code, diagnostics) = check_text(OPTION_VARIANT_UNKNOWN);
    assert_eq!((code, diagnostics.len()), (1, 1), "`Option` has exactly `none` and `some`: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(OPTION_VARIANT_UNKNOWN, "case .nothing"))),
        "the error is at the arm"
    );
}

const LIBRARY_UNION_MIRRORED: &str = "scope main;

const Maybe := union(T: type) {
    nothing;
    just: T;
};

const from_option := fn(option: ?u32) -> Maybe(u32) {
    return switch option {
        case .some(value): { .just(value) };
        case .none: { .nothing };
    };
};

const to_option := fn(maybe: Maybe(u32)) -> ?u32 {
    return switch maybe {
        case .just(value): { .some(value) };
        case .nothing: { .none };
    };
};
";

const LIBRARY_UNION_PAYLOAD_MISTYPED: &str = "scope main;

const Maybe := union(T: type) {
    nothing;
    just: T;
};

const from_option := fn(option: ?b8) -> Maybe(u32) {
    switch option {
        case .some(value): {
            return .just(value);
        };
        case .none: {};
    }
    return .nothing;
};
";

#[test]
fn r211_option_is_an_ordinary_union_whose_payload_is_its_instance_type() {
    let (code, diagnostics) = check_text(LIBRARY_UNION_MIRRORED);
    assert_eq!((code, diagnostics.len()), (0, 0), "`?u32` reads and builds as a program's own union: {diagnostics:?}");
    let (code, diagnostics) = check_text(LIBRARY_UNION_PAYLOAD_MISTYPED);
    assert_eq!((code, diagnostics.len()), (1, 1), "the payload of `?b8` is a b8, no u32: {diagnostics:?}");
    assert_eq!(
        diagnostic_location(&diagnostics[0]),
        (Some(SOURCE_PATH), Some(line_containing(LIBRARY_UNION_PAYLOAD_MISTYPED, "return .just(value);"))),
        "the error is at the payload's return"
    );
}

const OPTION_WRAPPED: &str = r#"scope main;

const io := scope "std/io";

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 1 {
        return .none;
    }
    return count / 2;
};

const describe := fn(found: ?u32) {
    switch found {
        case .some(value): {
            if value == 3 {
                io.println("some 3");
            } else {
                io.println("some other");
            }
        };
        case .none: {
            io.println("none");
        };
    }
};

const main := fn() {
    let bound: ?u32 = 3;
    describe(bound);
    describe(4);
    describe(halve(6));
    describe(halve(7));
};
"#;

/// A `T` given where a `?T` is expected builds `.some`: an initializer, an argument and a `return`, R-034, R-120.
#[test]
fn r034_a_payload_wraps_into_some_wherever_an_option_is_expected() {
    errors_run_prints("r034_wrapped", OPTION_WRAPPED, "some 3\nsome other\nsome 3\nnone\n");
}

const OPTION_IS_OPTION: &str = r#"scope main;

const as_shorthand := fn(pointer: *Option(u32)) -> *(?u32) {
    return pointer;
};

const as_library := fn(pointer: *(?u32)) -> *Option(u32) {
    return pointer;
};
"#;

const OPTION_POINTER_OTHER_PAYLOAD: &str = r#"scope main;

const as_shorthand := fn(pointer: *Option(u64)) -> *(?u32) {
    return pointer;
};
"#;

/// `?T` is `Option(T)` itself, the prefix type operator `(?_)` of `language/core`: a pointer to the one is a pointer to
/// the other both ways, which no conversion gives, and `?u32` is not `Option(u64)`, R-034, R-236.
#[test]
fn r034_option_shorthand_is_option_through_the_prefix_type_operator() {
    errors_checks_clean(OPTION_IS_OPTION, "`*Option(u32)` and `*(?u32)` are one type");
    errors_one_error_at(OPTION_POINTER_OTHER_PAYLOAD, "return pointer;", &[], "`*Option(u64)` is not `*(?u32)`");
}

const OPTION_OR: &str = r#"scope main;

const io := scope "std/io";

const fallback := fn() -> u32 {
    io.println("default evaluated");
    return 9;
};

const report := fn(label: String, actual: u32, expected: u32) {
    if actual == expected {
        io.println(label);
    } else {
        io.println("wrong");
    }
};

const main := fn() {
    let found: ?u32 = 4;
    let missing: ?u32 = .none;
    let parsed: Result(u32, union { empty; }) = 5;
    let failed: Result(u32, union { empty; }) = .error(.empty);
    report("or on some gives the payload", found.or(7), 4);
    report("or on none gives the default", missing.or(7), 7);
    report("or on a value gives the payload", parsed.or(7), 5);
    report("or on an error drops it for the default", failed.or(7), 7);
    report("the default ran before the call", found.or(fallback()), 4);
};
"#;

/// `x.or(default)` gives the payload or the default, on `?T` and on `Result(T, E)`, whose error it drops; the default
/// is evaluated before the call even when the payload is there, R-034.
#[test]
fn r034_or_gives_the_payload_or_the_default_evaluated_before_the_call() {
    errors_run_prints(
        "r034_or",
        OPTION_OR,
        "or on some gives the payload\nor on none gives the default\nor on a value gives the payload\n\
         or on an error drops it for the default\ndefault evaluated\nthe default ran before the call\n",
    );
}

const OR_DEFAULT_CALL: &str = r#"scope main;

const io := scope "std/io";

const fallback := fn() -> u32 {
    io.println("default evaluated");
    return 9;
};

const eager := fn(found: ?u32) -> u32 {
    return found.or(fallback());
};

const defaulted := fn(found: ?u32) -> u32 {
    return found.or(7);
};
"#;

/// `std/check`'s check warns where the default to `.or` is a call that is not constant, and only there: a constant
/// default warns not, R-034, R-246.
#[test]
fn r034_std_check_warns_at_an_or_default_that_is_a_call_not_constant() {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), OR_DEFAULT_CALL.as_bytes());
    assert_eq!((code, diagnostics.len()), (0, 1), "one diagnostic and the program checks: {diagnostics:?}");
    assert_eq!(diagnostics[0]["severity"], "warning", "the diagnostic is a warning: {diagnostics:?}");
    let line = errors_line(OR_DEFAULT_CALL, "found.or(fallback())");
    assert_eq!(errors_primary_line(&diagnostics[0]), Some(line), "the warning is at the call default");
}

const OR_REWRITTEN: &str = r#"scope main;

const seven_unless := fn(found: ?u32) -> u32 {
    return if let .some(value) := found { value } else { 7 };
};
"#;

/// The `if let .some(v) := x { v } else { d }` the rewrite to `x.or(d)` replaces.
const OR_REWRITTEN_FORM: &str = "if let .some(value) := found { value } else { 7 }";

/// `nya check` reports `if let .some(v) := x { v } else { d }` with the fix the library registers, R-246, whose edits
/// write `x.or(d)` and nothing else; the program checks, and so does the rewritten one, R-034.
#[test]
fn r034_check_offers_the_or_rewrite_of_if_let_some_else() {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), OR_REWRITTEN.as_bytes());
    assert_eq!((code, diagnostics.len(), errors_only(&diagnostics).len()), (0, 1, 0), "one fix: {diagnostics:?}");
    assert_eq!(errors_primary_line(&diagnostics[0]), Some(errors_line(OR_REWRITTEN, OR_REWRITTEN_FORM)), "at the form");
    let expected = OR_REWRITTEN.replace(OR_REWRITTEN_FORM, "found.or(7)");
    assert_eq!(errors_edits_apply(OR_REWRITTEN, &diagnostics[0]), expected, "the fix writes `found.or(7)` alone");
    errors_checks_clean(&expected, "the rewritten program checks");
}

/// `nya fix` applies that registered rewrite to the file, R-034, R-246.
#[test]
fn r034_nya_fix_rewrites_if_let_some_else_to_or() {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform_with_std(Seed(0)) };
    platform.files.write(Path::new(SOURCE_PATH), OR_REWRITTEN.as_bytes()).expect("the simulated file system writes");
    let arguments = ["fix", SOURCE_PATH, "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    assert_eq!(code, 0, "nya fix applies: {}", String::from_utf8_lossy(&console.output()));
    let fixed = platform.files.read(Path::new(SOURCE_PATH)).expect("the fixed file reads");
    let expected = OR_REWRITTEN.replace(OR_REWRITTEN_FORM, "found.or(7)");
    assert_eq!(String::from_utf8_lossy(&fixed), expected, "the fix writes `found.or(7)` and nothing else");
    errors_checks_clean(&expected, "the rewritten program checks");
}

const NONE_OVER_POINTERS: &str = r#"scope main;

const io := scope "std/io";
const meta := scope "std/meta";

const main := fn() {
    let absent := meta.zero(?*u32);
    switch absent {
        case .some(_): {
            io.println("wrong");
        };
        case .none: {
            io.println("the zero of ?*u32 is none");
        };
    }
    if meta.size_of(?*u32) == meta.size_of(*u32) {
        io.println("?*u32 carries no tag");
    } else {
        io.println("wrong");
    }
    if meta.size_of(?u32) > meta.size_of(u32) {
        io.println("?u32 carries a tag");
    } else {
        io.println("wrong");
    }
};
"#;

const NONE_NOT_ZERO: &str = r#"scope main;

const meta := scope "std/meta";

const absent := fn() -> ?u32 {
    return meta.zero(?u32);
};
"#;

/// `.none` is never a zero value except over a pointer, where it is the null address: `meta.zero(?*u32)` is `.none`
/// and `?*u32` is as large as `*u32`, no tag beside the address, while `?u32` carries a tag and has no zero, R-034,
/// R-266.
#[test]
fn r034_none_is_the_null_address_over_a_pointer_and_never_a_zero_otherwise() {
    errors_run_prints(
        "r034_none_pointer",
        NONE_OVER_POINTERS,
        "the zero of ?*u32 is none\n?*u32 carries no tag\n?u32 carries a tag\n",
    );
    errors_one_error_at(NONE_NOT_ZERO, "return meta.zero(?u32);", &[], "`?u32` has no zero");
}

const NONE_AT_THE_END: &str = r#"scope main;

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 0 {
        return count / 2;
    }
};
"#;

const NONE_BARE_RETURN: &str = r#"scope main;

const halve := fn(count: u32) -> ?u32 {
    if count % 2 == 1 {
        return;
    }
    return count / 2;
};
"#;

/// `.none` is written out every time: a `?u32` function reaching the end of its body is a compile error, unlike a
/// `Result(void, E)` one, and so is a bare `return;` in it, R-034.
#[test]
fn r034_none_is_written_out_and_never_implied() {
    let (_, code, diagnostics) = check_run(&platform_with_std(Seed(0)), NONE_AT_THE_END.as_bytes());
    let errors = errors_only(&diagnostics);
    assert_eq!((code, errors.len()), (ERRORS_EXIT_PROGRAM_WRONG, 1), "the end implies no `.none`: {diagnostics:?}");
    errors_one_error_at(NONE_BARE_RETURN, "return;", &[], "a bare `return;` implies no `.none`");
}

const OR_NORETURN_DEFAULT: &str = r#"scope main;

const meta := scope "std/meta";

const required := fn(found: ?u32) -> u32 {
    let value := found.or(meta.trap(.unreachable, "no value"));
    return value;
};
"#;

const OR_ELSE_ABSENT: &str = r#"scope main;

const fallback := fn() -> u32 {
    return 9;
};

const lazy := fn(found: ?u32) -> u32 {
    return found.or_else(fallback);
};
"#;

/// A `noreturn` default to `.or` is a compile error whose fix writes the lazy `let .some(v) := x else { ... };`, and
/// the fixed program checks; there is no `or_else`, R-034.
#[test]
fn r034_a_noreturn_default_is_an_error_whose_fix_writes_let_else_and_there_is_no_or_else() {
    let needle = "found.or(meta.trap";
    let diagnostic = errors_one_error_at(OR_NORETURN_DEFAULT, needle, &[], "a noreturn default to `.or`");
    let fixed = errors_edits_apply(OR_NORETURN_DEFAULT, &diagnostic);
    assert!(fixed.contains("let .some(") && fixed.contains(" else {"), "the fix writes `let ... else`: {fixed}");
    assert!(!fixed.contains(".or("), "the fix drops the eager `.or`: {fixed}");
    errors_checks_clean(&fixed, "the fixed program checks");
    errors_one_error_at(OR_ELSE_ABSENT, "found.or_else(", &["or_else"], "`Option` attaches no `or_else`");
}

const QUESTION_VOID_RESIDUAL: &str = r#"scope main;

const io := scope "std/io";

const Pair := struct {
    first: u32;
    second: u32;
};

const first_of := fn(pair: ?Pair) -> ?u32 {
    return pair?.first;
};

const Lookup := union {
    found: u32;
    absent;
};

const Lookup.from_residual := fn(residual: void) -> Lookup {
    return .absent;
};

const lookup := fn(key: ?u32) -> Lookup {
    let found := key?;
    return .found(found);
};

const main := fn() {
    let pair: Pair = .{ first = 3, second = 4 };
    switch first_of(pair) {
        case .some(first): {
            if first == 3 {
                io.println("first 3");
            } else {
                io.println("wrong");
            }
        };
        case .none: {
            io.println("wrong");
        };
    }
    switch first_of(.none) {
        case .some(_): {
            io.println("wrong");
        };
        case .none: {
            io.println("none");
        };
    }
    switch lookup(5) {
        case .found(_): {
            io.println("found");
        };
        case .absent: {
            io.println("wrong");
        };
    }
    switch lookup(.none) {
        case .found(_): {
            io.println("wrong");
        };
        case .absent: {
            io.println("absent");
        };
    }
};
"#;

const QUESTION_NO_RESIDUAL: &str = r#"scope main;

const first_or_zero := fn(found: ?u32) -> u32 {
    return found?;
};
"#;

/// `?` stands in a function returning `?T`, where it returns `.none`, or a type attaching `from_residual` over
/// `void`, and nowhere else: `language/core`'s `Option.from_residual` needs nothing more, R-034.
#[test]
fn r034_question_mark_stands_only_where_the_return_type_accepts_a_void_residual() {
    errors_run_prints("r034_question", QUESTION_VOID_RESIDUAL, "first 3\nnone\nfound\nabsent\n");
    errors_one_error_at(QUESTION_NO_RESIDUAL, "return found?;", &[], "`u32` accepts no `void` residual");
}

const QUESTION_IN_RESULT: &str = r#"scope main;

const positive := fn(found: ?u32) -> Result(u32, union { missing; }) {
    return found?;
};
"#;

const OR_ERROR_IN_RESULT: &str = r#"scope main;

const positive := fn(found: ?u32) -> Result(u32, union { missing; }) {
    return found.or_error(.missing)!;
};
"#;

/// A `?` in a function returning `Result(T, E)` is a compile error whose help writes `x.or_error(.missing)!`, and that
/// form checks, `or_error` being `Option`'s attached function to a `Result`, R-034.
#[test]
fn r034_question_mark_in_a_result_function_is_an_error_whose_help_writes_or_error() {
    let diagnostic = errors_one_error_at(QUESTION_IN_RESULT, "return found?;", &[], "`?` in a `Result` function");
    let helps: Vec<&str> = diagnostic["notes"]
        .as_array()
        .expect("a diagnostic carries its notes")
        .iter()
        .filter(|note| note["kind"] == "help")
        .filter_map(|note| note["text"].as_str())
        .collect();
    assert!(
        helps.iter().any(|help| help.contains("found.or_error(.missing)!")),
        "the help writes `found.or_error(.missing)!`: {helps:?}"
    );
    errors_checks_clean(OR_ERROR_IN_RESULT, "`found.or_error(.missing)!` checks");
}
