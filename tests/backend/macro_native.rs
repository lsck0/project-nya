//! P5's gate for native macros, R-274, R-345: their code equals the interpreter's on generated macros, helper edits
//! and hot compile time functions; a project macro compiles to native code under `out/cache/macros/`, keyed by what it
//! reaches, by default and under a `build.nl` granting nothing, while a template compiles none, a prelude macro runs
//! the toolchain's shipped code and an ungranted vendored package's macro runs in the interpreter, giving the tree the
//! native code gives; a native macro that traps or never ends is a compile time error at its use, cold and warm alike;
//! a native fault the trap handler cannot classify and a native result that differs fall back to the interpreter's,
//! each reported as a compiler bug; and tiered-up code charges the interpreter's step count.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use fuzz::targets::{CompileTimeCheck, NativePlant, Tier, compile_time_check};
use harness::sim::{
    Faults, FileSystem, Platform, Random, RealFileSystem, Seed, SeededTest, SimulatedConsole, SimulatedEnvironment,
    Submodule, git_repository_write, seeded_run,
};
use serde_json::Value;

const STD_PATH: &str = "/toolchain/std";
const STD_SOURCE_DIRECTORY: &str = "std";
const PROJECT_PATH: &str = "/project";
const SOURCE_PATH: &str = "/project/main.nl";
const TRACE_PATH: &str = "/project/trace.json";
/// Where `macro_code(definition, target)` caches a macro's native code, COMPILER_SPEC, Native macros.
const MACRO_CACHE_PART: &str = "out/cache/macros/";
/// The query that compiles one macro definition to native code, COMPILER_SPEC, Queries.
const MACRO_CODE_QUERY: &str = "macro_code";
const INPUT_LENGTH_MAX: u64 = 256;

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, which `NYA_STD` names, and `source` at
/// `SOURCE_PATH`.
fn platform_with_source(source: &str) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_STD".to_owned(), STD_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..platform };
    let files = RealFileSystem::new();
    for path in files.read_dir(Path::new(STD_SOURCE_DIRECTORY)).expect("std/ lists") {
        let name = path.file_name().expect("a std file has a name");
        let bytes = files.read(&path).expect("a std file reads");
        platform.files.write(&Path::new(STD_PATH).join(name), &bytes).expect("the simulated file system writes");
    }
    platform.files.write(Path::new(SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    platform
}

/// `nya check <SOURCE_PATH> -format json` with `extra` after it: the exit code and the error diagnostics.
fn check_errors_with(platform: &Platform, extra: &[&str]) -> (u8, Vec<Value>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..platform.clone() };
    let mut arguments: Vec<String> = ["check", SOURCE_PATH, "-format", "json"].map(str::to_owned).to_vec();
    arguments.extend(extra.iter().map(|word| (*word).to_owned()));
    let code = cli::run(&arguments, &platform);
    let errors = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic" && event["severity"] == "error")
        .collect();
    (code, errors)
}

/// `nya check -format json` over the platform's `SOURCE_PATH`: the exit code and the error diagnostics.
fn check_errors(platform: &Platform) -> (u8, Vec<Value>) {
    check_errors_with(platform, &[])
}

/// Every file under `directory` on `files` with its bytes, sorted by path; a missing directory holds none.
fn files_under(files: &dyn FileSystem, directory: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut pending = vec![directory.to_path_buf()];
    while let Some(directory) = pending.pop() {
        for entry in files.read_dir(&directory).unwrap_or_default() {
            match files.read(&entry) {
                Ok(bytes) => found.push((entry, bytes)),
                Err(_) => pending.push(entry),
            }
        }
    }
    found.sort();
    found
}

/// The native macro code the project's `out/cache/macros/` holds: each cached file with its bytes.
fn macro_cache(platform: &Platform) -> Vec<(PathBuf, Vec<u8>)> {
    let entries = files_under(platform.files.as_ref(), Path::new(PROJECT_PATH));
    entries.into_iter().filter(|(path, _)| path.to_string_lossy().contains(MACRO_CACHE_PART)).collect()
}

