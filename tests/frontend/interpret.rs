//! `crates/frontend/src/interpret.rs` over memory: the reference mode traps on every fixture of `tests/semantics/`,
//! one or more per entry of R-325's closed list an execution shows, and runs each fixture's legal twin to its value,
//! R-349, R-335; it never checks an access through a `foreign` pointer, R-327; and the interpreter itself traps reading
//! an unwritten `push_uninitialized` slot, R-328. Each program runs through `fuzz::executors::calls_run`.
//!
//! `crates/frontend/src/interpret.rs`: the compile time interpreter replaces the frame of a `tail` call and of a self
//! call as a `return` operand, as the backend does, so constant evaluation recurses in constant stack, R-390, R-070:
//! the interpreter's frame peak, its trace counter `interpret.frames_peak`, is the same for 10 calls as for 10^8, which
//! is what the 64 KiB thread stack of P3's exit criterion means for heap frames, COMPILER_SPEC, The interpreter.
//!
//! `crates/frontend/src/interpret.rs`: compile time code computes integers as run time code does and traps where it
//! traps, each trap a compile error naming its kind, R-032, R-121.
//!
//! The compile time interpreter: what compile time code may reach, R-077, and its execution under the target's
//! layouts and floats with a step budget that a memo hit charges again, R-080.
//!
//! The compile time interpreter of `crates/frontend/src/interpret.rs`: a hot compile time function tiers up to ORC
//! `-O0` in the compiler's process and gives the interpreter's result, R-345.
//!
//! `crates/frontend/src/interpret.rs` from outside: compile time functions derive what their callers bind with
//! `const`, and compile time code has no effects, no clock and no entropy, R-074, R-078, R-079.

mod bytecode;
pub(crate) mod constants;
mod entries;
mod interning;
mod memory;
mod report;
mod scalar;
mod values;

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::executors::{Call, Executor, Outcome, RunOptions, Value, calls_run};
use harness::sim::{
    Environment, FileSystem, Platform, RealEnvironment, RealFileSystem, Seed, SimulatedClock, SimulatedConsole,
    SimulatedEntropy,
};

use super::check::{check_run, no_diagnostic, one_error_at, platform_with_std};
use super::constant::{
    diagnostic_text, diagnostics_of, primary_position, real_run, real_run_with, span_lines, standard_output,
};
use crate::{case_write, check_source, nya, run_source, word};

const SEMANTICS_DIRECTORY: &str = "tests/semantics";
/// Where the twins and probes written here go, under the build's own directory.
const PROGRAM_DIRECTORY: &str = "target/frontend_tests/interpret";
const LANGUAGE_SPEC_PATH: &str = "docs/LANGUAGE_SPEC.md";

/// One fixture of `tests/semantics/`: its name, the R-325 entry it shows, the trap kind of R-121 its `.expected`
/// holds, and its legal twin, the fixture with `illegal` replaced by `legal`, which returns `returned`.
struct Fixture {
    name: &'static str,
    entry: Entry,
    kind: &'static str,
    illegal: &'static str,
    legal: &'static str,
    returned: u32,
}

/// The entries of R-325's closed list an execution shows at P3, and the read R-328 makes a trap.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Entry {
    /// An access outside the provenance the pointer was derived from, one past the end included, R-327.
    OutsideProvenance,
    /// An access through a pointer whose target's lifetime ended, R-327.
    EndedLifetime,
    /// A value outside its type's valid bit patterns, R-329.
    InvalidValue,
    /// A read of a slot before it is written, R-328, R-277.
    Uninitialized,
}

const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "c_bool_two",
        entry: Entry::InvalidValue,
        kind: "tag",
        illegal: "memset(&mut ready, 2, 1)",
        legal: "memset(&mut ready, 1, 1)",
        returned: 1,
    },
    Fixture {
        name: "cross_push_step",
        entry: Entry::OutsideProvenance,
        kind: "memory",
        illegal: "meta.element(first.start, 2)",
        legal: "meta.element(second.start, 0)",
        returned: 9,
    },
    Fixture {
        name: "ended_lifetime_block",
        entry: Entry::EndedLifetime,
        kind: "memory",
        illegal: "if true {\n        let inner: u32 = 7;\n        target = &inner;\n    }",
        legal: "let inner: u32 = 7;\n    target = &inner;",
        returned: 7,
    },
    Fixture {
        name: "ended_lifetime_reset",
        entry: Entry::EndedLifetime,
        kind: "memory",
        illegal: "    memory.reset();\n",
        legal: "",
        returned: 3,
    },
    Fixture {
        name: "invalid_char_from_c",
        entry: Entry::InvalidValue,
        kind: "tag",
        illegal: "SURROGATE: u32 = 0xd800;",
        legal: "SURROGATE: u32 = 0x41;",
        returned: 0x41,
    },
    Fixture {
        name: "invalid_enum_from_c",
        entry: Entry::InvalidValue,
        kind: "tag",
        illegal: "memset(&mut mode, 7, 1)",
        legal: "memset(&mut mode, 1, 1)",
        returned: 2,
    },
    Fixture {
        name: "invalid_union_tag_from_c",
        entry: Entry::InvalidValue,
        kind: "tag",
        illegal: "memset(&mut shape, 255, meta.size_of(Shape))",
        legal: "memset(&mut shape, 255, 0)",
        returned: 1,
    },
    Fixture {
        name: "out_of_provenance_step",
        entry: Entry::OutsideProvenance,
        kind: "memory",
        illegal: "meta.element(&items[0], 4)",
        legal: "meta.element(&items[0], 3)",
        returned: 4,
    },
    Fixture {
        name: "push_uninitialized_read",
        entry: Entry::Uninitialized,
        kind: "uninitialized",
        illegal: "return slots[0];",
        legal: "return slots[1];",
        returned: 5,
    },
];

