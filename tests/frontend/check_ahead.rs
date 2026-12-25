//! A check on several threads, R-015: it says what one thread says, whatever the program holds, and its bodies, its
//! files' reports and its lowerings do run at once.

use std::collections::BTreeMap;
use std::path::Path;

use harness::sim::{Platform, Seed};
use nya_native::meter::{MeterRun, Owner};
use serde_json::Value;

use crate::check::platform_with_std;
use crate::refusals::{Ended, nya_run};

const THREADS: &[&str] = &["2", "8", "32"];
const SEEDS: &[&str] = &["1", "2", "3", "4", "5", "6"];

/// A file beside others: functions that call each other and `shared`'s templates, constants that read each other, and
/// what `extra` adds.
fn file_text(name: &str, imports: &str, extra: &str) -> String {
    let mut text = format!("scope {name};\n\n{imports}\n{extra}\n");
    text.push_str("const LEVEL_0: u64 = 1;\nconst step_0 := fn(value: u64) -> u64 {\n    return value;\n};\n");
    for index in 1..24 {
        let before = index - 1;
        text.push_str(&format!(
            "const LEVEL_{index}: u64 = LEVEL_{before} + step_{before}({index});\n\
             const step_{index} := fn(value: u64) -> u64 {{\n    let held := shared.held(value);\n    \
             return shared.held(held) + LEVEL_{index} + step_{before}(value);\n}};\n"
        ));
    }
    text
}

const SHARED: &str = "scope shared;\n\npub const held := fn(value: $T) -> T {\n    return inner(value);\n};\n\n\
    const inner := fn(value: $T) -> T {\n    return value;\n};\n";
const IMPORT_SHARED: &str = "const shared := scope \"shared\";\n";

/// A program of five files, `extras` in the first ones.
fn program(extras: &[&str]) -> Vec<(String, String)> {
    let names = ["alpha", "beta", "gamma"];
    let extra = |index: usize| extras.get(index).copied().unwrap_or_default();
    let mut imports = IMPORT_SHARED.to_owned();
    let mut files = vec![("shared.nl".to_owned(), SHARED.to_owned())];
    for (index, name) in names.iter().enumerate() {
        imports.push_str(&format!("const {name} := scope \"{name}\";\n"));
        files.push((format!("{name}.nl"), file_text(name, IMPORT_SHARED, extra(index + 1))));
    }
    let main = file_text("main", &imports, extra(0));
    files.push((
        "main.nl".to_owned(),
        format!("{main}\nconst main := fn() {{\n    let last := step_23(LEVEL_23);\n}};\n"),
    ));
    files
}

const WRONG: &str = "const wrong := fn() -> u32 {\n    return true;\n};\n";
const CIRCLE: &str = "const FIRST: u64 = SECOND + 1;\nconst SECOND: u64 = FIRST;\nconst reads := fn() -> u64 {\n    return SECOND;\n};\n";
const FAILS: &str = "const zero := fn() -> u64 {\n    return 0;\n};\nconst DIVIDED: u64 = 1 / zero();\nconst READS: u64 = DIVIDED + 1;\n";
const ENDLESS: &str = "const grow := fn(value: $T) {\n    grow(&value);\n};\nconst grows := fn() {\n    let one: u64 = 1;\n    grow(one);\n};\n";
const WAITS_FOR_P3: &str = "const letters := fn() {\n    let letter := 'a';\n};\n";
const WAITS_FOR_P6: &str = "const Point := struct {\n    x: u32;\n};\nconst equals := fn(a: Point, b: Point) -> b8 {\n    return a == b;\n};\n";
const WRONG_INSTANCE: &str = "const other := fn(value: $T) -> u32 {\n    return value;\n};\nconst others := fn() {\n    let one: b8 = true;\n    let given := other(one);\n};\n";
const BROKEN: &str = "const broken := fn( {\n";

const PROGRAMS: &[&[&str]] = &[
    &[],
    &[WRONG, "", WRONG],
    &["", CIRCLE, FAILS, CIRCLE],
    &[FAILS, "", WRONG_INSTANCE],
    &["", WAITS_FOR_P6, WAITS_FOR_P3],
    &[WAITS_FOR_P3, WRONG, WAITS_FOR_P6],
    &["", "", ENDLESS],
    &["", ENDLESS, WRONG],
    &["", "", BROKEN, WRONG],
];

fn said(ended: &Ended) -> (u8, &str, &str) {
    (ended.code, ended.output.as_str(), ended.error.as_str())
}

/// The program's files written for a run on real threads; the path of its root.
fn program_write(case: &str, files: &[(String, String)]) -> String {
    let files: Vec<(&str, &[u8])> = files.iter().map(|(name, text)| (name.as_str(), text.as_bytes())).collect();
    crate::word(&crate::case_write(&Platform::real(), case, &files).join("main.nl")).to_owned()
}