/// How many times `nya check -compiler_trace` over the platform's `SOURCE_PATH` executed `query`: its trace's span
/// beginnings of that name, COMPILER_SPEC, Tracing. The check must pass.
fn query_executions(platform: &Platform, query: &str) -> usize {
    let (code, errors) = check_errors_with(platform, &["-compiler_trace", TRACE_PATH]);
    assert_eq!((code, errors.len()), (0, 0), "the program checks: {errors:?}");
    let trace = platform.files.read(Path::new(TRACE_PATH)).expect("the trace is written");
    let trace: Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let events = trace["traceEvents"].as_array().expect("the trace holds traceEvents");
    events.iter().filter(|event| event["name"] == query && event["ph"] == "B").count()
}

/// The 1-based line of the first `needle` in `source`.
fn line_of(source: &str, needle: &str) -> u64 {
    let start = source.find(needle).unwrap_or_else(|| panic!("`{needle}` stands in the source"));
    source[..start].matches('\n').count() as u64 + 1
}

/// The error's message and its notes' texts.
struct ErrorTexts {
    message: String,
    notes: Vec<String>,
}

/// Checks `source` twice on one platform, cold and then with the macro's native code cached, and asserts one error
/// each time, at the line of `use_site`, the two equal; that the cold check compiled the macro to native code under
/// `out/cache/macros/`; and that the warm check called that code, compiling nothing new.
fn one_error_cold_and_warm(source: &str, use_site: &str, case: &str) -> ErrorTexts {
    let platform = platform_with_source(source);
    let (cold_code, cold) = check_errors(&platform);
    let compiled = macro_cache(&platform);
    let (warm_code, warm) = check_errors(&platform);
    assert_eq!((cold_code, cold.len()), (1, 1), "{case} is one error cold: {cold:?}");
    assert_eq!(cold, warm, "{case} gives the same error from the cached native code");
    assert_eq!(warm_code, 1, "{case} fails warm too");
    assert!(!compiled.is_empty(), "{case}: the cold check compiled the project's macro to native code");
    assert_eq!(macro_cache(&platform), compiled, "{case}: the warm check reused the cached native code");
    assert_eq!(cold[0]["spans"][0]["line"].as_u64(), Some(line_of(source, use_site)), "{case}: at the use");
    let notes = cold[0]["notes"].as_array().into_iter().flatten().filter_map(|note| note["text"].as_str());
    ErrorTexts {
        message: cold[0]["message"].as_str().unwrap_or_default().to_owned(),
        notes: notes.map(str::to_owned).collect(),
    }
}

#[test]
fn r274_native_macros_equal_the_interpreter_over_generated_macros() {
    let test = SeededTest::new(
        "backend",
        "macro_native::r274_native_macros_equal_the_interpreter_over_generated_macros",
        1_000,
    );
    seeded_run(&test, |seed| {
        let mut random = Random::from_seed(seed);
        let length = random.below(INPUT_LENGTH_MAX + 1);
        let bytes: Vec<u8> = (0..length).map(|_| random.next_u64().to_le_bytes()[0]).collect();
        std::panic::catch_unwind(|| fuzz::targets::macro_native(&bytes)).map_err(|_| format!("input {bytes:?}"))
    });
}

#[test]
fn r345_trapping_native_macro_is_compile_error_with_call_stack() {
    let source = r#"scope main;

const meta := scope "std/meta";

const lookup := fn(index: u64) -> u32 {
    let values: u32[3] = .{ 1, 2, 3 };
    return values[index];
};

const picked := fn($index: u64) -> meta.Code {
    let value := lookup(index);
    return quote {
        $value
    };
};

const fifth := fn() -> u32 {
    return picked(5);
};
"#;
    let texts = one_error_cold_and_warm(source, "picked(5)", "an out of bounds index in a native macro");
    let stack = &texts.notes;
    assert!(stack.iter().any(|note| note.contains("lookup")), "a note's call stack names `lookup`: {stack:?}");
}