/// The requirements R-335 names as the core's prose besides the scalars of R-030 to R-045: pointers, aggregates, the
/// store, valid values, evaluation order, trap points, the memory model and the closed list of illegal behaviour.
const CORE_PROSE: &[&str] = &["R-327", "R-330", "R-277", "R-328", "R-329", "R-326", "R-121", "R-333", "R-325"];
/// The scalars of R-335's value domain, R-030 to R-045, by number.
const SCALAR_PROSE: std::ops::RangeInclusive<u32> = 30..=45;
/// Where R-267's list of core forms ends and the `language/core` forms over it begin.
const CORE_FORMS_END: &str = "Everything else is `language/core` code over it";

/// The ids `R-NNN` R-267 cites for its core forms, the text from its `**R-267**` to `CORE_FORMS_END`, in order.
fn core_form_ids(specification: &str) -> Vec<String> {
    let start = specification.find("**R-267**").expect("LANGUAGE_SPEC holds R-267") + "**R-267**".len();
    let length = specification[start..].find(CORE_FORMS_END).expect("R-267 names where the language/core forms begin");
    let forms = &specification[start..start + length];
    let mut ids = Vec::new();
    for (offset, _) in forms.match_indices("R-") {
        let digits = forms.as_bytes().get(offset + 2..offset + 5).unwrap_or_default();
        if digits.len() == 3 && digits.iter().all(u8::is_ascii_digit) {
            ids.push(forms[offset..offset + 5].to_owned());
        }
    }
    ids
}

fn options(executor: Executor) -> RunOptions {
    RunOptions { executor, budgets: None, planted: None }
}

fn probe_calls() -> [Call; 1] {
    [Call { function: "probe".to_owned(), arguments: Vec::new() }]
}

fn returned_u32(value: u32) -> Outcome {
    Outcome::Returned(Value { type_name: "u32".to_owned(), bytes: value.to_le_bytes().to_vec() })
}

fn fixture_path(name: &str) -> PathBuf {
    Path::new(SEMANTICS_DIRECTORY).join(format!("{name}.nl"))
}

fn fixture_text(path: &Path) -> String {
    let bytes = RealFileSystem::new().read(path).unwrap_or_else(|error| panic!("{} reads: {error}", path.display()));
    String::from_utf8(bytes).expect("a fixture is UTF-8")
}

/// `probe`'s outcomes under `executor` for the program at `path`, the reason it did not run as the panic.
fn probe_run(platform: &Platform, path: &Path, executor: Executor) -> Vec<Outcome> {
    calls_run(platform, path, &options(executor), &probe_calls())
        .unwrap_or_else(|error| panic!("{} runs under {executor:?}: {error}", path.display()))
}

/// Writes `source` to `PROGRAM_DIRECTORY/<name>/main.nl` and returns the path.
fn program_write(platform: &Platform, name: &str, source: &str) -> PathBuf {
    let path = Path::new(PROGRAM_DIRECTORY).join(name).join("main.nl");
    platform.files.write(&path, source.as_bytes()).expect("the program writes");
    path
}

/// The fixture names `tests/semantics/` holds, each `.nl` with its `.expected`, sorted.
fn fixture_names() -> Vec<String> {
    let entries = RealFileSystem::new()
        .read_dir(Path::new(SEMANTICS_DIRECTORY))
        .unwrap_or_else(|error| panic!("{SEMANTICS_DIRECTORY} lists: {error}"));
    let mut names: Vec<String> = entries
        .iter()
        .filter(|path| path.extension().is_some_and(|extension| extension == "nl"))
        .map(|path| path.file_stem().and_then(|stem| stem.to_str()).expect("a fixture has a UTF-8 name").to_owned())
        .collect();
    names.sort();
    names
}

#[test]
fn r335_semantics_fixtures_cover_the_closed_list_and_each_traps_with_its_kind() {
    let specification = fixture_text(Path::new(LANGUAGE_SPEC_PATH));
    let scalars = SCALAR_PROSE.map(|number| format!("R-{number:03}"));
    let prose: Vec<String> = CORE_PROSE.iter().map(|id| (*id).to_owned()).chain(scalars).collect();
    for id in &prose {
        assert!(specification.contains(&format!("**{id}**")), "the core's prose holds {id} as a requirement");
    }
    let forms = core_form_ids(&specification);
    assert!(!forms.is_empty(), "R-267 cites a requirement for its core forms");
    for id in &forms {
        assert!(specification.contains(&format!("**{id}**")), "the core form R-267 cites as {id} is a requirement");
    }
    let names = fixture_names();
    let listed: Vec<String> = FIXTURES.iter().map(|fixture| fixture.name.to_owned()).collect();
    assert_eq!(names, listed, "{SEMANTICS_DIRECTORY} holds exactly the fixtures listed here, each with a twin");
    for entry in [Entry::OutsideProvenance, Entry::EndedLifetime, Entry::InvalidValue, Entry::Uninitialized] {
        assert!(FIXTURES.iter().any(|fixture| fixture.entry == entry), "{entry:?} has a fixture");
    }
    let platform = Platform::real();
    let mut missed = Vec::new();
    for fixture in FIXTURES {
        let path = fixture_path(fixture.name);
        let expected = fixture_text(&path.with_extension("expected"));
        assert_eq!(expected, format!("{}\n", fixture.kind), "{}.expected holds its kind and a newline", fixture.name);
        let outcomes = probe_run(&platform, &path, Executor::Reference);
        if outcomes != [Outcome::Trapped(fixture.kind.to_owned())] {
            missed.push(format!("{}: {outcomes:?}, not a trap of kind {}", fixture.name, fixture.kind));
        }
    }
    assert_eq!(missed, Vec::<String>::new(), "the reference mode traps on every fixture of the closed list");
}

