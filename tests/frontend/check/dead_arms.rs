//! `crates/frontend/src/check/dead_arms.rs`: the side of a constant condition that never runs, R-197, is in no code.

use frontend::check::{Expression, Pattern};
use frontend::database::Database;
use frontend::diagnostic::Code;
use frontend::interpret::Value;
use fuzz::generate_body::declared;

use crate::interpret::constants::{program, reported};

/// The names of the functions and constants that code generated for a function refers to.
fn callees_generated(database: &Database, name: &str) -> Vec<String> {
    let input = database.instance_input(declared(database, name)).expect("the function lowers");
    let symbols = input.callees.iter().map(|callee| &input.text[callee.symbol[0] as usize..callee.symbol[1] as usize]);
    symbols.map(|symbol| symbol.split('(').next().unwrap_or(symbol).trim_start_matches("main.").to_owned()).collect()
}

const BRANCHES: &str = "const answer := fn(wide: b8) -> b8 {
    return wide;
};

const WIDE: b8 = answer(true);

const Limits := struct {
    width: u32;
    count: u32;
};

const limits_of := fn() -> Limits {
    return .{ width = 8, count = 3 };
};

const LIMITS := limits_of();

const left := fn() -> u32 {
    return 1;
};

const right := fn() -> u32 {
    return 2;
};

const by_constant := fn() -> u32 {
    return if WIDE { left() } else { right() };
};

const by_comparison := fn() -> u32 {
    return if LIMITS.count == 4 { left() } else { right() };
};

const by_both := fn() -> u32 {
    return if WIDE and LIMITS.width == 8 { left() } else { right() };
};

const by_number := fn() -> u32 {
    return switch LIMITS.count {
        case 3: { left() };
        case _: { right() };
    };
};

const by_guard := fn(n: u32) -> u32 {
    return switch LIMITS.count {
        case 4: { by_number() };
        case 3 if n > 5: { left() };
        case _: { right() };
    };
};

const by_argument := fn(wide: b8) -> u32 {
    return if wide { left() } else { right() };
};

const depth_of := fn() -> s32 {
    return -3;
};

const DEPTH := depth_of();

const by_negative := fn() -> u32 {
    return switch DEPTH {
        case 3: { right() };
        case -3: { left() };
        case _: { right() };
    };
};

const by_sign := fn() -> u32 {
    return if DEPTH < 0 { left() } else { right() };
};

const System := enum s8 { linux = -1; windows; };
const Machine := struct { cores: u32; system: System; };

const machine_of := fn() -> Machine {
    return .{ cores = 4, system = .linux };
};

const MACHINE := machine_of();

const by_enum := fn() -> u32 {
    return if MACHINE.system == .windows { left() } else { right() };
};

const by_enum_arm := fn() -> u32 {
    return switch MACHINE.system {
        case .windows: { right() };
        case .linux: { left() };
    };
};

";

/// R-197: the side of a constant condition that never runs leaves no name in the generated code, and the interpreter,
/// which runs the whole body, gives what the other side gives.
#[test]
fn a_side_that_never_runs_is_not_generated() {
    let database = program(BRANCHES);
    assert_eq!(reported(&database), []);
    let functions = |name: &str| -> Vec<String> {
        callees_generated(&database, name).into_iter().filter(|callee| callee.starts_with(char::is_lowercase)).collect()
    };
    assert_eq!(functions("by_constant"), ["left"]);
    assert_eq!(functions("by_comparison"), ["right"]);
    assert_eq!(functions("by_both"), ["left"]);
    assert_eq!(functions("by_number"), ["left"]);
    assert_eq!(functions("by_negative"), ["left"]);
    assert_eq!(functions("by_sign"), ["left"]);
    assert_eq!(functions("by_enum"), ["right"]);
    assert_eq!(functions("by_enum_arm"), ["left"]);
    assert_eq!(functions("by_guard"), ["left", "right"]);
    assert_eq!(functions("by_argument"), ["left", "right"]);
    let whole = database.instance_check(declared(&database, "by_constant"));
    assert_eq!(whole.callees.len(), 3, "the checked body keeps both sides");
    let given_by = [
        ("by_constant", 1u8),
        ("by_comparison", 2),
        ("by_both", 1),
        ("by_number", 1),
        ("by_negative", 1),
        ("by_sign", 1),
    ];
    for (name, given) in given_by {
        let evaluation = database.evaluation(declared(&database, name), Value::of_bytes(&[]));
        assert_eq!(evaluation.outcome.as_ref().expect("a value").bytes(), [given, 0, 0, 0], "{name}");
    }
}