#[test]
fn a_check_on_several_threads_says_what_one_thread_says() {
    for (index, extras) in PROGRAMS.iter().enumerate() {
        let main = program_write(&format!("threads_{index}"), &program(extras));
        for flags in [&["-format", "short"][..], &["-compiler_dump", "check", "-format", "short"]] {
            let run = |threads: &str| {
                nya_run(&Platform::real(), &[&["check", &main, "-compiler_threads", threads], flags].concat())
            };
            let expected = run("1");
            for threads in THREADS {
                assert_eq!(said(&run(threads)), said(&expected), "{threads} threads: {extras:?}");
            }
        }
    }
}

/// The simulated executor asks ahead too, in the order that its seed draws, and never gives the one-thread order.
#[test]
fn a_check_under_every_seed_says_what_one_thread_says() {
    for (index, extras) in PROGRAMS.iter().enumerate() {
        let files = program(extras);
        let main = program_write(&format!("seeds_{index}"), &files);
        let expected = nya_run(&Platform::real(), &["check", &main, "-compiler_threads", "1", "-format", "short"]);
        let directory = main.trim_end_matches("main.nl");
        let platform = platform_with_std(Seed(0));
        for (name, text) in &files {
            platform.files.write(&Path::new("/project").join(name), text.as_bytes()).expect("the file writes");
        }
        let lines = |text: &str| -> Vec<String> {
            let is_said = |line: &&str| line.contains("error[") || line.contains("not supported");
            // The two platforms hold the project in different directories.
            text.lines().filter(is_said).map(|line| line[line.find("/project/").unwrap_or(0)..].to_owned()).collect()
        };
        for seed in SEEDS {
            let ended = nya_run(&platform, &["check", crate::SOURCE_PATH, "-compiler_seed", seed, "-format", "short"]);
            assert_eq!(ended.code, expected.code, "seed {seed}: {extras:?}: {}", ended.error);
            assert_eq!(
                lines(&ended.output),
                lines(&expected.output.replace(directory, "/project/")),
                "seed {seed}: {extras:?}"
            );
            assert_eq!(lines(&ended.error), lines(&expected.error), "seed {seed}: {extras:?}");
        }
    }
}

/// A panic on another thread, in one of many bodies or in the lowering, ends the run as it ends that of one thread.
#[test]
fn a_panic_on_several_threads_ends_the_run_as_on_one() {
    let main = program_write("threads_panic", &program(&["", WRONG]));
    let clean = program_write("threads_panic_clean", &program(&[]));
    for (main, probe) in [
        (&main, "body_check"),
        (&main, "live_body"),
        (&main, "scope_diagnostics"),
        (&main, "constant_value"),
        (&main, "file_constants_failed"),
        (&clean, "function_code"),
        (&clean, "lower"),
    ] {
        let run = |threads: &str| {
            let line = ["check", main, "-compiler_threads", threads, "-format", "short", "-compiler_fault", probe];
            let ended = nya_run(&Platform::real(), &line);
            // The report's path and the replay line name the run.
            let message = ended.error.lines().next().unwrap_or_default().to_owned();
            (ended.code, ended.output, message)
        };
        let expected = run("1");
        assert_eq!(expected.0, 4, "{probe}: {expected:?}");
        for threads in THREADS {
            assert_eq!(run(threads), expected, "{probe} on {threads} threads");
        }
    }
}

fn time_of(event: &Value) -> f64 {
    event["ts"].as_f64().unwrap_or_default()
}

/// How often two threads were inside a span of `name` at the same time, by the trace of a run.
fn overlaps(events: &[Value], name: &str) -> usize {
    let mut open: BTreeMap<u64, u32> = BTreeMap::new();
    let mut found = 0;
    for event in events.iter().filter(|event| event["name"] == name) {
        let thread = event["tid"].as_u64().expect("an event names its thread");
        match event["ph"].as_str() {
            Some("B") => {
                *open.entry(thread).or_default() += 1;
                found += usize::from(open.len() > 1);
            }
            Some("E") => {
                let depth = open.get_mut(&thread).expect("a span ends after it began");
                *depth -= 1;
                if *depth == 0 {
                    open.remove(&thread);
                }
            }
            _ => {}
        }
    }
    found
}

/// A loaded machine may run one worker after the other, so a run without an overlap is tried again.
#[test]
fn bodies_reports_and_lowerings_run_on_several_threads_at_once() {
    const TRIES: usize = 20;
    let main = program_write("threads_overlap", &program(&[]));
    let trace = Path::new(&main).with_file_name("trace.json");
    let line = ["check", &main, "-compiler_threads", "8", "-compiler_trace", crate::word(&trace)];
    let mut missing = vec!["body_check", "file_constants_failed", "function_code"];
    for _ in 0..TRIES {
        let ended = nya_run(&Platform::real(), &line);
        assert_eq!(ended.code, 0, "{}{}", ended.output, ended.error);
        let text = Platform::real().files.read(&trace).expect("the trace is written");
        let trace: Value = serde_json::from_slice(&text).expect("the trace is JSON");
        let mut events = trace["traceEvents"].as_array().or(trace.as_array()).expect("a list of events").clone();
        events.sort_by(|left, right| time_of(left).total_cmp(&time_of(right)));
        missing.retain(|name| overlaps(&events, name) == 0);
        if missing.is_empty() {
            return;
        }
    }
    panic!("no two threads were inside {missing:?} at once in {TRIES} runs");
}