#[test]
fn r349_reference_mode_runs_each_fixtures_legal_twin_to_its_value() {
    let platform = Platform::real();
    let mut wrong = Vec::new();
    for fixture in FIXTURES {
        let source = fixture_text(&fixture_path(fixture.name));
        assert_eq!(source.matches(fixture.illegal).count(), 1, "{} holds its illegal step once", fixture.name);
        let twin = source.replace(fixture.illegal, fixture.legal);
        let path = program_write(&platform, &format!("twin_{}", fixture.name), &twin);
        let outcomes = probe_run(&platform, &path, Executor::Reference);
        if outcomes != [returned_u32(fixture.returned)] {
            wrong.push(format!("{}: {outcomes:?}, not {}", fixture.name, fixture.returned));
        }
    }
    assert_eq!(wrong, Vec::<String>::new(), "the reference mode traps on the illegal step alone, never its twin");
}

const FOREIGN_STEP: &str = "\
scope foreign_step;

const meta := scope \"std/meta\";

@c_import(.{ library = \"c\" })
const calloc: fn(count: u64, size: u64) -> ?*u8;

@c_import(.{ library = \"c\" })
const free: fn(memory: *u8);

const foreign_read := fn(bytes: *u8) -> u8 {
    let far := meta.element(bytes, 8);
    let read := *far;
    free(bytes);
    return read;
};

const probe := fn() -> u8 {
    return switch calloc(16, 1) {
        case .some(bytes): { foreign_read(bytes) };
        case .none: { 1 };
    };
};
";

#[test]
fn r327_reference_mode_never_checks_an_access_through_a_foreign_pointer() {
    let platform = Platform::real();
    let path = program_write(&platform, "foreign_step", FOREIGN_STEP);
    assert_eq!(
        probe_run(&platform, &path, Executor::Reference),
        [Outcome::Returned(Value { type_name: "u8".to_owned(), bytes: vec![0] })],
        "a step through a pointer C made is foreign, never checked, and reads C's zeroed byte"
    );
}

const STEP_WITHOUT_ACCESS: &str = "\
scope step_without_access;

const meta := scope \"std/meta\";

// Steps past the end and far outside the local, neither followed by an access, so nothing traps, R-327.
const probe := fn() -> u32 {
    let items: u32[4] = .{ 1, 2, 3, 4 };
    let past := meta.element(&items[0], 4);
    let far := meta.element(&items[0], 1000);
    return items[3];
};
";

#[test]
fn r327_reference_mode_lets_a_step_out_of_provenance_pass_without_an_access() {
    let platform = Platform::real();
    let path = program_write(&platform, "step_without_access", STEP_WITHOUT_ACCESS);
    assert_eq!(
        probe_run(&platform, &path, Executor::Reference),
        [returned_u32(4)],
        "meta.element steps unchecked to any element; only a load or store outside the provenance traps"
    );
}

#[test]
fn r328_interpreter_traps_reading_an_unwritten_push_uninitialized_slot() {
    let platform = Platform::real();
    let path = fixture_path("push_uninitialized_read");
    assert_eq!(
        probe_run(&platform, &path, Executor::Interpreter),
        [Outcome::Trapped("uninitialized".to_owned())],
        "the interpreter's initialization mask traps the read, outside the reference mode too"
    );
}

const SOURCE_DIRECTORY: &str = "target/frontend_tests/r390_interpreter";

/// The counter of the deepest the interpreter's frame stack grew, in frames.
const FRAMES_PEAK: &str = "interpret.frames_peak";

/// Each case evaluated by the interpreter as a constant, `COUNT` calls: a tail cycle of two functions, one over an
/// aggregate argument, and a self call without `tail`; the executable only compares the constants. `COUNT_TEXT` is
/// replaced by the count. Each constant is one top level evaluation of 10^8 calls, as P3's exit criterion asks; how
/// R-080's step budget admits them is open under `## Questions` in `TODO.md`.
const COUNT_TEXT: &str = "100_000_000";
const SOURCE: &str = r#"scope interpreted_tails;

const io := scope "std/io";

const COUNT: u64 = 100_000_000;

const Walk := struct {
    count: u64;
    steps: u64;
};

const report := fn(passed: b8, name: String) {
    if passed {
        io.println(name);
    } else {
        io.println("wrong");
    }
};

const even := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return tail odd(count - 1, steps + 1);
};

const odd := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return tail even(count - 1, steps + 1);
};

const walk_forth := fn(walk: Walk) -> u64 {
    if walk.count == 0 {
        return walk.steps;
    }
    return tail walk_back(.{ count = walk.count - 1, steps = walk.steps + 1 });
};

const walk_back := fn(walk: Walk) -> u64 {
    if walk.count == 0 {
        return walk.steps;
    }
    return tail walk_forth(.{ count = walk.count - 1, steps = walk.steps + 1 });
};

const countdown := fn(count: u64, steps: u64) -> u64 {
    if count == 0 {
        return steps;
    }
    return countdown(count - 1, steps + 1);
};

const CYCLE := even(COUNT, 0);
const AGGREGATE_CYCLE := walk_forth(.{ count = COUNT, steps = 0 });
const SELF_CALL := countdown(COUNT, 0);

const main := fn() {
    report(CYCLE == COUNT, "tail cycle");
    report(AGGREGATE_CYCLE == COUNT, "aggregate tail cycle");
    report(SELF_CALL == COUNT, "self call");
};
"#;

/// `nya run` of `SOURCE` with `count` calls per case and the trace on: its stdout and the frame peak counter's total.
fn interpreted_run(count: &str) -> (String, u64) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..crate::process::platform_limited() };
    let directory = Path::new(SOURCE_DIRECTORY).join(count);
    let (source_path, trace_path) = (directory.join("main.nl"), directory.join("trace.json"));
    let source = SOURCE.replace(COUNT_TEXT, count);
    platform.files.write(&source_path, source.as_bytes()).expect("the program writes");
    let arguments = [
        "run",
        source_path.to_str().expect("a UTF-8 path"),
        "-format",
        "json",
        "-compiler_trace",
        trace_path.to_str().expect("a UTF-8 path"),
    ]
    .map(str::to_owned);
    assert_eq!(cli::run(&arguments, &platform), 0, "{count}: nya run evaluates the constants and runs");
    let events: Vec<serde_json::Value> = String::from_utf8(console.output())
        .expect("json lines are UTF-8")
        .lines()
        .map(|line| serde_json::from_str(line).expect("every line is one JSON event"))
        .collect();
    let stdout: String = events
        .iter()
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str())
        .collect();
    let summary = events.last().expect("a summary closes the output");
    assert_eq!((summary["event"].as_str(), summary["exit_code"].as_u64()), (Some("summary"), Some(0)), "{count}");
    let trace: serde_json::Value =
        serde_json::from_slice(&platform.files.read(&trace_path).expect("the trace is written")).expect("JSON");
    let peaks: Vec<u64> = trace["traceEvents"]
        .as_array()
        .expect("traceEvents")
        .iter()
        .filter(|event| event["name"] == FRAMES_PEAK && event["ph"] == "C")
        .filter_map(|event| event["args"]["value"].as_u64())
        .collect();
    let peak = peaks.last().copied().unwrap_or_else(|| panic!("{count}: the trace holds `{FRAMES_PEAK}`"));
    (stdout, peak)
}

