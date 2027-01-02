//! Function values: the function a name means as a value, what a place that wants none reports, and the overloads a
//! function's name leaves undecided.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::Code;
use harness::sim::{Platform, Seed, SimulatedConsole};

use super::super::check::{SOURCE_PATH, check_error_text, check_run, codes_and_lines, platform_with_std};
use super::calls::checked;

const VALUES: &str = "scope main;

const meta := scope \"std/meta\";

const one := fn(value: u32) -> u32 {
    return value;
};

const many := fn(value: u32) -> u32 {
    return value;
};

const many := fn(value: u8) -> u32 {
    return 1;
};

const same := fn(value: $T) -> T {
    return value;
};

const take := fn(function: fn(value: u32) -> u32) -> u32 {
    return function(1);
};

const run := fn(function: fn(value: u32) -> u32, number: u32) -> u32 {
    return function(number);
};

const run := fn(function: fn(value: u8) -> u32, number: u32) -> u32 {
    return 2;
};

const use := fn(function: fn(value: u32) -> u32, number: u32) {
";

/// Checks `statement` as line 34, in a function that has the parameters `function` and `number`.
fn value_checked(statement: &str) -> Vec<(String, u64)> {
    checked(&format!("{VALUES}    {statement}\n}};\n"))
}

#[test]
fn a_functions_name_is_a_value_of_its_type() {
    for statement in [
        "let kept := one;",
        "let kept: fn(u32) -> u32 = many;",
        "let result := take(one) + take(many) + take(function);",
        "let result := (function)(number) + function(3);",
    ] {
        assert_eq!(value_checked(statement), [], "{statement}");
    }
}

/// Each statement gives one error, at its line.
#[test]
fn a_function_value_that_does_not_fit_is_one_error() {
    for (statement, code) in [
        ("let kept: fn(value: u8) -> u8 = one;", Code::TypeMismatch),
        ("let kept: fn(value: u64) -> u32 = many;", Code::TypeMismatch),
        ("let kept: u32 = one;", Code::TypeMismatch),
        ("let kept: u32 = many;", Code::TypeMismatch),
        ("let kept := many;", Code::TypeUnstated),
        // A generic function is no value at run time, R-373.
        ("let kept := same;", Code::KindWrong),
        ("let kept: fn(value: u8) -> u8 = same;", Code::KindWrong),
        ("let result := take(same);", Code::KindWrong),
        ("let kept := function();", Code::ArgumentsInvalid),
        ("let kept := function(1, 2);", Code::ArgumentsInvalid),
        ("let kept := function(true);", Code::TypeMismatch),
        ("let kept := number(1);", Code::KindWrong),
        // A function's name takes no part in the choice, so both overloads stay, R-313.
        ("let kept := run(one, 1);", Code::OverloadAmbiguous),
        ("let kept := meta.zero(fn(value: u32) -> u32);", Code::TypeMismatch),
        ("let kept := (fn(value: u32) -> u32).(number);", Code::ConversionInvalid),
    ] {
        assert_eq!(value_checked(statement), [(code.to_string(), 34)], "{statement}");
    }
}

/// No operator is declared over function types, so comparing two is the error of a missing one.
#[test]
fn function_values_are_not_compared() {
    for statement in ["let same_function := function == one;", "let other := function != function;"] {
        assert_eq!(value_checked(statement), [(Code::OperatorUnknown.to_string(), 34)], "{statement}");
    }
}

const OVERLOADS_WITH_FUNCTIONS: &str = "scope main;

const one := fn(value: u32) -> u32 { return value; };

const converting := fn(function: fn(value: u32) -> u32, value: u32) -> u32 { return 1; };
const converting := fn(function: fn(value: u32) -> u32, value: b8) -> u32 { return 1; };

const literal := fn(function: fn(value: u32) -> u32, value: u32) -> u32 { return 1; };
const literal := fn(function: fn(value: u32) -> u32, value: u8) -> u32 { return 1; };

const result := fn(function: fn(value: u32) -> u32) -> u32 { return 1; };
const result := fn(function: fn(value: u32) -> u32) -> u8 { return 1; };

const named := fn(function: fn(value: u32) -> u32, value: u8) -> u32 { return 1; };
const named := fn(function: fn(value: u8) -> u8, value: u8) -> u32 { return 1; };

const one := fn(value: u8) -> u8 { return value; };

const f := fn(n: u8, text: String) {
    STATEMENT
};
";

/// A function's name is blamed only where it alone leaves a call undecided.
#[test]
fn an_overload_choice_blames_a_functions_name_only_where_the_name_is_the_cause() {
    let platform = platform_with_std(Seed(0));
    for statement in ["let y := converting(one, n);", "let y: u8 = result(one);"] {
        let source = OVERLOADS_WITH_FUNCTIONS.replace("STATEMENT", statement);
        assert_eq!(checked(&source), [], "{statement}");
    }
    // Neither overload takes the literal's default, R-261.
    let literal = OVERLOADS_WITH_FUNCTIONS.replace("STATEMENT", "let y := literal(one, 5);");
    let (_, _, diagnostics) = check_run(&platform, literal.as_bytes());
    assert_eq!(codes_and_lines(&diagnostics), [(Code::OverloadAmbiguous.to_string(), 20)]);
    assert!(!diagnostics[0]["message"].to_string().contains("the function `one`"), "{diagnostics:?}");
    let undecided = OVERLOADS_WITH_FUNCTIONS.replace("STATEMENT", "let y := named(one, n);");
    assert_eq!(checked(&undecided), [(Code::OverloadAmbiguous.to_string(), 20)]);
    let refused = OVERLOADS_WITH_FUNCTIONS.replace("STATEMENT", "let y := converting(one, text);");
    let (_, _, diagnostics) = check_run(&platform, refused.as_bytes());
    assert_eq!(codes_and_lines(&diagnostics), [(Code::ArgumentsInvalid.to_string(), 20)]);
    let message = diagnostics[0]["message"].to_string();
    assert!(message.contains("the function `one`"), "{message}");
}

/// A literal that captures nothing is a value of its type, R-263, whose body is checked as a function's of its own.
#[test]
fn a_function_literal_is_a_value_of_its_type() {
    let source = "scope main;\n\nconst f := fn(number: u32) {\n    const step: u32 = 2;\n    STATEMENT\n};\n";
    let checked_with = |statement: &str| checked(&source.replace("STATEMENT", statement));
    for statement in [
        "let next := fn(n: u32) -> u32 { return n + step; }; let after: u32 = next(number);",
        "let next: fn(n: u32) -> u32 = fn(n: u32) -> u32 { return n; };",
        "let mut quiet := fn() {}; quiet = fn() {}; quiet();",
        "let outer := fn() -> u32 { let inner := fn() -> u32 { return step; }; return inner(); };",
        "let empty_list := fn[](n: u32) -> u32 { return n; };",
    ] {
        assert_eq!(checked_with(statement), [], "{statement}");
    }
    let refused = [
        ("let next: fn(n: u8) -> u8 = fn(n: u32) -> u32 { return n; };", Code::TypeMismatch),
        ("let next := fn(n: u32) -> u32 { return number; };", Code::NameUnknown),
        ("let next := fn(n: u32) -> u32 { return true; };", Code::TypeMismatch),
        ("let next := fn(n: Missing) {};", Code::NameUnknown),
    ];
    for (statement, code) in refused {
        assert_eq!(checked_with(statement), [(code.to_string(), 5)], "{statement}");
    }
}

/// A literal with captures passes to a call and is kept nowhere, R-053; the call itself waits for closures.
#[test]
fn a_function_literal_with_captures_stands_only_as_an_argument() {
    let program = |statement: &str| {
        format!("scope main;\nconst g := fn(step: fn(n: u32)) {{}};\nconst f := fn(k: u32) {{\n    {statement}\n}};\n")
    };
    for statement in [
        "let step := fn[k](n: u32) {};",
        "let step: fn(n: u32) = fn[k](n: u32) {};",
        "let mut step := fn(n: u32) {}; step = fn[k](n: u32) {};",
    ] {
        assert_eq!(checked(&program(statement)), [(Code::KindWrong.to_string(), 4)], "{statement}");
    }
    assert_eq!(checked(&program("g(fn[k](n: u32) {});")), []);

    let union = "const Held := union { none; call: fn(n: u32); };";
    let returned =
        format!("scope main;\n{union}\nconst f := fn(k: u32) -> Held {{\n    return .call(fn[k](n: u32) {{}});\n}};\n");
    let kept = format!(
        "scope main;\n{union}\nconst f := fn(k: u32) {{\n    let held: Held = .call(fn[k](n: u32) {{}});\n}};\n"
    );
    for source in [returned, kept] {
        assert_eq!(checked(&source), [(Code::KindWrong.to_string(), 4)], "a variant's payload: {source}");
    }
}

/// A field's default has no body around it that could declare the literal as a function.
#[test]
fn a_function_literal_in_a_default_waits_for_its_phase() {
    let source = "scope main;\nconst Step := struct { run: fn(n: u32) -> u32 = fn(n: u32) -> u32 { return n; }; };\n";
    let refused = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
    assert_eq!(refused, (2, "nya check: not supported yet: P5\n".to_owned()));
}

/// The types a literal leaves out come from its place, R-219, which a later phase reads.
#[test]
fn a_function_literal_without_types_waits_for_its_phase() {
    for (literal, phase) in [("fn(n) n", "P6"), ("fn(n) { return n; }", "P6")] {
        let source = format!("scope main;\nconst f := fn(k: u32) {{ let step: fn(n: u32) = {literal}; }};\n");
        let (code, errors) = check_error_text(&platform_with_std(Seed(0)), source.as_bytes());
        assert_eq!((code, errors), (2, format!("nya check: not supported yet: {phase}\n")), "{literal}");
    }
}

const KNOWN_FUNCTIONS: &str = "scope main;

const one := fn(value: u32) -> u32 { return value; };
const many := fn(value: u32) -> u32 { return value; };
const many := fn(value: u8) -> u32 { return 1; };
const wide := fn(value: u64) -> u64 { return value; };
const same := fn(value: $T) -> T { return value; };
const apply := fn($step: fn(value: u32) -> u32, value: u32) -> u32 { return step(value); };
const mapped := fn(value: $T, $step: fn(item: T) -> $U) -> U { return step(value); };

const use := fn(function: fn(value: u32) -> u32, number: u32) {
";

/// A `$` parameter takes a function that is known where the call is compiled, by its type, R-053.
#[test]
fn a_dollar_parameter_takes_a_function_known_at_compile_time() {
    for (statement, expected) in [
        ("let result := apply(one, number) + apply(many, number);", None),
        ("let result := apply(fn(value: u32) -> u32 { return value + 1; }, number);", None),
        ("let result: b8 = mapped(number, fn(item: u32) -> b8 { return item == 1; });", None),
        ("let result: u32 = mapped(number, one);", None),
        ("let result := apply(same, number);", None),
        ("let result := apply(function, number);", Some(Code::TypeMismatch)),
        ("let result := apply(wide, number);", Some(Code::TypeMismatch)),
        ("let result := apply(fn(value: u64) -> u32 { return 1; }, number);", Some(Code::TypeMismatch)),
        ("let result := apply(1, number);", Some(Code::TypeMismatch)),
        ("let result := mapped(number, wide);", Some(Code::TypeMismatch)),
        ("let kept: fn(function: fn(value: u32) -> u32, value: u32) -> u32 = apply;", Some(Code::TypeMismatch)),
    ] {
        let expected: Vec<(String, u64)> = expected.map(|code: Code| (code.to_string(), 12)).into_iter().collect();
        assert_eq!(checked(&format!("{KNOWN_FUNCTIONS}    {statement}\n}};\n")), expected, "{statement}");
    }
}

/// In its function a `$` parameter is called with every argument, and is a value of its type anywhere else.
#[test]
fn a_dollar_parameter_is_used_as_a_function() {
    let used = |statement: &str| {
        let source = format!(
            "scope main;\nconst one := fn(value: u32) -> u32 {{ return value; }};\n\
             const run := fn(function: fn(value: u32) -> u32) -> u32 {{ return function(1); }};\n\
             const apply := fn($step: fn(value: u32) -> u32) {{\n    {statement}\n}};\n\
             const f := fn() {{ apply(one); }};\n"
        );
        checked(&source)
    };
    for statement in ["let result := step(1);", "let kept := step;", "let result := run(step);", "apply(step);"] {
        assert_eq!(used(statement), [], "{statement}");
    }
    for (statement, code) in [
        ("let result := step();", Code::ArgumentsInvalid),
        ("let result := step(true);", Code::TypeMismatch),
        ("let result: step = 1;", Code::KindWrong),
    ] {
        assert_eq!(used(statement), [(code.to_string(), 5)], "{statement}");
    }
}

#[test]
fn a_dollar_parameter_is_declared_once() {
    let source = "scope main;\nconst apply := fn($step: fn(value: u32), $step: fn(value: u32)) {};\n";
    assert_eq!(checked(source), [(Code::NameTaken.to_string(), 2)]);
}

/// The one error stands at the declaration, and what its certain fix writes is no error, R-051.
#[test]
fn a_type_parameter_marked_with_a_dollar_is_one_error() {
    let marked = "scope main;
const same := fn($T: type, value: T) -> T {
    return value;
};
const three := fn() -> u32 { return same(u32, 3); };
";
    assert_eq!(checked(marked), [(Code::UnexpectedToken.to_string(), 2)]);
    let unknown = marked.replace("same(u32, 3)", "same(u32, missing)");
    assert_eq!(checked(&unknown), [(Code::UnexpectedToken.to_string(), 2), (Code::NameUnknown.to_string(), 5)]);
    let fixed = marked.replace('$', "");
    assert_eq!(checked(&fixed), []);
}

#[test]
fn a_dollar_parameter_takes_no_receiver() {
    let source = "scope main;
const Counter := struct { count: u32; };
const Counter.run := fn($step: fn(value: u32) -> u32) -> u32 { return step(1); };
const Counter.kept := fn(step: fn(value: u32) -> u32) -> u32 { return step(1); };
const run := fn(counter: Counter) -> u32 {
    return counter.run();
};
const kept := fn(counter: Counter) -> u32 {
    return counter.kept();
};
";
    let found = checked(source);
    let lines: Vec<u64> = found.iter().map(|error| error.1).collect();
    assert_eq!(lines, [6, 9], "{found:?}");
    assert_eq!(found[0].0, found[1].0, "with the `$` and without it the receiver is no function");
}

#[test]
fn a_literal_in_error_is_one_error_whatever_takes_it() {
    let source = "scope main;
const plain := fn(function: fn(value: u32) -> u32) -> u32 { return function(1); };
const known := fn($function: fn(value: u32) -> u32) -> u32 { return function(1); };
const generic := fn(function: fn(value: u32) -> u32, more: $T) -> u32 { return function(1); };
const both := fn(function: fn(value: u32) -> u32) -> u32 { return function(1); };
const both := fn(function: fn(value: u32) -> u32, more: $T) -> u32 { return function(1); };
const one := fn() -> u32 { return plain(fn(value: Missing) -> u32 { return 1; }); };
const two := fn() -> u32 { return known(fn(value: Missing) -> u32 { return 1; }); };
const three := fn() -> u32 { return generic(fn(value: Missing) -> u32 { return 1; }, 1); };
const four := fn() -> u32 { return both(fn(value: Missing) -> u32 { return 1; }); };
";
    let unknown = Code::NameUnknown.to_string();
    let expected: Vec<(String, u64)> = (7..=10).map(|line| (unknown.clone(), line)).collect();
    assert_eq!(checked(source), expected);
}

/// What only a literal or a function of a body calls is reached as anything else is, and its errors told once.
#[test]
fn an_instance_called_only_inside_a_body_is_checked() {
    let source = "scope main;
const added := fn(value: $T) -> T {
    return value + value;
};
const apply := fn($step: fn(value: b8) -> b8, value: b8) -> b8 { return step(value); };
const literal := fn() -> b8 {
    return apply(fn(value: b8) -> b8 { return added(value); }, true);
};
const named := fn() -> b8 {
    const inner := fn(value: b8) -> b8 { return added(value); };
    return inner(true);
};
";
    let found = checked(source);
    let lines: Vec<u64> = found.iter().map(|error| error.1).collect();
    assert_eq!(lines, [3], "{found:?}");
}

/// A literal sees the locals its list names, each to be read unless it is marked `mut`, R-053.
#[test]
fn a_literal_uses_only_what_it_captures() {
    let line_of = |list: &str, statement: &str| {
        let source = format!(
            "scope main;
const known := fn($step: fn(n: u32)) {{ step(1); }};
const run := fn(step: fn(n: u32)) {{ step(1); }};
const Pair := struct {{ left: u32; right: u32; }};
const f := fn(k: u32) {{
    let mut total: u32 = 0;
    let mut pair: Pair = .{{ left = 1, right = 2 }};
    known(fn{list}(n: u32) {{ {statement} }});
    run(fn{list}(n: u32) {{ {statement} }});
}};
"
        );
        checked(&source)
    };
    let both = |code: Code| vec![(code.to_string(), 8), (code.to_string(), 9)];
    for (list, statement) in [
        ("[k, mut total]", "total += n * k;"),
        ("[mut pair]", "pair.left = n + pair.right;"),
        ("[k]", "let mut kept := k; kept += n;"),
    ] {
        assert_eq!(line_of(list, statement), [], "{list} {statement}");
    }
    for (list, statement, code) in [
        ("[k]", "let seen := total;", Code::NameUnknown),
        ("[total]", "total += n;", Code::PlaceInvalid),
        ("[pair]", "pair.left = n;", Code::PlaceInvalid),
        ("[mut k]", "", Code::PlaceInvalid),
        ("[other]", "", Code::NameUnknown),
        ("[k, k]", "", Code::NameTaken),
        ("[k]", "let k := n;", Code::NameTaken),
    ] {
        assert_eq!(line_of(list, statement), both(code), "{list} {statement}");
    }
}

#[test]
fn a_constants_function_captures_nothing() {
    let source = "scope main;\nconst add := fn[total](value: u32) -> u32 { return value; };\n";
    assert_eq!(checked(source), [(Code::KindWrong.to_string(), 2)]);
}

/// `square` is named as an `Operation` value, in a registry entry; `tripled` only as a `$` argument.
const DISPATCH_SOURCE: &[u8] = b"scope main;

const registry := scope \"std/registry\";

const Operation := fn(value: u64) -> u64;

const square := fn(value: u64) -> u64 {
    return value * value;
};

const tripled := fn(value: u64) -> u64 {
    return value * 3;
};

const OPERATIONS: Slice(*registry.Entry(Operation)) = .{
    .{ name = \"square\", function = square },
};

const apply := fn(value: u64, $operation: Operation) -> u64 {
    return operation(value);
};

const applied := fn() -> u64 {
    return apply(7, tripled);
};

const dispatch := fn(name: String) -> u64 {
    if let .some(entry) := OPERATIONS.find(name) {
        return entry.function(7);
    }
    return 0;
};
";

/// A call through an `Operation` value reaches every function named as one, and a function passed only as a `$`
/// argument is not among them, R-263, R-340.
#[test]
fn r263_call_through_function_value_excludes_dollar_arguments() {
    let platform = platform_with_std(Seed(0));
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform };
    platform.files.write(Path::new(SOURCE_PATH), DISPATCH_SOURCE).expect("the simulated file system writes");
    let arguments = ["query", "callees", "main.dispatch", "-format", "json"].map(str::to_owned);
    let code = cli::run(&arguments, &platform);
    let output = String::from_utf8_lossy(&console.output()).into_owned();
    assert_eq!(code, 0, "nya query callees: {output}");
    assert!(output.contains("main.square"), "the call through the entry reaches `square`: {output}");
    assert!(!output.contains("main.tripled"), "`tripled`, named only as a `$` argument, is no target: {output}");
}