#[test]
fn r345_endless_native_macro_stops_with_a_budget_error() {
    let source = r#"scope main;

const meta := scope "std/meta";

const spin := fn() -> meta.Code {
    let mut turns: u64 = 0;
    while turns < 1 limit none {
        turns = turns * 1;
    }
    return quote {
        0
    };
};

const spun := fn() -> u64 {
    return spin();
};
"#;
    let texts = one_error_cold_and_warm(source, "spin();", "an endless loop in a native macro");
    let message = texts.message.to_lowercase();
    assert!(message.contains("step") && message.contains("budget"), "the error is the step budget's: {message}");
    let stack = &texts.notes;
    assert!(stack.iter().any(|note| note.contains("spin")), "a note's call stack names `spin`: {stack:?}");
}

/// A macro reaching `factor`, an unrelated function, and one use, R-345's key test.
const KEYED: &str = r#"scope main;

const meta := scope "std/meta";

const factor := fn() -> u64 {
    return 3;
};

const unrelated := fn() -> u64 {
    return 1;
};

const scaled := fn($value: u64) -> meta.Code {
    let times := factor();
    return quote {
        $value * $times
    };
};

const six := fn() -> u64 {
    return scaled(2);
};
"#;

#[test]
fn r345_macro_code_is_keyed_by_everything_it_reaches() {
    let platform = platform_with_source(KEYED);
    let (code, errors) = check_errors(&platform);
    assert_eq!((code, errors.len()), (0, 0), "the keyed program checks: {errors:?}");
    let first = macro_cache(&platform);
    assert!(!first.is_empty(), "the project's macro is compiled to native code");
    let unrelated_edit = KEYED.replacen("return 1;", "return 2;", 1);
    platform.files.write(Path::new(SOURCE_PATH), unrelated_edit.as_bytes()).expect("the simulated file system writes");
    let (code, errors) = check_errors(&platform);
    assert_eq!((code, errors.len()), (0, 0), "the unrelated edit checks: {errors:?}");
    assert_eq!(macro_cache(&platform), first, "an edit the macro does not reach keeps its native code's key");
    let helper_edit = unrelated_edit.replacen("return 3;", "return 4;", 1);
    platform.files.write(Path::new(SOURCE_PATH), helper_edit.as_bytes()).expect("the simulated file system writes");
    let (code, errors) = check_errors(&platform);
    assert_eq!((code, errors.len()), (0, 0), "the helper edit checks: {errors:?}");
    let keyed_anew = macro_cache(&platform).into_iter().filter(|entry| !first.contains(entry)).count();
    assert_eq!(keyed_anew, 1, "an edit of a helper the macro reaches compiles it once under a new key");
}

/// A template, a macro whose body is one `quote`, and its use.
const TEMPLATE_DECLARATIONS: &str = r#"
const doubled := fn($value: meta.Code) -> meta.Code {
    return quote {
        $value + $value
    };
};

const four := fn() -> u64 {
    return doubled(2);
};
"#;

#[test]
fn r274_template_compiles_no_macro_code() {
    let template = format!("scope main;\n\nconst meta := scope \"std/meta\";\n{TEMPLATE_DECLARATIONS}");
    let platform = platform_with_source(&template);
    assert_eq!(query_executions(&platform, MACRO_CODE_QUERY), 0, "a template's use copies its tree, running no code");
    assert_eq!(macro_cache(&platform), Vec::new(), "a template is never compiled to native code");
    let platform = platform_with_source(&format!("{KEYED}{TEMPLATE_DECLARATIONS}"));
    assert_eq!(query_executions(&platform, MACRO_CODE_QUERY), 1, "only the macro that runs code is compiled");
}

const PRELUDE_USES: &str = r#"scope main;

const io := scope "std/io";