#[test]
fn r390_tail_cycle_and_self_call_run_in_constant_stack_in_the_interpreter() {
    let (few_stdout, few_peak) = interpreted_run("10");
    let (stdout, peak) = interpreted_run(COUNT_TEXT);
    for output in [&few_stdout, &stdout] {
        assert_eq!(output, "tail cycle\naggregate tail cycle\nself call\n");
    }
    assert!(few_peak > 0, "the interpreter counts its frames");
    assert_eq!(peak, few_peak, "10^8 calls per case grow the frame stack no deeper than 10 do");
}

const CONSTANTS_VALID: &str = "scope main;

const LIMIT: u8 = 255;
const WRAPPED: u8 = LIMIT +% 1;
const FITS: u8 = LIMIT - 1;
const MINIMUM: s8 = -128;
const DIFFERENCE: s8 = MINIMUM -% 1;
const WIDE: u128 = 18446744073709551615;
const SQUARE: u128 = WIDE * WIDE;
const LANES: u32x4 = .{ 1, 4294967295, 2, 3 };
const DOUBLED: u32x4 = LANES +% LANES;

const main := fn() {
    assert WRAPPED == 0;
    assert FITS == 254;
    assert DIFFERENCE == 127;
    assert SQUARE == 340282366920938463426481119284349108225;
    assert DOUBLED == .{ 2, 4294967294, 4, 6 };
};
";

/// Each source's last constant overflows while it is evaluated; a vector's lanes 1 and 2 both overflow.
const CONSTANTS_OVERFLOWING: &[(&str, &str)] = &[
    ("scope main;\n\nconst LIMIT: u8 = 255;\nconst OVER: u8 = LIMIT + 1;\n", "const OVER: u8 = LIMIT + 1;"),
    ("scope main;\n\nconst MINIMUM: s8 = -128;\nconst BELOW: s8 = MINIMUM - 1;\n", "const BELOW: s8 = MINIMUM - 1;"),
    (
        "scope main;\n\nconst SMALLEST: s64 = -9223372036854775808;\nconst FLIPPED: s64 = SMALLEST * -1;\n",
        "const FLIPPED: s64 = SMALLEST * -1;",
    ),
    (
        "scope main;\n\nconst HALF: u128 = 18446744073709551616;\nconst SQUARE: u128 = HALF * HALF;\n",
        "const SQUARE: u128 = HALF * HALF;",
    ),
    (
        "scope main;\n\nconst LANES: u32x4 = .{ 1, 4294967295, 4294967295, 3 };\nconst DOUBLED: u32x4 = LANES + LANES;\n",
        "const DOUBLED: u32x4 = LANES + LANES;",
    ),
];

#[test]
fn r032_overflow_in_compile_time_code_is_a_compile_error_naming_overflow() {
    let platform = platform_with_std(Seed(0));
    no_diagnostic(&platform, CONSTANTS_VALID, "wrapping and fitting arithmetic evaluates at compile time");
    for (source, marker) in CONSTANTS_OVERFLOWING {
        let message = one_error_at(&platform, source, marker);
        assert!(message.contains("overflow"), "`{marker}` names the trap kind overflow: {message}");
    }
}

/// Whether `message` names lane `lane` as `lane <n>`, the number not continued by another digit.
fn names_lane(message: &str, lane: u64) -> bool {
    let named = format!("lane {lane}");
    message.match_indices(named.as_str()).any(|(start, _)| {
        let after = message[start + named.len()..].chars().next();
        !after.is_some_and(|next| next.is_ascii_digit())
    })
}