/// The arm that stays gives the value to the name its pattern gives it, and any other pattern of it takes all values.
#[test]
fn the_arm_that_stays_binds_its_value() {
    let database = program(&format!(
        "{BRANCHES}const by_name := fn() -> b8 {{\n    return switch WIDE {{\n        case false: {{ true }};\n        \
         case wide: {{ wide }};\n    }};\n}};\n"
    ));
    assert_eq!(reported(&database), []);
    let kept_pattern = |name: &str| {
        let body = database.instance_input(declared(&database, name)).expect("the function lowers").body;
        let switches = body.expressions.iter().filter_map(|expression| match *expression {
            Expression::Switch { arms, .. } => Some(arms),
            _ => None,
        });
        let [[start, end]] = switches.collect::<Vec<_>>()[..] else { panic!("`{name}` holds one `switch`") };
        assert_eq!(end - start, 1, "`{name}` keeps one arm");
        assert_eq!(body.patterns.len(), body.pattern_types.len(), "each pattern has its type");
        body.patterns[body.arms[start as usize].patterns[0] as usize]
    };
    assert!(matches!(kept_pattern("by_name"), Pattern::Bind(_)));
    assert_eq!(kept_pattern("by_number"), Pattern::Any);
}

/// A filled array's count is an integer's index and not a row's: the row of that index, here a call on a side that
/// never runs, stays out of the code.
#[test]
fn a_filled_array_s_count_reaches_no_row() {
    let arrays: String = (0..6).map(|index| format!("    let filled{index}: Level[2] = .{{}};\n")).collect();
    let source = format!(
        "{BRANCHES}const Level := struct {{\n    high: u32 = 7;\n}};\n\nconst skipped := fn() {{}};\n\n\
         const by_fill := fn() -> u32 {{\n    if WIDE {{}} else {{\n        skipped();\n        skipped();\n    }}\n\
         {arrays}    return left();\n}};\n"
    );
    let database = program(&source);
    let checked = database.instance_check(declared(&database, "by_fill"));
    let is_call_at_count = |expression: &Expression| {
        let Expression::Fill { value: _, count } = *expression else { return false };
        matches!(checked.expressions[count as usize], Expression::Call { .. })
    };
    assert!(checked.expressions.iter().any(is_call_at_count), "a count has the index of a call that never runs");
    let callees = callees_generated(&database, "by_fill");
    assert!(callees.contains(&"left".to_owned()) && !callees.contains(&"skipped".to_owned()), "{callees:?}");
}

/// A constant may call the function that branches on it, a cycle through values, and one without a value decides
/// nothing: each has its one report.
#[test]
fn a_condition_without_a_value_keeps_both_sides() {
    let database = program(
        "const chosen := fn() -> b8 {\n    return if CHOSEN { true } else { false };\n};\n\n\
         const CHOSEN: b8 = chosen();\n",
    );
    let [diagnostic] = &reported(&database)[..] else { panic!("one error") };
    assert_eq!(diagnostic.code, Code::NeedsItself);
    let database = program(
        "const share := fn(count: u32) -> b8 {\n    return 100 / count == 1;\n};\n\n\
         const SHARED: b8 = share(0);\n\n\
         const chosen := fn() -> u32 {\n    return if SHARED { 1 } else { 2 };\n};\n",
    );
    assert_eq!(reported(&database).len(), 1);
}