/// No call reaches the generic function, so only the report of its file folds its chain, which waits for a mistake of
/// `std/`: that is said in whichever order the program is asked.
#[test]
fn a_mistake_of_std_that_only_the_chain_of_an_unreached_function_reads_is_said_in_every_order() {
    let platform = platform_with_std(Seed(0));
    let path = Path::new(crate::check::STD_PATH).join("io.nl");
    let mut text = String::from_utf8(platform.files.read(&path).expect("std/io reads")).expect("std/io is UTF-8");
    text.push_str(
        "\npub const Held := struct {\n    word: u64;\n};\n\npub const Held.(_ in _) := fn(value: u64, held: Held) -> b8 \
         {\n    return value == held.word;\n};\n",
    );
    platform.files.write(&path, text.as_bytes()).expect("the file writes");
    let main = "scope main;\n\nconst io := scope \"std/io\";\n\nconst unreached := fn(held: $T) {\n    \
                let given := 1 + 2 in held;\n};\nconst main := fn() {};\n";
    platform.files.write(Path::new(crate::SOURCE_PATH), main.as_bytes()).expect("the file writes");
    let run =
        |flags: &[&str]| nya_run(&platform, &[&["check", crate::SOURCE_PATH, "-format", "short"], flags].concat());
    let expected = run(&["-compiler_threads", "1"]);
    assert_eq!(expected.output.matches("error[N0024]").count(), 1, "{}{}", expected.output, expected.error);
    for seed in SEEDS {
        assert_eq!(said(&run(&["-compiler_seed", seed])), said(&expected), "seed {seed}");
    }
}

/// `fill` holds two arrays of 100 MB at once.
const LARGE: &str = "scope large;\n\nconst meta := scope \"std/meta\";\n\npub const fill := fn(seed: u64) -> u64 {\n    \
    let mut held := meta.default(u8[100000000]);\n    let mut copied := held;\n    held[seed] = 2;\n    \
    return u64.(held[seed]);\n};\n";

/// A program of files that each hold what `text` gives for its number.
fn large_program<Text>(file_count: usize, text: Text) -> Vec<(String, String)>
where
    Text: Fn(usize) -> String,
{
    const IMPORT_LARGE: &str = "const large := scope \"large\";\n";
    let mut files = vec![("large.nl".to_owned(), LARGE.to_owned())];
    let mut main = format!("scope main;\n\n{IMPORT_LARGE}");
    for index in 0..file_count {
        main.push_str(&format!("const part_{index} := scope \"part_{index}\";\n"));
        files.push((format!("part_{index}.nl"), format!("scope part_{index};\n\n{IMPORT_LARGE}{}", text(index))));
    }
    main.push_str("\nconst main := fn() {};\n");
    files.push(("main.nl".to_owned(), main));
    files
}

/// Checks a program at each count of threads: it says what one thread says, and its evaluations hold at most half as
/// many bytes more at once.
fn large_evaluations_check<Text>(case: &str, text: Text, code: u8)
where
    Text: Fn(usize) -> String,
{
    let main = program_write(case, &large_program(6, text));
    let run = |threads: &str| {
        let metered = MeterRun::begin();
        let ended = nya_run(&Platform::real(), &["check", &main, "-compiler_threads", threads, "-format", "short"]);
        (ended, metered.bytes_held_peak(Owner::Constants))
    };
    let (expected, bytes) = run("1");
    assert_eq!(expected.code, code, "{}{}", expected.output, expected.error);
    assert!(bytes > 200_000_000, "one thread holds an evaluation's arrays, not {bytes} bytes: {}", expected.output);
    for threads in THREADS {
        let (ended, bytes_here) = run(threads);
        assert_eq!(said(&ended), said(&expected), "{threads} threads");
        assert!(bytes_here < bytes + bytes / 2, "{bytes_here} bytes on {threads} threads, {bytes} on one");
    }
}

/// The constants of one level are evaluated ahead, those of the next read them.
#[test]
fn one_large_constant_is_evaluated_at_a_time() {
    let text = |index: usize| {
        format!("const HELD: u64 = large.fill({index});\nconst READS: u64 = HELD + large.fill({index});\n")
    };
    large_evaluations_check("threads_large", text, 0);
}

/// No constant of a circle is evaluated ahead, so the files' reports evaluate them.
#[test]
fn one_large_constant_of_a_circle_is_evaluated_at_a_time() {
    let text = |_: usize| {
        "const FIRST: u64 = large.fill(1) + second();\nconst second := fn() -> u64 {\n    return SECOND;\n};\nconst SECOND: u64 = FIRST;\n".to_owned()
    };
    large_evaluations_check("threads_large_circle", text, 1);
}

/// A count in a signature is evaluated as the bodies are checked ahead.
#[test]
fn one_large_count_is_evaluated_at_a_time() {
    let text = |_: usize| {
        "const COUNT: u64 = large.fill(1);\nconst takes := fn(values: u8[COUNT]) -> u8 {\n    return values[0];\n};\n"
            .to_owned()
    };
    large_evaluations_check("threads_large_count", text, 0);
}