const main := fn() {
    let count: u32 = 3;
    io.print_line(f"{count} items");
};
"#;

#[test]
fn r274_prelude_macros_ship_compiled() {
    let platform = platform_with_source(PRELUDE_USES);
    let message = "`io.print_line` and `f\"...\"` run the toolchain's compiled code, compiling no macro of the project";
    assert_eq!(query_executions(&platform, MACRO_CODE_QUERY), 0, "{message}");
    assert_eq!(macro_cache(&platform), Vec::new(), "no prelude macro is compiled into the project's `out/`");
    let checked = compile_time_check(&platform, Path::new(SOURCE_PATH), Tier::Native, NativePlant::None);
    assert_eq!(checked.exit_code, 0, "the program checks");
    let names: Vec<&str> = checked.evaluations.iter().map(|evaluation| evaluation.name.as_str()).collect();
    assert!(names.contains(&"io.print_line"), "the `io.print_line` use is one evaluation: {names:?}");
    for evaluation in &checked.evaluations {
        let name = &evaluation.name;
        assert!(evaluation.shipped, "`{name}` calls the native code shipped beside `std/`: {evaluation:?}");
        assert_eq!(evaluation.interpreted_steps, 0, "`{name}` charges no interpreter step: {evaluation:?}");
        assert!(evaluation.native_steps > 0, "`{name}`'s steps are the shipped code's: {evaluation:?}");
    }
}

/// The root `build.nl`, granting no package native macros.
const BUILD: &str = r#"scope build;

const .{ build } := scope "std";

const main := fn(builder: *mut build.Builder) {
    build.add_executable(builder, .{ name = "main", root = "main.nl" });
};
"#;
const BUILD_PATH: &str = "/project/build.nl";
const ENGINE_REPOSITORY: &str = "vendor/github.com/someone/engine";
const ENGINE_URL: &str = "https://github.com/someone/engine";
const ENGINE_COMMIT: [u8; 20] = [0x5a; 20];
const ENGINE_PATH: &str = "/project/vendor/github.com/someone/engine/macros.nl";
const OWN_ENGINE_PATH: &str = "/project/src/engine/macros.nl";
/// `KEYED`'s macro, as the vendored package and as the project's own file.
const ENGINE: &str = r#"scope macros;

const meta := scope "std/meta";

const factor := fn() -> u64 {
    return 3;
};

pub const scaled := fn($value: u64) -> meta.Code {
    let times := factor();
    return quote {
        $value * $times
    };
};
"#;
/// The use, importing `IMPORT`.
const ENGINE_USE: &str = r#"scope main;

const engine := scope "IMPORT";

const six := fn() -> u64 {
    return engine.scaled(2);
};
"#;
const VENDORED_IMPORT: &str = "github.com/someone/engine/macros";
const OWN_IMPORT: &str = "src/engine/macros";

/// Every string of the value of `value`, in order.
fn strings_in(value: &Value, found: &mut Vec<String>) {
    match value {
        Value::String(text) => found.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| strings_in(item, found)),
        Value::Object(fields) => fields.values().for_each(|field| strings_in(field, found)),
        _ => {}
    }
}

/// `nya query expand -at <SOURCE_PATH>:<line>:<column> -format json` at the first `use_site` of `source`, which must
/// answer: its events before the summary.
fn expansion_events(platform: &Platform, source: &str, use_site: &str) -> Vec<Value> {
    let start = source.find(use_site).unwrap_or_else(|| panic!("`{use_site}` stands in the source"));
    let column = start - source[..start].rfind('\n').map_or(0, |newline| newline + 1) + 1;
    let location = format!("{SOURCE_PATH}:{}:{column}", line_of(source, use_site));
    let console = Arc::new(SimulatedConsole::new());
    let captured = Platform { console: console.clone(), ..platform.clone() };
    let arguments = ["query", "expand", "-at", &location, "-format", "json"].map(str::to_owned);
    assert_eq!(cli::run(&arguments, &captured), 0, "the query answers at `{use_site}`");
    String::from_utf8_lossy(&console.output())
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("every line is one JSON event"))
        .filter(|event| event["event"] != "summary")
        .collect()
}

