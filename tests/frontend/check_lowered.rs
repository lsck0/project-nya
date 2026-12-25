//! The lowering of a checked program on several threads, R-015: which form of a later phase ends it, how many functions
//! it lowers and which frames it finds too large are the program's own, whatever the count of threads.

use std::path::Path;
use std::sync::Arc;

use frontend::diagnostic::Code;
use frontend::layout::DEFER_ROWS_MAX;
use harness::jobs::ThreadExecutor;
use harness::sim::{Platform, Seed, SimulatedConsole};

use crate::check::{codes_and_lines, platform_with_std};
use crate::database::declared;
use crate::outline::program_load;

const THREADS: [usize; 4] = [1, 2, 8, 32];
/// More functions than one worker claims at once, so that several workers lower at every count of threads past one.
const FUNCTIONS: usize = 200;

/// What a lowering says: the functions it lowered and those whose frame is too large, by name and in order, or the
/// phase of the form that ended it.
type Said = Result<(u64, Vec<String>), &'static str>;

fn lowering_of(source: &str, threads: usize) -> Said {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(crate::SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let mut loaded = program_load(&platform);
    loaded.database.code_hasher_install(backend::lower::function_hash);
    for &file in loaded.database.files() {
        let (diagnostics, _) = loaded.file_check(file);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }
    let executor = ThreadExecutor::new(threads);
    let lowered = harness::crash::not_supported_catch(|| loaded.database.functions_lower(&executor));
    let lowered = lowered.map_err(|form| form.0)?;
    let mut framed = Vec::new();
    for &file in loaded.database.files() {
        for diagnostic in loaded.database.file_code_diagnostics(file, &lowered) {
            assert_eq!(diagnostic.code, Code::FrameTooLarge);
            framed.push(diagnostic.message.clone());
        }
    }
    assert_eq!(lowered.has_code_errors(), !framed.is_empty());
    Ok((lowered.count, framed))
}

/// `FUNCTIONS` functions, the one at each index of `placed` with the function beside it.
fn program(placed: &[(usize, &str)]) -> String {
    let mut text = "scope main;\n\nconst meta := scope \"std/meta\";\n\n".to_owned();
    for index in 0..FUNCTIONS {
        let function = placed.iter().find(|&&(place, _)| place == index).map_or(PLAIN, |&(_, function)| function);
        text.push_str(&format!("const step_{index} := {function};\n"));
    }
    text.push_str("const main := fn() {};\n");
    text
}

const PLAIN: &str = "fn(value: u64) {\n    let mut held := value;\n}";
const FRAME_TOO_LARGE: &str = "fn(value: u64[300000000]) {\n    let mut held := value;\n}";
const WAITS_FOR_P7: &str = "fn() {\n    meta.trap(.assert, \"no\");\n}";

#[test]
fn a_lowering_says_the_same_at_every_count_of_threads() {
    let programs = [
        program(&[]),
        program(&[(150, FRAME_TOO_LARGE), (7, FRAME_TOO_LARGE), (90, FRAME_TOO_LARGE)]),
        program(&[(3, FRAME_TOO_LARGE), (180, WAITS_FOR_P7)]),
    ];
    let expected = programs.each_ref().map(|source| lowering_of(source, 1));
    let (_, framed) = expected[1].as_ref().expect("the frames alone end no lowering");
    let names: Vec<&str> = framed.iter().filter_map(|message| message.split('`').nth(1)).collect();
    assert_eq!(names, ["step_7", "step_90", "step_150"]);
    assert_eq!(expected[2], Err("P7"));
    for (source, expected) in programs.iter().zip(&expected) {
        for threads in THREADS {
            assert_eq!(&lowering_of(source, threads), expected, "{threads} threads");
        }
    }
}

/// A function whose each level defers a block that holds the level below and has two exits, `depth` levels deep: each
/// exit lowers its deferred block again, so the rows double with each level.
fn nested_defers(depth: u32) -> String {
    let mut level = "k += 1;".to_owned();
    for _ in 0..depth {
        level = format!("defer {{\nlet r := block:b {{\n{level}\nif k == 7 {{ break b 1; }}\n2\n}};\n}}");
    }
    format!("scope main;\n\nconst main := fn() {{\n    let mut k: s32 = 0;\n    {level}\n}};\n")
}

/// The codes and messages of what the lowering of `source` reports.
fn lowering_codes(source: &str) -> Vec<(Code, String)> {
    let platform = platform_with_std(Seed(0));
    platform.files.write(Path::new(crate::SOURCE_PATH), source.as_bytes()).expect("the simulated file system writes");
    let mut loaded = program_load(&platform);
    loaded.database.code_hasher_install(backend::lower::function_hash);
    for &file in loaded.database.files() {
        let (diagnostics, _) = loaded.file_check(file);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }
    let lowered = loaded.database.functions_lower(&ThreadExecutor::new(1));
    let mut found = Vec::new();
    for &file in loaded.database.files() {
        for diagnostic in loaded.database.file_code_diagnostics(file, &lowered) {
            found.push((diagnostic.code, diagnostic.message.clone()));
        }
    }
    found
}

/// R-056, R-330: the expansions of deferred blocks lower to at most `DEFER_ROWS_MAX` rows in a function, and one past
/// it is one error at the function, in the time the bound gives, not 2^depth.
#[test]
fn nested_defers_past_the_bound_are_one_error_and_lower_in_bounded_time() {
    let found = lowering_codes(&nested_defers(40));
    let codes: Vec<Code> = found.iter().map(|(code, _)| *code).collect();
    assert_eq!(codes, [Code::DeferExpansionsTooMany], "{found:?}");
    assert!(found[0].1.starts_with("`main` "), "{found:?}");
}

/// A loop at each level whose body defers the level below and has three exits: `break`, `continue` and its end.
#[test]
fn nested_defers_in_loops_with_three_exits_are_one_error_too() {
    let mut level = "x += 1;".to_owned();
    for _ in 0..16 {
        level =
            format!("loop {{\ndefer {{\n{level}\n}}\nif x == 1 {{ break; }}\nif x == 100 {{ continue; }}\nx += 1;\n}}");
    }
    let source = format!("scope main;\n\nconst main := fn() {{\n    let mut x: s32 = 0;\n    {level}\n}};\n");
    let found = lowering_codes(&source);
    let codes: Vec<Code> = found.iter().map(|(code, _)| *code).collect();
    assert_eq!(codes, [Code::DeferExpansionsTooMany], "{found:?}");
}

#[test]
fn nested_defers_within_the_bound_are_no_error() {
    assert_eq!(lowering_codes(&nested_defers(8)), []);
}

/// R-056: what the bound holds. Twenty levels of two exits give 2^20 expansions unbounded, a few million rows that lower
/// in seconds, so a lost bound fails this count and does not hang the suite: the rows stop within one expansion of
/// `DEFER_ROWS_MAX`, and the code the front end reads says so.
#[test]
fn the_rows_of_nested_defers_stop_at_the_bound() {
    let platform = platform_with_std(Seed(0));
    platform
        .files
        .write(Path::new(crate::SOURCE_PATH), nested_defers(20).as_bytes())
        .expect("the simulated file system writes");
    let mut loaded = program_load(&platform);
    loaded.database.code_hasher_install(backend::lower::function_hash);
    for &file in loaded.database.files() {
        let (diagnostics, _) = loaded.file_check(file);
        assert!(diagnostics.is_empty(), "{diagnostics:?}");
    }
    let main = declared(&loaded.database, "main");
    let input = loaded.database.function_input(main).expect("main lowers");
    let function = backend::lower::function_lower(&input, &mut backend::lower::SymbolTable::default());
    let rows = function.instructions.len() as u64;
    assert!(rows > DEFER_ROWS_MAX, "the bound was reached: {rows} rows");
    assert!(rows < 2 * DEFER_ROWS_MAX, "the lowering stopped within one expansion of the bound: {rows} rows");
    assert!(backend::lower::function_hash(&input).defers_too_many);
}

/// R-056, R-330: `nya check` and `nya run` give a program past the bound exit code 1 and one `N0051` at the function,
/// as they do for a frame past its bound, never a hang or a crash.
#[test]
fn a_function_past_the_defer_bound_is_one_error_from_check_and_from_run() {
    let source = nested_defers(40);
    for command in ["check", "run"] {
        let platform = platform_with_std(Seed(0));
        let console = Arc::new(SimulatedConsole::new());
        let platform = Platform { console: console.clone(), ..platform };
        platform
            .files
            .write(Path::new(crate::SOURCE_PATH), source.as_bytes())
            .expect("the simulated file system writes");
        let line = [command, crate::SOURCE_PATH, "-format", "json"].map(str::to_owned);
        let code = cli::run(&line, &platform);
        let diagnostics: Vec<serde_json::Value> = String::from_utf8_lossy(&console.output())
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|event| event["event"] == "diagnostic")
            .collect();
        assert_eq!(code, 1, "nya {command}: {diagnostics:?}");
        assert_eq!(codes_and_lines(&diagnostics), [("N0051".to_owned(), 3)], "nya {command}");
    }
}
