//! `crates/frontend/src/check/dead_arms.rs`: the side of a constant condition that never runs, R-197, is in no code.

use std::sync::Arc;

use frontend::check::{Expression, Pattern};
use frontend::database::Database;
use frontend::diagnostic::Code;
use frontend::interpret::Value;
use fuzz::generate_body::declared;
use harness::sim::{Platform, Seed, SimulatedConsole};

use crate::interpret::constants::{program, reported};

use super::super::check::{check_run, command_error_text, platform_with_std};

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

#[test]
fn r197_a_dead_branch_is_checked_for_names_types_and_signatures() {
    let source = |condition: &str, statement: &str| {
        format!(
            "scope main;\n\nconst .{{ build, io }} := scope \"std\";\n\nconst main := fn() {{\n    if {condition} {{\n        {statement}\n    }}\n    io.println(\"linux\");\n}};\n\nconst attach := fn(handle: u32) -> u32 {{\n    return handle;\n}};\n"
        )
    };
    let dead = ["build.target.os == .windows", "build.target.os == .android"];
    for condition in dead {
        let mistyped = crate::check_source(source(condition, "let handle: u32 = \"console\";").as_bytes());
        assert_eq!((mistyped.code, mistyped.error_lines()), (1, vec![7]), "a type error under `{condition}`");
        let unknown = crate::check_source(source(condition, "console_open();").as_bytes());
        assert_eq!((unknown.code, unknown.error_lines()), (1, vec![7]), "an unknown name under `{condition}`");
        let arity = crate::check_source(source(condition, "_ = attach(1, 2);").as_bytes());
        assert_eq!((arity.code, arity.error_lines()), (1, vec![7]), "a call against its signature under `{condition}`");
    }
}