/// A platform whose `/project` is a git repository holding `build.nl` and `main.nl` importing `import`, with the engine
/// recorded as its submodule at `ENGINE_REPOSITORY`, and the same engine file as the project's own at
/// `OWN_ENGINE_PATH`.
fn engine_platform(import: &str) -> (Platform, String) {
    let source = ENGINE_USE.replace("IMPORT", import);
    let platform = platform_with_source(&source);
    for (path, text) in [(BUILD_PATH, BUILD), (ENGINE_PATH, ENGINE), (OWN_ENGINE_PATH, ENGINE)] {
        platform.files.write(Path::new(path), text.as_bytes()).expect("the simulated file system writes");
    }
    let engine =
        Submodule { path: PathBuf::from(ENGINE_REPOSITORY), url: ENGINE_URL.to_owned(), commit: ENGINE_COMMIT };
    git_repository_write(platform.files.as_ref(), Path::new(PROJECT_PATH), &[engine])
        .expect("the project is a git repository with the engine as its submodule");
    (platform, source)
}

#[test]
fn r274_ungranted_vendored_macro_runs_interpreted_and_gives_the_native_tree() {
    let (vendored, vendored_source) = engine_platform(VENDORED_IMPORT);
    let message = "a vendored package's macro the root `build.nl` grants nothing runs in the interpreter";
    assert_eq!(query_executions(&vendored, MACRO_CODE_QUERY), 0, "{message}");
    assert_eq!(macro_cache(&vendored), Vec::new(), "{message}, compiling no native code");
    let checked = compile_time_check(&vendored, Path::new(SOURCE_PATH), Tier::Native, NativePlant::None);
    let scaled: Vec<_> = checked.evaluations.iter().filter(|evaluation| evaluation.name == "engine.scaled").collect();
    assert_eq!(scaled.len(), 1, "one evaluation of `engine.scaled`: {:?}", checked.evaluations);
    assert_eq!(scaled[0].native_steps, 0, "{message}, charging no native step: {:?}", scaled[0]);
    let (own, own_source) = engine_platform(OWN_IMPORT);
    let message = "the project's own macro is native by default, under a `build.nl` granting nothing";
    assert_eq!(query_executions(&own, MACRO_CODE_QUERY), 1, "{message}");
    assert!(!macro_cache(&own).is_empty(), "{message}, its code under `out/cache/macros/`");
    let interpreted = expansion_events(&vendored, &vendored_source, "engine.scaled(2)");
    let native = expansion_events(&own, &own_source, "engine.scaled(2)");
    let texts = |events: &[Value], macro_path: &str| {
        let mut strings = Vec::new();
        events.iter().for_each(|event| strings_in(event, &mut strings));
        strings.into_iter().map(|text| text.replace(macro_path, "<engine>")).collect::<Vec<_>>()
    };
    assert_eq!(
        texts(&interpreted, ENGINE_PATH),
        texts(&native, OWN_ENGINE_PATH),
        "the interpreted vendored macro and the native one expand the one use to the same tree, spans and all"
    );
}

/// The crash reports the platform's `out/crash/compiler/` holds.
fn compiler_crash_reports(platform: &Platform) -> Vec<(PathBuf, Vec<u8>)> {
    files_under(platform.files.as_ref(), &Path::new(PROJECT_PATH).join("out/crash/compiler"))
}

/// The one evaluation of `scaled` in `checked`.
fn scaled_evaluation(checked: &CompileTimeCheck) -> fuzz::targets::Evaluation {
    let scaled: Vec<_> = checked.evaluations.iter().filter(|evaluation| evaluation.name == "scaled").cloned().collect();
    assert_eq!(scaled.len(), 1, "one evaluation of `scaled`: {:?}", checked.evaluations);
    scaled.into_iter().next().expect("one evaluation")
}