#[test]
fn r032_a_compile_time_vector_overflow_names_the_first_overflowing_lane() {
    let platform = platform_with_std(Seed(0));
    let (source, marker) = CONSTANTS_OVERFLOWING[CONSTANTS_OVERFLOWING.len() - 1];
    let message = one_error_at(&platform, source, marker);
    assert!(message.contains("overflow"), "`{marker}` names the trap kind overflow: {message}");
    assert!(names_lane(&message, 1), "`{marker}` names lane 1, the first that overflowed: {message}");
    assert!(!names_lane(&message, 2), "`{marker}` names only the first overflowing lane: {message}");
}

/// The largest power of two of rounds the budget search tries before it gives up.
const ROUNDS_EXPONENT_MAX: u32 = 40;

fn c_import_source(last: &str) -> Vec<u8> {
    format!(
        "scope main;

@c_import(.{{ library = \"c\" }})
const getpid: fn() -> s32;

const inner := fn() -> s32 {{
    return getpid();
}};

const outer := fn() -> s32 {{
    return inner();
}};

{last}
"
    )
    .into_bytes()
}

const PRINT_SOURCE: &[u8] = b"scope main;

const io := scope \"std/io\";

const greet := fn() -> u64 {
    io.println(\"hello at compile time\");
    return 1;
};

const GREETED: u64 = greet();
";

#[test]
fn r077_compile_time_call_reaching_c_import_is_error_naming_call_path() {
    let platform = platform_with_std(Seed(0));
    let run_time = c_import_source("const process_read := fn() -> s32 {\n    return outer();\n};");
    let (_, code, diagnostics) = check_run(&platform, &run_time);
    assert_eq!((code, diagnostics.len()), (0, 0), "the same path at run time checks: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &c_import_source("const PROCESS: s32 = outer();"));
    assert_eq!((code, diagnostics.len()), (1, 1), "a constant reaching a C import: {diagnostics:?}");
    assert_eq!(primary_position(&diagnostics[0]), (Some(14), Some(22)), "the error is at the compile time call");
    let text = diagnostic_text(&diagnostics[0]);
    for name in ["outer", "inner", "getpid"] {
        assert!(text.contains(name), "the error names `{name}` on the call path: {text}");
    }
}

#[test]
fn r077_compile_time_call_reaching_platform_module_is_error_naming_call_path() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, PRINT_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "a constant printing through std/io: {diagnostics:?}");
    assert_eq!(primary_position(&diagnostics[0]), (Some(10), Some(22)), "the error is at the compile time call");
    let text = diagnostic_text(&diagnostics[0]);
    for name in ["greet", "println"] {
        assert!(text.contains(name), "the error names `{name}` on the call path: {text}");
    }
}

/// The single rounding of `math.fma(1 + 2^-12, 1 + 2^-12, -(1 + 2^-11))`: 2^-24, where the product rounded first, a tie
/// to even, leaves 0.
const FUSED_BITS: u32 = 0x3380_0000;
/// Half the smallest normal `f32`, the subnormal a flush to zero would lose.
const SUBNORMAL_BITS: u32 = 0x0040_0000;

fn layout_source(cells: u64) -> Vec<u8> {
    format!(
        "scope main;

const io := scope \"std/io\";
const math := scope \"std/math\";
const convert := scope \"std/convert\";
const meta := scope \"std/meta\";

const Record := struct {{
    small: u8;
    large: u64;
    last: u16;
}};

const RECORD_SIZE: u64 = meta.size_of(Record);
const RECORDS: Record[2] = .{{ .{{ small = 1, large = 2, last = 3 }}, .{{ small = 4, large = 5, last = 6 }} }};

const sine_bits := fn(angle: f32) -> u32 {{
    return convert.bits(math.sin(angle));
}};

const fused_bits := fn(left: f32, right: f32, addend: f32) -> u32 {{
    return convert.bits(math.fma(left, right, addend));
}};

const half_bits := fn(value: f32) -> u32 {{
    return convert.bits(value / 2.0);
}};

const SINE_BITS: u32 = sine_bits(0.5);
const FUSED_BITS: u32 = fused_bits(1.000244140625, 1.000244140625, -1.00048828125);
const SUBNORMAL_BITS: u32 = half_bits(1.17549435e-38);

const record_cells := fn(cells: u8[RECORD_SIZE]) -> u8[{cells}] {{
    return cells;
}};

const main := fn() {{
    let stride := meta.address(&RECORDS[1]) - meta.address(&RECORDS[0]);
    if stride == RECORD_SIZE {{
        io.println(\"layout agrees\");
    }}
    if sine_bits(0.5) == SINE_BITS {{
        io.println(\"sine agrees\");
    }}
    if FUSED_BITS == {FUSED_BITS:#x} and fused_bits(1.000244140625, 1.000244140625, -1.00048828125) == FUSED_BITS {{
        io.println(\"fused once\");
    }}
    if SUBNORMAL_BITS == {SUBNORMAL_BITS:#x} and half_bits(1.17549435e-38) == SUBNORMAL_BITS {{
        io.println(\"subnormal kept\");
    }}
}};
"
    )
    .into_bytes()
}

/// The record's size at compile time is its layout's, padding included, the run time stride; `math.fma` rounds once
/// and a subnormal survives at compile time with the exact bits R-042 fixes, whatever the host's float unit does; and
/// `math.sin` at compile time is `std/math`'s, the one the executable runs.
#[test]
fn r080_compile_time_layout_and_floats_agree_with_the_executable() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, &layout_source(24));
    assert_eq!((code, diagnostics.len()), (0, 0), "the record is 24 bytes at compile time: {diagnostics:?}");
    let (_, code, diagnostics) = check_run(&platform, &layout_source(11));
    assert_eq!((code, diagnostics.len()), (1, 1), "the record is not its fields' 11 bytes: {diagnostics:?}");
    assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(34), "the error is at the return");
    let (code, events) = real_run("run", "r080_layout", &layout_source(24));
    assert_eq!(code, 0, "nya run: {:?}", diagnostics_of(&events));
    assert_eq!(standard_output(&events), "layout agrees\nsine agrees\nfused once\nsubnormal kept\n");
}

fn long_source(cells: u64) -> Vec<u8> {
    format!(
        "scope main;

const meta := scope \"std/meta\";

const LONG_SIZE: u64 = meta.size_of(c_long);

const long_cells := fn(cells: u8[LONG_SIZE]) -> u8[{cells}] {{
    return cells;
}};

const main := fn() {{}};
"
    )
    .into_bytes()
}

/// `c_long` is 4 bytes on `x86_64-windows` and 8 on `x86_64-linux`, R-304, so a constant's size is the target's
/// whatever the host's.
#[test]
fn r080_compile_time_sizes_are_the_targets() {
    let windows = ["-target", "x86_64-windows"];
    let linux = ["-target", "x86_64-linux"];
    let cases = [
        ("windows_4", &windows, 4, (0, 0)),
        ("windows_8", &windows, 8, (1, 1)),
        ("linux_8", &linux, 8, (0, 0)),
        ("linux_4", &linux, 4, (1, 1)),
    ];
    for (name, target, cells, expected) in cases {
        let (code, events) = real_run_with("build", &format!("r080_long_{name}"), &long_source(cells), target);
        let diagnostics = diagnostics_of(&events);
        assert_eq!((code, diagnostics.len()), expected, "{name}: {diagnostics:?}");
        if expected.1 == 1 {
            assert_eq!(diagnostics[0]["spans"][0]["line"].as_u64(), Some(8), "{name}: the error is at the return");
        }
    }
}

const SPIN_SOURCE: &[u8] = b"scope main;

const spin := fn(start: u64) -> u64 {
    let mut state := start;
    loop {
        state = state ^ 1;
    }
};

const settle := fn(start: u64) -> u64 {
    return spin(start);
};

const SETTLED: u64 = settle(3);
";

#[test]
fn r080_step_budget_overrun_is_error_with_call_stack() {
    let platform = platform_with_std(Seed(0));
    let (_, code, diagnostics) = check_run(&platform, SPIN_SOURCE);
    assert_eq!((code, diagnostics.len()), (1, 1), "an endless constant passes its step budget: {diagnostics:?}");
    assert!(span_lines(&diagnostics[0]).contains(&14), "the error is at the top level call: {diagnostics:?}");
    let text = diagnostic_text(&diagnostics[0]);
    for name in ["settle", "spin"] {
        assert!(text.contains(name), "the call stack names `{name}`: {text}");
    }
}

/// The line of `BURNED` in `burn_source`.
const BURNED_LINE: u64 = 11;

/// A budget error stands at `BURNED`, the top level evaluation that ran out, and its call stack names `burn`.
fn budget_failure_check(diagnostic: &serde_json::Value, case: &str) {
    assert_eq!(primary_position(diagnostic).0, Some(BURNED_LINE), "{case}: the error is at `BURNED`: {diagnostic}");
    let text = diagnostic_text(diagnostic);
    assert!(text.contains("burn"), "{case}: the call stack names `burn`: {text}");
}

/// A constant of `calls` calls of `burn(rounds)` joined by `^`, each call after the first a memo hit.
fn burn_source(calls: usize, rounds: u64) -> Vec<u8> {
    let value = vec![format!("burn({rounds})"); calls].join(" ^ ");
    format!(
        "scope main;

const burn := fn(rounds: u64) -> u64 {{
    let mut state: u64 = 0;
    for round in 0..rounds {{
        state = state ^ round;
    }}
    return state;
}};

const BURNED: u64 = {value};
"
    )
    .into_bytes()
}

#[test]
fn r080_memo_hit_charges_the_steps_of_its_first_evaluation() {
    let platform = platform_with_std(Seed(0));
    let mut failing = None;
    for exponent in 0..=ROUNDS_EXPONENT_MAX {
        let rounds = 1u64 << exponent;
        let (_, code, diagnostics) = check_run(&platform, &burn_source(1, rounds));
        match (code, diagnostics.len()) {
            (0, 0) => {}
            (1, 1) => {
                budget_failure_check(&diagnostics[0], &format!("burn({rounds})"));
                failing = Some((rounds, diagnostics[0]["code"].clone()));
                break;
            }
            _ => panic!("burn({rounds}) neither checks nor passes the budget alone: {diagnostics:?}"),
        }
    }
    let Some((rounds_failing, budget_code)) = failing else {
        panic!("no burn of up to 2^{ROUNDS_EXPONENT_MAX} rounds passes the step budget");
    };
    assert!(rounds_failing > 1, "one round of burn passes the step budget");
    let rounds_passing = rounds_failing / 2;
    let (_, code, diagnostics) = check_run(&platform, &burn_source(3, rounds_passing));
    assert_eq!(
        (code, diagnostics.len()),
        (1, 1),
        "three calls of burn({rounds_passing}), each within the budget, pass it together: {diagnostics:?}"
    );
    assert_eq!(diagnostics[0]["code"], budget_code, "it is the budget's error");
    budget_failure_check(&diagnostics[0], &format!("three calls of burn({rounds_passing})"));
}

// ------------------------------------------------------------------------------------- tier-up to ORC, R-345

const PROJECT_DIRECTORY: &str = "target/frontend_tests/interpret/tier_up";
/// The span the interpreter opens where a function passes the tier-up threshold, once per tiered function, its
/// argument the ORC optimization level.
const TIER_UP_SPAN: &str = "interpret.tier_up";
/// `-O0`'s level, the argument of `TIER_UP_SPAN`.
const TIER_UP_LEVEL: u64 = 0;
/// The counter of calls entered in tiered-up code.
const NATIVE_CALLS_COUNTER: &str = "interpret.native_calls";

/// `sum_below(1000000)` takes a million back edges of its loop, each at least one interpreted step, R-345, so at least
/// 2 ms of work at the fastest rate COMPILER_SPEC measured, 497 M steps per second, twice the tier-up threshold of about
/// 1 ms. `WARM_SUM` reads `HOT_SUM`, so it is evaluated after it and its call of `sum_below`, ten steps, is the one call
/// entered in tiered-up code. The program prints only when both constants hold the sums the interpreter computes.
const TIER_UP_PROGRAM: &str = "scope main;

const io := scope \"std/io\";

const sum_below := fn(count: u64) -> u64 {
    let mut total: u64 = 0;
    let mut index: u64 = 0;
    while index < count limit none {
        total += index;
        index += 1;
    }
    return total;
};

const HOT_SUM := sum_below(1000000);
const WARM_SUM := sum_below(HOT_SUM - 499999499990);

const main := fn() {
    if HOT_SUM == 499999500000 and WARM_SUM == 45 {
        io.println(\"sums equal\");
    }
};
";

#[test]
fn r345_hot_compile_time_function_tiers_up_to_orc_and_gives_the_interpreters_result() {
    let files = RealFileSystem::new();
    let directory = Path::new(PROJECT_DIRECTORY);
    let entry = directory.join("main.nl");
    let trace_path = directory.join("out/trace.json");
    files.write(&entry, TIER_UP_PROGRAM.as_bytes()).expect("the program is written");
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    let entry_text = entry.to_string_lossy().into_owned();
    let trace_text = trace_path.to_string_lossy().into_owned();
    let arguments = ["run", entry_text.as_str(), "-format", "json", "-compiler_trace", trace_text.as_str()];
    let code = cli::run(&arguments.map(str::to_owned), &platform);
    let events: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .collect();
    assert_eq!(code, 0, "nya run exits with the program's code: {events:?}");
    let outputs: Vec<&str> =
        events.iter().filter(|event| event["event"] == "output").filter_map(|event| event["text"].as_str()).collect();
    assert_eq!(outputs, ["sums equal\n"], "the tiered and the interpreted sums are the interpreter's");
    let trace: serde_json::Value =
        serde_json::from_slice(&files.read(&trace_path).expect("the run wrote its trace")).expect("the trace is JSON");
    let trace_events = trace["traceEvents"].as_array().cloned().unwrap_or_default();
    let tier_ups: Vec<Option<u64>> = trace_events
        .iter()
        .filter(|event| event["ph"] == "B" && event["name"] == TIER_UP_SPAN)
        .map(|event| event["args"]["argument"].as_u64())
        .collect();
    assert_eq!(tier_ups, [Some(TIER_UP_LEVEL)], "sum_below tiers up once, during HOT_SUM, at ORC -O0");
    let native_calls = trace_events
        .iter()
        .filter(|event| event["ph"] == "C" && event["name"] == NATIVE_CALLS_COUNTER)
        .filter_map(|event| event["args"]["value"].as_u64())
        .next_back();
    assert_eq!(native_calls, Some(1), "WARM_SUM's call of sum_below runs the tiered-up code");
}
#[test]
fn r074_a_compile_time_function_derives_a_type_and_a_value_its_caller_binds_with_const() {
    let source = b"scope main;

const io := scope \"std/io\";

const pair_make := fn(T: type) -> type {
    return struct {
        first: T;
        second: T;
    };
};

const squares_sum := fn(count: u64) -> u64 {
    let mut total: u64 = 0;
    for index in 0..count {
        total += index * index;
    }
    return total;
};

const Pair := pair_make(u32);
const square_total := squares_sum(4);

const main := fn() {
    let pair := Pair.{ first = 2, second = 3 };
    io.println(f\"{pair.first + pair.second} {square_total}\");
};
";
    let outcome = run_source("r074_derive", source, &[]);
    assert_eq!((outcome.code, outcome.stdout.as_str()), (0, "5 14\n"), "{:?}", outcome.errors());
}

#[test]
fn r074_a_compile_time_function_derives_a_generic_instance_and_a_constructed_scope_its_caller_binds_with_const() {
    let source = b"scope main;

const .{ io, list, meta } := scope \"std\";

const bound: u64 = 4;

const numbers_of := fn(T: type) -> type {
    return list.DynamicArray(T);
};

const Numbers := numbers_of(u64);
const extra := meta.scope_make(.{ (\"bound\", 9) });

const main := fn() {
    let mut numbers := Numbers.create(context.allocator);
    _ = numbers.push(bound);
    _ = numbers.push(extra.bound);
    io.println(f\"{numbers.items.count} {numbers.items[0]} {numbers.items[1]} {bound}\");
};
";
    let outcome = run_source("r074_instance_and_scope", source, &[]);
    assert_eq!(
        (outcome.code, outcome.stdout.as_str()),
        (0, "2 4 9 4\n"),
        "the constructed scope's `bound` joins no scope someone wrote: {:?}",
        outcome.errors()
    );
}

#[test]
fn r074_a_declaration_inside_a_compile_time_function_never_joins_the_callers_scope() {
    let source = b"scope main;

const io := scope \"std/io\";

const wrapper_make := fn(T: type) -> type {
    const Inner := struct {
        value: T;
    };
    return Inner;
};

const Wrapped := wrapper_make(u32);

const main := fn() {
    let made: Wrapped = .{ value = 1 };
    let leaked: Inner = .{ value = 2 };
    io.println(f\"{made.value + leaked.value}\");
};
";
    let outcome = check_source(source);
    assert_eq!(
        (outcome.code, outcome.error_lines()),
        (1, vec![16]),
        "`Inner` is the function's own: {:?}",
        outcome.errors()
    );
}

#[test]
fn r078_compile_time_code_writing_output_is_an_error_at_the_constant() {
    let source = b"scope main;

const io := scope \"std/io\";

const greet := fn() -> u32 {
    io.println(\"compile time\");
    return 1;
};

const greeted := greet();

const main := fn() {
    io.println(f\"{greeted}\");
};
";
    let outcome = check_source(source);
    assert_eq!(
        (outcome.code, outcome.error_lines()),
        (1, vec![10]),
        "an effect at compile time: {:?}",
        outcome.errors()
    );
}

#[test]
fn r078_compile_time_code_reads_files_only_through_embed() {
    let source = b"scope main;

const .{ file, io, meta } := scope \"std\";

const settings := file.read_all(\"settings.txt\", meta.arena());

const main := fn() {
    io.println(\"started\");
};
";
    let platform = crate::check::platform_with_std(Seed(0));
    platform.files.write(Path::new("/project/settings.txt"), b"volume = 3").expect("the simulated file system writes");
    platform.files.write(Path::new(crate::SOURCE_PATH), source).expect("the simulated file system writes");
    let outcome = nya(&platform, &["check", crate::SOURCE_PATH]);
    assert_eq!(
        (outcome.code, outcome.error_lines()),
        (1, vec![5]),
        "a file read at compile time outside `file.embed`: {:?}",
        outcome.errors()
    );
}

#[test]
fn r079_compile_time_code_reading_the_clock_is_an_error_at_the_constant() {
    let source = b"scope main;

const io := scope \"std/io\";

const started := context.clock.now();

const main := fn() {
    io.println(f\"{started}\");
};
";
    let outcome = check_source(source);
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![5]), "a clock at compile time: {:?}", outcome.errors());
}

#[test]
fn r079_compile_time_code_drawing_entropy_is_an_error_at_the_constant() {
    let source = b"scope main;

const io := scope \"std/io\";

const key_draw := fn() -> u8 {
    let mut bytes: u8[8] = .{ 0, 0, 0, 0, 0, 0, 0, 0 };
    context.entropy.fill(bytes[..]);
    return bytes[0];
};

const key := key_draw();

const main := fn() {
    io.println(f\"{key}\");
};
";
    let outcome = check_source(source);
    assert_eq!((outcome.code, outcome.error_lines()), (1, vec![11]), "entropy at compile time: {:?}", outcome.errors());
}

/// The real environment with `SOURCE_DATE_EPOCH` set to the build's own value.
struct EpochEnvironment {
    real: RealEnvironment,
    epoch: &'static str,
}

impl Environment for EpochEnvironment {
    fn arguments(&self) -> io::Result<Vec<String>> {
        self.real.arguments()
    }

    fn variable(&self, name: &str) -> Option<String> {
        if name == "SOURCE_DATE_EPOCH" { Some(self.epoch.to_owned()) } else { self.real.variable(name) }
    }

    fn thread_count(&self) -> usize {
        self.real.thread_count()
    }

    fn current_directory(&self) -> io::Result<PathBuf> {
        self.real.current_directory()
    }

    fn executable_path(&self) -> io::Result<PathBuf> {
        self.real.executable_path()
    }

    fn temporary_directory(&self) -> PathBuf {
        self.real.temporary_directory()
    }
}

/// `nya build` of `main.nl` in `directory` under `SOURCE_DATE_EPOCH=epoch`, a clock already `elapsed_ns` in and
/// entropy drawn from `entropy`; returns the executable's bytes.
fn executable_built(directory: &Path, epoch: &'static str, elapsed_ns: u64, entropy: Seed) -> Vec<u8> {
    let clock = SimulatedClock::new();
    clock.advance(elapsed_ns);
    let platform = Platform {
        clock: Arc::new(clock),
        entropy: Arc::new(SimulatedEntropy::new(entropy)),
        environment: Arc::new(EpochEnvironment { real: RealEnvironment::new(), epoch }),
        ..crate::process::platform_limited()
    };
    let executable = directory.join("out/bin/main");
    if platform.files.exists(&executable) {
        platform.files.remove_file(&executable).expect("the last executable is removed");
    }
    let outcome = nya(&platform, &["build", word(&directory.join("main.nl"))]);
    assert_eq!(outcome.code, 0, "nya build under SOURCE_DATE_EPOCH={epoch}: {:?}", outcome.errors());
    platform.files.read(&executable).expect("the executable is written")
}

#[test]
fn r079_a_build_reading_build_metadata_reproduces_bit_for_bit_under_another_clock_and_entropy() {
    let source = b"scope main;

const .{ build, io } := scope \"std\";

const main := fn() {
    io.println(f\"{build.metadata:?}\");
};
";
    let directory = case_write(&Platform::real(), "r079_metadata", &[("main.nl", source)]);
    let first = executable_built(&directory, "1700000000", 0, Seed(1));
    let second = executable_built(&directory, "1700000000", 3_600_000_000_000, Seed(2));
    assert!(first == second, "one source and one SOURCE_DATE_EPOCH give one executable");
    let later = executable_built(&directory, "1800000000", 0, Seed(1));
    assert!(first != later, "build.metadata holds SOURCE_DATE_EPOCH, so another epoch gives another executable");
}