#[test]
fn r197_a_dead_branch_runs_no_requires_creates_no_instance_and_expands_no_macro() {
    let source = |condition: &str| {
        format!(
            "scope main;

const .{{ build, io }} := scope \"std\";

const Marker := struct {{
    id: u32 = 0;
}};

const console_attach := fn() -> u64
requires build.target.os == .windows
{{
    return size_of(c_long);
}};

const doubled := fn(value: $T) -> T {{
    return value + value;
}};

const main := fn() {{
    if {condition} {{
        let bytes := console_attach();
        let marker := doubled(Marker.{{}});
        let name: String = \"console\";
        io.println(f\"{{bytes}} {{marker.id}} {{name:x}}\");
    }}
    io.println(\"linux\");
}};
"
        )
    };
    let dead = crate::check_source(source("build.target.os == .windows").as_bytes());
    assert_eq!((dead.code, dead.error_lines()), (0, vec![]), "the Windows side on Linux: {:?}", dead.errors());
    let live = crate::check_source(source("build.target.os == .linux").as_bytes());
    let mut live_lines = live.error_lines();
    live_lines.sort_unstable();
    assert_eq!(
        (live.code, live_lines),
        (1, vec![16, 21, 24]),
        "live on Linux: `Marker + Marker` in the instance's body, the Windows-only `requires` at the call, the hex \
         option on a String at the literal: {:?}",
        live.errors()
    );
    let requires = live.errors().into_iter().find(|(_, line)| *line == 21).map(|(message, _)| message);
    assert!(
        requires.is_some_and(|message| message.contains("build.target.os == .windows")),
        "the failed `requires` names its entry: {:?}",
        live.errors()
    );
}

#[test]
fn r197_a_dead_branch_evaluates_no_constant_used_only_there() {
    let source = |condition: &str| {
        format!(
            "scope main;

const .{{ build, io }} := scope \"std\";

const share := fn(count: u64) -> u64 {{
    return 100 / count;
}};

const console_share := share(0);

const main := fn() {{
    if {condition} {{
        io.println(f\"{{console_share}}\");
    }}
    io.println(\"linux\");
}};
"
        )
    };
    let dead = crate::check_source(source("build.target.os == .windows").as_bytes());
    assert_eq!(
        (dead.code, dead.error_lines()),
        (0, vec![]),
        "a constant only the Windows side uses: {:?}",
        dead.errors()
    );
    let live = crate::check_source(source("build.target.os == .linux").as_bytes());
    let errors = live.errors();
    assert_eq!((live.code, live.error_lines()), (1, vec![9]), "the same constant on a live side: {errors:?}");
    assert!(errors[0].0.contains("division"), "the compile time trap names its kind: {errors:?}");
}

#[test]
fn r197_a_dead_switch_arm_is_checked_and_runs_nothing() {
    let source = |os: &str, statement: &str| {
        format!(
            "scope main;

const .{{ build, io }} := scope \"std\";

const console_attach := fn() -> u64
requires build.target.os == .windows
{{
    return size_of(c_long);
}};

const main := fn() {{
    switch build.target.os {{
        case .{os}: {{
            {statement}
        }};
        case _: {{}};
    }}
    io.println(\"linux\");
}};
"
        )
    };
    let attach = "io.println(f\"{console_attach()}\");";
    let dead = crate::check_source(source("windows", attach).as_bytes());
    assert_eq!((dead.code, dead.error_lines()), (0, vec![]), "the Windows arm on Linux: {:?}", dead.errors());
    let mistyped = crate::check_source(source("windows", "let handle: u32 = \"console\";").as_bytes());
    assert_eq!((mistyped.code, mistyped.error_lines()), (1, vec![14]), "a type error in the dead arm");
    let live = crate::check_source(source("linux", attach).as_bytes());
    assert_eq!(
        (live.code, live.error_lines()),
        (1, vec![14]),
        "the Linux arm runs the Windows-only `requires`: {:?}",
        live.errors()
    );
}

#[test]
fn r197_an_unroll_for_copy_drops_its_if_let_over_a_compile_time_none_unchecked() {
    let source = |name_tag: &str| {
        format!(
            "scope main;

const .{{ io, math, meta }} := scope \"std\";

const Bounds := struct {{
    minimum: u32;
    maximum: u32;
}};

const Settings := struct {{
    #Bounds.{{ minimum = 1, maximum = 9 }}
    volume: u32 = 20;
{name_tag}
    name: String = \"player\";
}};

const Settings.clamp := fn(settings: *mut Settings) {{
    unroll for field in meta.fields(Settings) {{
        if let .some(range) := meta.tag_find(field, Bounds) {{
            let value := meta.field_get(*settings, field);
            meta.field_set(settings, field, math.clamp(value, range.minimum..=range.maximum));
        }}
    }}
}};

const main := fn() {{
    let mut settings := Settings.{{}};
    settings.clamp();
    io.println(f\"{{settings.volume}} {{settings.name}}\");
}};
"
        )
    };
    let untagged = crate::run_source("r197_unroll_none", source("").as_bytes(), &[]);
    assert_eq!(
        (untagged.code, untagged.stdout.as_str()),
        (0, "9 player\n"),
        "the String field's copy never meets `math.clamp`: {:?}",
        untagged.errors()
    );
    let tagged = crate::check_source(source("    #Bounds.{ minimum = 1, maximum = 9 }").as_bytes());
    assert_eq!(
        (tagged.code, tagged.error_lines()),
        (1, vec![21]),
        "a tag on the String field makes its copy's arm live and checked: {:?}",
        tagged.errors()
    );
}

#[test]
fn r197_a_dead_branch_error_fails_the_build_in_every_mode() {
    let source = b"scope main;

const .{ build, io } := scope \"std\";

const main := fn() {
    if build.target.os == .windows {
        let handle: u32 = \"console\";
    }
    io.println(\"linux\");
};
";
    let platform = harness::sim::Platform::real();
    let files = [("build.nl", crate::ANY_MODE_BUILD), ("src/main.nl", source.as_slice())];
    let directory = crate::case_write(&platform, "r197_every_mode", &files);
    for mode in ["debug", "dev", "release", "test", "bench", "fuzz", "coverage", "profile"] {
        let outcome = crate::nya(&platform, &["build", crate::word(&directory), mode]);
        assert_eq!((outcome.code, outcome.error_lines()), (1, vec![7]), "nya build {mode}: {:?}", outcome.errors());
    }
}

/// What a build does not generate it checks all the same: an error in a function, a constant or a type nothing uses, a
/// form of a later phase and a frame past the largest, in the root file or in another, end `nya build` and `nya run` as
/// they end `nya check`. Each is said alone: a root without `main` adds no second error to it. Without the error the
/// build leaves an unreached function out.
#[test]
fn r197_an_error_in_what_the_program_never_reaches_fails_the_build() {
    let root = "scope main;\n\nconst shapes := scope \"shapes\";\n\nconst main := fn() {\n    shapes.draw();\n};\n";
    let shapes = "scope shapes;\n\npub const draw := fn() {};\n";
    let wrong = [
        ("a function's body", "const unused := fn() -> u32 {\n    return true;\n};\n", "N0009"),
        ("a name that is not there", "const unused := fn() {\n    gone();\n};\n", "N0008"),
        ("a constant", "const UNUSED: u32 = true;\n", "N0009"),
        ("a type", "const Unused := struct {\n    value: Gone;\n};\n", "N0008"),
        ("a frame", "const unused := fn(value: u64[300000000]) {\n    let mut held := value;\n};\n", "N0026"),
        (
            "a form of a later phase",
            "const Point := struct {\n    x: u32;\n};\n\n\
             const unused := fn(a: Point, b: Point) -> b8 {\n    return a == b;\n};\n",
            "P6",
        ),
    ];
    let platform = harness::sim::Platform::real();
    for (what, declaration, said) in wrong {
        for root in [root.to_owned(), root.replace("const main", "const start")] {
            let added = |file: &str| format!("{file}\n{declaration}");
            for (place, main, other) in
                [("main.nl", added(&root), shapes.to_owned()), ("shapes.nl", root.clone(), added(shapes))]
            {
                let files = [("main.nl", main.as_bytes()), ("shapes.nl", other.as_bytes())];
                let directory = crate::case_write(&platform, "r197_never_reached", &files);
                let path = directory.join("main.nl");
                for command in ["check", "build", "run"] {
                    let case = format!("nya {command} with {what} wrong in {place}: {main}");
                    let outcome = crate::nya(&platform, &[command, crate::word(&path)]);
                    let codes: Vec<_> = outcome.diagnostics.iter().map(|diagnostic| &diagnostic["code"]).collect();
                    if said.starts_with('N') {
                        assert_eq!(codes, [said], "{case}");
                        assert_eq!(outcome.code, 1, "{case}");
                        continue;
                    }
                    assert_eq!(codes, [""; 0], "{case}");
                    let (code, errors) = command_error_text(&platform, command, &path);
                    assert_eq!((code, errors), (2, format!("nya {command}: not supported yet: {said}\n")), "{case}");
                }
                let executable = directory.join("out/bin/main");
                assert!(!platform.files.exists(&executable), "{what} in {place} gives no executable: {main}");
            }
        }
    }
    let main = format!("{root}\nconst unused := fn() -> u32 {{\n    return 1;\n}};\n");
    let files = [("main.nl", main.as_bytes()), ("shapes.nl", shapes.as_bytes())];
    let path = crate::case_write(&platform, "r197_left_out", &files).join("main.nl");
    for (command, is_generated) in [("check", true), ("build", false)] {
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform.clone() };
        let words = [command, crate::word(&path), "-compiler_dump", "codegen"];
        assert_eq!(cli::run(&words.map(str::to_owned), &platform), 0, "nya {command}: {main}");
        let dump = String::from_utf8_lossy(&console.output()).into_owned();
        assert!(dump.contains("main.main"), "nya {command}: {dump}");
        assert_eq!(dump.contains("main.unused"), is_generated, "nya {command}: {dump}");
    }
}

/// A dead-branch fixture: its program, then the exit code and the 1-based line of each error `nya check` gives on the
/// host's Linux target.
struct DeadBranch {
    name: &'static str,
    source: &'static [u8],
    code: u8,
    lines: &'static [u64],
}

const DEAD_BRANCHES: &[DeadBranch] = &[
    DeadBranch {
        name: "a Windows-only requires behind a false compile time condition",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst console_attach := fn()\nrequires build.target.os == .windows\n{\n};\n\nconst main := fn() {\n    if build.target.os == .windows {\n        console_attach();\n    }\n};\n",
        code: 0,
        lines: &[],
    },
    DeadBranch {
        name: "a type error on the dead side",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst console_attach := fn()\nrequires build.target.os == .windows\n{\n};\n\nconst main := fn() {\n    if build.target.os == .windows {\n        console_attach(1);\n    }\n};\n",
        code: 1,
        lines: &[12],
    },
    DeadBranch {
        name: "a size on the dead side checked as a type and never evaluated, a missing one an error",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst main := fn() {\n    if build.target.os == .windows {\n        _ = size_of(u64);\n        _ = size_of(Missing);\n    }\n};\n",
        code: 1,
        lines: &[8],
    },
    DeadBranch {
        name: "the Windows-only requires on the live side",
        source: b"scope main;\n\nconst .{ build } := scope \"std\";\n\nconst console_attach := fn()\nrequires build.target.os == .windows\n{\n};\n\nconst main := fn() {\n    console_attach();\n};\n",
        code: 1,
        lines: &[11],
    },
];

/// On the side of an `if` whose compile time condition is false, names, types and signatures are checked and nothing
/// runs: a Windows-only `requires` passes on Linux there and fails on the live side, R-197.
#[test]
fn r197_dead_branch_fixtures_with_a_windows_only_requires() {
    let platform = platform_with_std(Seed(0));
    for fixture in DEAD_BRANCHES {
        let (_, code, diagnostics) = check_run(&platform, fixture.source);
        let lines: Vec<u64> =
            diagnostics.iter().filter_map(|diagnostic| diagnostic["spans"][0]["line"].as_u64()).collect();
        assert_eq!((code, lines.as_slice()), (fixture.code, fixture.lines), "{}: {diagnostics:?}", fixture.name);
    }
}