/// `KEYED` checked with `plant` in its native macro call, next to the interpreter's evaluation of the same use: the
/// platform checked natively and both evaluations of `scaled`.
fn planted(plant: NativePlant) -> (Platform, fuzz::targets::Evaluation, fuzz::targets::Evaluation) {
    let reference = platform_with_source(KEYED);
    let interpreted = compile_time_check(&reference, Path::new(SOURCE_PATH), Tier::Interpreted, NativePlant::None);
    assert_eq!(interpreted.exit_code, 0, "the keyed program checks in the interpreter");
    assert_eq!(compiler_crash_reports(&reference), Vec::new(), "the interpreter alone reports no compiler bug");
    let platform = platform_with_source(KEYED);
    let checked = compile_time_check(&platform, Path::new(SOURCE_PATH), Tier::Native, plant);
    let message =
        "the reported compiler bug is an internal error, exit 4, R-337, though the interpreter's result stands";
    assert_eq!(checked.exit_code, 4, "{message}: {checked:?}");
    (platform, scaled_evaluation(&checked), scaled_evaluation(&interpreted))
}

#[test]
fn r345_unclassified_native_fault_reruns_in_the_interpreter_as_a_compiler_bug() {
    let (platform, native, interpreted) = planted(NativePlant::UnclassifiedFault);
    assert_eq!(native.reruns, 1, "the faulted call reruns once in the interpreter: {native:?}");
    assert_eq!(native.result, interpreted.result, "the rerun's tree is the interpreter's");
    assert_eq!(native.result, "2 * 3", "`scaled(2)` expands to `2 * 3`");
    assert_eq!(compiler_crash_reports(&platform).len(), 1, "the native fault is one compiler bug report");
}

#[test]
fn r345_differing_native_result_takes_the_interpreter_s_and_evicts_the_entry() {
    let (platform, native, interpreted) = planted(NativePlant::ResultDiffers);
    assert_eq!(native.result, interpreted.result, "the interpreter's tree is used: {native:?}");
    assert_eq!(native.evictions, 1, "the native entry is evicted: {native:?}");
    assert_eq!(compiler_crash_reports(&platform).len(), 1, "the difference is one compiler bug report");
}

/// A compile time function hot enough to tier up, a million passes of its loop, evaluated once by `TOTAL`.
const HOT: &str = r#"scope main;

const sum_below := fn(count: u64) -> u64 {
    let mut total: u64 = 0;
    for index in 0..count {
        total = total + index;
    }
    return total;
};

const TOTAL: u64 = sum_below(1_000_000);
"#;

#[test]
fn r345_tiered_up_code_charges_the_interpreter_s_step_count() {
    let total = |tier: Tier| {
        let platform = platform_with_source(HOT);
        let checked = compile_time_check(&platform, Path::new(SOURCE_PATH), tier, NativePlant::None);
        assert_eq!(checked.exit_code, 0, "the hot program checks as {tier:?}");
        let found: Vec<_> = checked.evaluations.into_iter().filter(|evaluation| evaluation.name == "TOTAL").collect();
        assert_eq!(found.len(), 1, "one evaluation of `TOTAL` as {tier:?}");
        found.into_iter().next().expect("one evaluation")
    };
    let interpreted = total(Tier::Interpreted);
    let tiered = total(Tier::Native);
    assert_eq!(interpreted.native_steps, 0, "the interpreter alone charges no native step: {interpreted:?}");
    assert!(tiered.native_steps > 0, "`sum_below` passes the threshold and tiers up: {tiered:?}");
    assert_eq!(
        tiered.interpreted_steps + tiered.native_steps,
        interpreted.interpreted_steps,
        "the steps before, during and after the tier-up sum to the interpreter's count"
    );
    assert_eq!((tiered.result.as_str(), interpreted.result.as_str()), ("499999500000", "499999500000"), "one value");
}
