//! One seed, one event sequence; one program, one executable at any thread count. P0's and P1a's determinism gates,
//! and R-014's cold and warm builds, stage and memory budgets and full check of the 1M-line corpus, each `nya` its own
//! process, since a cold build starts with no state.

#[path = "process.rs"]
#[allow(dead_code, reason = "this target starts its processes itself, not through `cli::run`")]
mod process;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fuzz::checkout::std_write;
use harness::jobs::{Executor, Job, SimulatedExecutor, Spawner, ThreadExecutor};
use harness::sim::{
    Faults, FileSystem, Platform, ProcessCommand, ProcessOutput, Random, RealFileSystem, Seed, SeededTest,
    SimulatedConsole, SimulatedEnvironment, files_remove, seeded_run, wall_time_clause_runs,
};
use harness::trace::chrome_counter_total;

const HELLO_PATH: &str = "examples/hello/main.nl";
const HELLO_EXECUTABLE_PATH: &str = "examples/hello/out/bin/main";
const HELLO_OUTPUT: &str = "hello, world\n";
const ZERO_SOURCE_PATH: &str = "target/determinism/zero_byte/main.nl";
const TRACE_SOURCE_PATH: &str = "/project/main.nl";
const TRACE_SOURCE: &[u8] = b"//! The trace determinism case.\nscope trace_case;\n";
const TRACE_OUTPUT_PATH: &str = "/project/out/trace.json";
const TRACE_TIME_FIELDS: &[&str] = &["ts", "dur"];
const JOB_GRAPH_NODE_COUNT: usize = 64;
const JOB_GRAPH_DEPENDENCY_COUNT_MAX: u64 = 3;
const JOB_GRAPH_SEED: Seed = Seed(0x6a6f_6273);
const STD_PATH: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LIBRARY_PATH: &str = "/toolchain";
const CYCLE_SOURCE_PATH: &str = "/project/main.nl";
/// Three structs holding each other by value in a ring, the one real cycle of R-198, each in its own file so the
/// schedule decides which layout query meets it first.
const CYCLE_FILES: &[(&str, &[u8])] = &[
    (
        "/project/main.nl",
        b"scope main;\n\nconst beta := scope \"beta\";\n\npub const Alpha := struct {\n    next: beta.Beta;\n};\n",
    ),
    (
        "/project/beta.nl",
        b"scope beta;\n\nconst gamma := scope \"gamma\";\n\npub const Beta := struct {\n    next: gamma.Gamma;\n};\n",
    ),
    (
        "/project/gamma.nl",
        b"scope gamma;\n\nconst main := scope \"main\";\n\npub const Gamma := struct {\n    next: main.Alpha;\n};\n",
    ),
];
/// The ring's steps from the one with the smallest stable key, R-198: a declaration's key is its scope and name,
/// COMPILER_SPEC, Interned ids and arenas, so `beta.Beta` leads `gamma.Gamma` and `main.Alpha`, though `main.nl` is
/// the file checked and loaded first, and the ring runs on from it.
const CYCLE_STEPS: &[&str] = &["Beta", "Gamma", "Alpha"];
/// The cycle diagnostic rendered `-format human` without colour, checked in; `NYA_BLESS=1 cargo test --test
/// determinism r198` rewrites it from schedule seed 0, as `tests/diagnostics.rs` blesses its goldens.
const CYCLE_GOLDEN_PATH: &str = "tests/determinism/cycle.expected";

fn arguments(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| (*word).to_owned()).collect()
}

/// The thread counts every P0 build runs at: 1, 2 and the host's.
fn thread_counts(platform: &Platform) -> Vec<usize> {
    let mut counts = vec![1, 2, platform.environment.thread_count()];
    counts.dedup();
    counts
}

/// The real platform with its console captured.
fn platform_real_captured() -> (Platform, Arc<SimulatedConsole>) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = Platform { console: console.clone(), ..Platform::real() };
    (platform, console)
}

#[test]
fn r106_hello_build_byte_identical_across_thread_counts() {
    let (platform, _console) = platform_real_captured();
    let mut executables: Vec<(usize, Vec<u8>)> = Vec::new();
    for threads in thread_counts(&platform) {
        let threads_text = threads.to_string();
        let executable_path = Path::new(HELLO_EXECUTABLE_PATH);
        if platform.files.exists(executable_path) {
            platform.files.remove_file(executable_path).expect("the last executable is removed");
        }
        let code = cli::run(&arguments(&["build", HELLO_PATH, "-compiler_threads", &threads_text]), &platform);
        assert_eq!(code, 0, "nya build at {threads} threads");
        let executable = platform.files.read(Path::new(HELLO_EXECUTABLE_PATH)).expect("the executable is written");
        assert!(!executable.is_empty());
        executables.push((threads, executable));
    }
    let (first_threads, first) = &executables[0];
    for (threads, executable) in &executables[1..] {
        assert!(executable == first, "the executable at {threads} threads differs from the one at {first_threads}");
    }
}

#[test]
fn r106_hello_run_prints_hello_at_each_thread_count() {
    let (platform, _) = platform_real_captured();
    for threads in thread_counts(&platform) {
        let (platform, console) = platform_real_captured();
        let threads_text = threads.to_string();
        let code = cli::run(
            &arguments(&["run", HELLO_PATH, "-compiler_threads", &threads_text, "-format", "json"]),
            &platform,
        );
        assert_eq!(code, 0, "nya run at {threads} threads");
        let events: Vec<serde_json::Value> = String::from_utf8(console.output())
            .expect("json lines are UTF-8")
            .lines()
            .map(|line| serde_json::from_str(line).expect("every line is one JSON event"))
            .collect();
        let outputs: Vec<&serde_json::Value> = events.iter().filter(|event| event["event"] == "output").collect();
        assert!(outputs.iter().all(|output| output["stream"] == "stdout"), "at {threads} threads: {outputs:?}");
        // One event for each read of the program's pipe, which may fall between the writes of one line.
        let texts = outputs.iter().map(|output| output["text"].as_str().expect("an output event has its text"));
        assert_eq!(texts.collect::<String>(), HELLO_OUTPUT, "at {threads} threads");
        let summary = events.last().expect("a summary closes the output");
        assert_eq!(summary["event"], "summary");
        assert_eq!(summary["exit_code"], 0);
    }
}

/// `nya check` over the simulated platform of `seed` with the trace on, the trace's events without their times.
fn trace_events_without_time(seed: Seed) -> Result<(u8, Vec<serde_json::Value>), String> {
    let platform = Platform::simulated(seed, Faults::STANDARD);
    platform.files.write(Path::new(TRACE_SOURCE_PATH), TRACE_SOURCE).map_err(|error| error.to_string())?;
    let code = cli::run(&arguments(&["check", TRACE_SOURCE_PATH, "-compiler_trace", TRACE_OUTPUT_PATH]), &platform);
    let trace = platform.files.read(Path::new(TRACE_OUTPUT_PATH)).map_err(|error| format!("no trace: {error}"))?;
    let trace: serde_json::Value = serde_json::from_slice(&trace).map_err(|error| error.to_string())?;
    let mut events = trace["traceEvents"].as_array().ok_or("the trace has no traceEvents array")?.clone();
    for event in &mut events {
        let fields = event.as_object_mut().ok_or("a trace event is no object")?;
        for field in TRACE_TIME_FIELDS {
            fields.remove(*field);
        }
    }
    Ok((code, events))
}

fn trace_case(seed: Seed) -> Result<(), String> {
    let (code, first) = trace_events_without_time(seed)?;
    let (_, second) = trace_events_without_time(seed)?;
    if first.is_empty() {
        return Err("the trace holds no event".to_owned());
    }
    if code == 0 && !first.iter().any(|event| event["name"] == "lex") {
        return Err("a checked file left no lex span".to_owned());
    }
    if first != second {
        return Err("two runs of one seed gave different event sequences".to_owned());
    }
    Ok(())
}

#[test]
fn r378_trace_sequence_equal_for_one_seed() {
    let test = SeededTest { target: "determinism", name: "r378_trace_sequence_equal_for_one_seed", seeds_full: 1 };
    seeded_run(&test, trace_case);
}

#[test]
fn r378_trace_sequence_equal_for_1000_seeds() {
    let test = SeededTest { target: "determinism", name: "r378_trace_sequence_equal_for_1000_seeds", seeds_full: 1000 };
    seeded_run(&test, trace_case);
}

/// A random DAG over `JOB_GRAPH_NODE_COUNT` nodes, each depending on up to three earlier ones.
fn job_graph_dependencies() -> Vec<Vec<usize>> {
    let mut random = Random::from_seed(JOB_GRAPH_SEED);
    (0..JOB_GRAPH_NODE_COUNT)
        .map(|node| {
            if node == 0 {
                return Vec::new();
            }
            let count = random.below(JOB_GRAPH_DEPENDENCY_COUNT_MAX + 1);
            let mut dependencies: Vec<usize> =
                (0..count).map(|_| usize::try_from(random.below(node as u64)).expect("a node index fits")).collect();
            dependencies.sort_unstable();
            dependencies.dedup();
            dependencies
        })
        .collect()
}

struct JobGraph {
    dependencies: Vec<Vec<usize>>,
    dependants: Vec<Vec<usize>>,
    state: Mutex<JobGraphState>,
}

struct JobGraphState {
    dependencies_left: Vec<usize>,
    values: Vec<Option<u64>>,
    completion_order: Vec<usize>,
}

/// A node's value mixes its index with its dependencies' values, so a wrong order or a lost job changes the result.
fn job_graph_node_run(graph: &Arc<JobGraph>, node: usize, spawner: &Spawner) {
    let ready = {
        let mut state = graph.state.lock().expect("no job panics holding the state");
        let mut value = (node as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        for dependency in &graph.dependencies[node] {
            let dependency_value = state.values[*dependency].expect("a dependency finished before its dependant ran");
            value = value.rotate_left(7) ^ dependency_value;
        }
        state.values[node] = Some(value);
        state.completion_order.push(node);
        let mut ready = Vec::new();
        for dependant in &graph.dependants[node] {
            state.dependencies_left[*dependant] -= 1;
            if state.dependencies_left[*dependant] == 0 {
                ready.push(*dependant);
            }
        }
        ready
    };
    for dependant in ready {
        let graph = graph.clone();
        spawner.spawn(Box::new(move |spawner: &Spawner| job_graph_node_run(&graph, dependant, spawner)));
    }
}

/// Runs the graph on `executor` and returns every node's value and the order nodes finished in.
fn job_graph_run(executor: &dyn Executor) -> (Vec<u64>, Vec<usize>) {
    let dependencies = job_graph_dependencies();
    let mut dependants = vec![Vec::new(); JOB_GRAPH_NODE_COUNT];
    for (node, node_dependencies) in dependencies.iter().enumerate() {
        for dependency in node_dependencies {
            dependants[*dependency].push(node);
        }
    }
    let dependencies_left = dependencies.iter().map(Vec::len).collect();
    let graph = Arc::new(JobGraph {
        dependencies,
        dependants,
        state: Mutex::new(JobGraphState {
            dependencies_left,
            values: vec![None; JOB_GRAPH_NODE_COUNT],
            completion_order: Vec::new(),
        }),
    });
    let roots: Vec<usize> = (0..JOB_GRAPH_NODE_COUNT).filter(|node| graph.dependencies[*node].is_empty()).collect();
    let root_graph = graph.clone();
    let root: Job = Box::new(move |spawner: &Spawner| {
        for node in roots {
            let graph = root_graph.clone();
            spawner.spawn(Box::new(move |spawner: &Spawner| job_graph_node_run(&graph, node, spawner)));
        }
    });
    executor.run(root);
    let state = graph.state.lock().expect("no job panicked holding the state");
    let values = state.values.iter().map(|value| value.expect("every node ran")).collect();
    (values, state.completion_order.clone())
}

#[test]
fn r378_job_graph_one_result_under_100_schedules() {
    let reference = job_graph_run(&ThreadExecutor::new(1)).0;
    let mut orders = Vec::new();
    let test =
        SeededTest { target: "determinism", name: "r378_job_graph_one_result_under_100_schedules", seeds_full: 100 };
    seeded_run(&test, |seed| {
        let (values, order) = job_graph_run(&SimulatedExecutor::new(seed));
        let (values_again, order_again) = job_graph_run(&SimulatedExecutor::new(seed));
        if values != reference {
            return Err("the simulated schedule gave another result than one thread".to_owned());
        }
        if values_again != values || order_again != order {
            return Err("one schedule seed ran two ways".to_owned());
        }
        orders.push(order);
        Ok(())
    });
    let seeds_ran = orders.len();
    orders.sort();
    orders.dedup();
    assert!(seeds_ran < 2 || orders.len() > 1, "every schedule seed ran the jobs in one order");
    let threaded = job_graph_run(&ThreadExecutor::new(4)).0;
    assert_eq!(threaded, reference, "four threads gave another result than one");
}

#[test]
fn r106_literal_has_a_zero_byte_after_its_count() {
    let (platform, console) = platform_real_captured();
    let source = b"scope main;\n\n@c_import const strlen: fn(bytes: *u8) -> u64;\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n\nconst main := fn() {\n    let written := write(1, \"zero\\n\", strlen(\"zero\\n\"));\n};\n";
    platform.files.write(Path::new(ZERO_SOURCE_PATH), source).expect("the program writes");
    let code = cli::run(&arguments(&["run", ZERO_SOURCE_PATH, "-format", "json"]), &platform);
    assert_eq!(code, 0);
    let output = String::from_utf8(console.output()).expect("json lines are UTF-8");
    let texts: Vec<serde_json::Value> = output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output")
        .map(|event| event["text"].clone())
        .collect();
    assert_eq!(texts, vec![serde_json::Value::from("zero\n")], "strlen stops at the zero byte after the count");
}

// ------------------------------------------------------------------------------------------------------ P1a's gate

const BUDGETS_PATH: &str = "benches/budgets.toml";
/// The functions of each generated module, one LLVM module's worth, COMPILER_SPEC, Code generation.
const PARALLEL_FUNCTION_COUNT: usize = 100;
const PARALLEL_OUTPUT: &str = "parallel\n";
/// The worker count the parallel build runs at, whatever the host's count.
const PARALLEL_THREADS: &str = "4";
/// Comment lines ending each generated module, so parsing one takes longer than waking a worker.
const PARALLEL_COMMENT_COUNT: usize = 4000;
/// The builds a stage has to show two spans at once in: a busy host may run one build's jobs one after another, and a
/// compiler that never runs two at once shows none in any.
const PARALLEL_BUILD_COUNT_MAX: usize = 16;

/// Writes a project of `module_count` files under `target/p1a_gate/<name>`, each a chain of `PARALLEL_FUNCTION_COUNT`
/// functions, and a `main.nl` importing them all, which prints `PARALLEL_OUTPUT` when every chain sums right; returns
/// the root file's and the executable's paths.
fn parallel_project_write(platform: &Platform, name: &str, module_count: usize) -> (String, String) {
    let directory = format!("target/p1a_gate/{name}");
    let chain_sum: usize = (0..PARALLEL_FUNCTION_COUNT).sum();
    let mut main =
        String::from("scope main;\n\n@c_import const write: fn(descriptor: s32, bytes: *u8, count: u64) -> s64;\n");
    for module in 0..module_count {
        let mut text = format!("scope module_{module:02};\n");
        for step in 0..PARALLEL_FUNCTION_COUNT {
            let operand = if step == 0 { "value".to_owned() } else { format!("step_{:02}(value)", step - 1) };
            text.push_str(&format!(
                "\npub const step_{step:02} := fn(value: u32) -> u32 {{\n    return {operand} + {step};\n}};\n"
            ));
        }
        text.push_str(&"// A line the parser reads and no later stage sees.\n".repeat(PARALLEL_COMMENT_COUNT));
        let path = format!("{directory}/module_{module:02}.nl");
        platform.files.write(Path::new(&path), text.as_bytes()).expect("the module writes");
        main.push_str(&format!("const module_{module:02} := scope \"module_{module:02}\";\n"));
    }
    main.push_str("\nconst main := fn() {\n    let mut total: u32 = 0;\n");
    let last = PARALLEL_FUNCTION_COUNT - 1;
    for module in 0..module_count {
        main.push_str(&format!("    total = total + module_{module:02}.step_{last:02}(0);\n"));
    }
    main.push_str(&format!(
        "    switch total == {} {{\n        case true: {{\n            let written := write(1, \"parallel\\n\", 9);\n        }};\n        case false: {{\n            let written := write(1, \"wrong\\n\", 6);\n        }};\n    }}\n}};\n",
        chain_sum * module_count
    ));
    let source_path = format!("{directory}/main.nl");
    platform.files.write(Path::new(&source_path), main.as_bytes()).expect("the root file writes");
    let executable_path = format!("{directory}/out/bin/main");
    if platform.files.exists(Path::new(&executable_path)) {
        platform.files.remove_file(Path::new(&executable_path)).expect("the last executable is removed");
    }
    (source_path, executable_path)
}

/// The probes `benches/budgets.toml` names for the stage row `stage`, R-378.
fn stage_probes(stage: &str) -> Vec<String> {
    let platform = Platform::real();
    let text = platform.files.read(Path::new(BUDGETS_PATH)).expect("benches/budgets.toml reads");
    let budgets: toml::Table = toml::from_str(&String::from_utf8(text).expect("UTF-8")).expect("budgets.toml parses");
    let probes = budgets["stage"].get(stage).and_then(|row| row.get("probes")).and_then(toml::Value::as_array);
    let probes = probes.unwrap_or_else(|| panic!("budgets.toml has a [stage.{stage}] row naming its probes"));
    probes.iter().map(|probe| probe.as_str().expect("a probe is a name").to_owned()).collect()
}

/// One closed span of a Chrome trace: its thread and its begin and end in microseconds.
struct SpanInterval {
    thread: u64,
    begin: f64,
    end: f64,
}

/// Every closed span of each name in the Chrome trace, matching each thread's `B` and `E` events as a stack.
fn trace_spans(trace: &serde_json::Value) -> Vec<(String, SpanInterval)> {
    let mut open: Vec<(u64, String, f64)> = Vec::new();
    let mut spans = Vec::new();
    for event in trace["traceEvents"].as_array().expect("traceEvents") {
        let thread = event["tid"].as_u64().expect("an event names its thread");
        let time = event["ts"].as_f64().expect("an event has its time");
        match event["ph"].as_str() {
            Some("B") => open.push((thread, event["name"].as_str().expect("a name").to_owned(), time)),
            Some("E") => {
                let index = open.iter().rposition(|(open_thread, _, _)| *open_thread == thread).expect("a begin");
                let (_, name, begin) = open.remove(index);
                spans.push((name, SpanInterval { thread, begin, end: time }));
            }
            _ => {}
        }
    }
    spans
}

/// Whether two spans of one of `probes` ran at once on two threads.
fn spans_overlap_on_two_threads(spans: &[(String, SpanInterval)], probes: &[String]) -> bool {
    let named: Vec<&SpanInterval> =
        spans.iter().filter(|(name, _)| probes.contains(name)).map(|(_, interval)| interval).collect();
    named.iter().enumerate().any(|(index, first)| {
        named[index + 1..]
            .iter()
            .any(|second| first.thread != second.thread && first.begin < second.end && second.begin < first.end)
    })
}

fn executable_output(platform: &Platform, path: &str) -> (Option<i32>, Vec<u8>) {
    let output = platform
        .processes
        .run(&process::core_limited(&ProcessCommand {
            program: PathBuf::from(path),
            arguments: Vec::new(),
            directory: None,
            environment: Vec::new(),
        }))
        .expect("the executable starts");
    (output.code, output.stdout)
}

#[test]
fn r015_files_parse_and_functions_generate_code_in_parallel() {
    let (platform, _) = platform_real_captured();
    let mut unseen: Vec<(&str, Vec<String>)> =
        ["parse", "codegen"].into_iter().map(|stage| (stage, stage_probes(stage))).collect();
    for build in 0..PARALLEL_BUILD_COUNT_MAX {
        // A directory of its own, emptied first, so no build reads what another cached.
        let name = format!("r015_parallel_{build}");
        files_remove(platform.files.as_ref(), Path::new(&format!("target/p1a_gate/{name}"))).expect("it empties");
        let (source_path, executable_path) = parallel_project_write(&platform, &name, 32);
        let trace_path = format!("target/p1a_gate/{name}/out/trace.json");
        let line = ["build", &source_path, "-compiler_threads", PARALLEL_THREADS, "-compiler_trace", &trace_path];
        assert_eq!(cli::run(&arguments(&line), &platform), 0, "nya build of 32 files");
        assert_eq!(executable_output(&platform, &executable_path), (Some(0), PARALLEL_OUTPUT.as_bytes().to_vec()));
        let trace: serde_json::Value =
            serde_json::from_slice(&platform.files.read(Path::new(&trace_path)).expect("the trace is written"))
                .expect("the trace is JSON");
        let spans = trace_spans(&trace);
        unseen.retain(|(_, probes)| !spans_overlap_on_two_threads(&spans, probes));
        if unseen.is_empty() {
            return;
        }
    }
    panic!("no build ran two spans of a stage's probes at once on two threads: {unseen:?}");
}

#[test]
fn r015_parallel_build_byte_identical_across_threads_and_schedules() {
    let (platform, _) = platform_real_captured();
    let (source_path, executable_path) = parallel_project_write(&platform, "r015_identical", 16);
    let build = |extra: &[&str]| -> Result<Vec<u8>, String> {
        let (platform, _) = platform_real_captured();
        let mut line = vec!["build", source_path.as_str()];
        line.extend_from_slice(extra);
        let code = cli::run(&arguments(&line), &platform);
        if code != 0 {
            return Err(format!("nya {} exited {code}", line.join(" ")));
        }
        let executable = platform.files.read(Path::new(&executable_path)).map_err(|error| error.to_string())?;
        platform.files.remove_file(Path::new(&executable_path)).map_err(|error| error.to_string())?;
        Ok(executable)
    };
    let reference = build(&["-compiler_threads", "1"]).expect("the build at one thread");
    for threads in thread_counts(&platform) {
        let threads_text = threads.to_string();
        let executable = build(&["-compiler_threads", &threads_text]).expect("the build");
        assert!(executable == reference, "the executable at {threads} threads differs from the one at 1");
    }
    let test = SeededTest {
        target: "determinism",
        name: "r015_parallel_build_byte_identical_across_threads_and_schedules",
        seeds_full: 10,
    };
    seeded_run(&test, |seed| {
        let seed_text = seed.0.to_string();
        let executable = build(&["-compiler_seed", &seed_text])?;
        if executable != reference {
            return Err("the executable under this schedule seed differs from the one at one thread".to_owned());
        }
        Ok(())
    });
}

const PARALLEL_SOURCE_PATH: &str = "target/determinism/parallel_check/main.nl";
const PARALLEL_TRACE_PATH: &str = "target/determinism/parallel_check/trace.json";
const BODY_CHECK_FUNCTION_COUNT: usize = 1024;
const PARALLEL_WORKERS: usize = 4;
/// The line, counted from 1, of the program's one error: a `String` returned as a `u32`.
const PARALLEL_ERROR_LINE: u64 = 12;

/// `BODY_CHECK_FUNCTION_COUNT` functions calling the two overloads of `step`, and `label`'s one error.
fn parallel_source() -> String {
    let mut source = String::from(
        "scope main;\n\nconst step := fn(value: u32) -> u32 {\n    return value + 1;\n};\n\n\
         const step := fn(value: u32, by: u32) -> u32 {\n    return value + by;\n};\n\n\
         const label := fn() -> u32 {\n    return \"label\";\n};\n",
    );
    for index in 0..BODY_CHECK_FUNCTION_COUNT {
        source.push_str(&format!(
            "\nconst count_{index} := fn(value: u32) -> u32 {{\n    return step(step(value), {index});\n}};\n"
        ));
    }
    source
}

/// `nya check -format json` over the parallel program at `threads` workers: its exit code, its diagnostic events, and
/// the thread of every `body_check` span the trace holds.
fn parallel_check(threads: usize) -> (u8, Vec<serde_json::Value>, Vec<u64>) {
    let (platform, console) = platform_real_captured();
    let threads_text = threads.to_string();
    let arguments = arguments(&[
        "check",
        PARALLEL_SOURCE_PATH,
        "-format",
        "json",
        "-compiler_threads",
        &threads_text,
        "-compiler_trace",
        PARALLEL_TRACE_PATH,
    ]);
    let code = cli::run(&arguments, &platform);
    let diagnostics = String::from_utf8_lossy(&console.output())
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect();
    let trace = platform.files.read(Path::new(PARALLEL_TRACE_PATH)).expect("the check writes its trace");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let threads = trace["traceEvents"]
        .as_array()
        .expect("the trace has a traceEvents array")
        .iter()
        .filter(|event| event["ph"] == "B" && event["name"] == "body_check")
        .map(|event| event["tid"].as_u64().expect("a trace event names its thread"))
        .collect();
    (code, diagnostics, threads)
}

#[test]
fn r015_body_checks_run_in_parallel_with_one_output_at_each_thread_count() {
    let (platform, _) = platform_real_captured();
    platform.files.write(Path::new(PARALLEL_SOURCE_PATH), parallel_source().as_bytes()).expect("the program writes");
    let (code, reference, one_thread) = parallel_check(1);
    assert_eq!(code, 1, "the check fails on `label`'s one error");
    assert_eq!(reference.len(), 1, "one diagnostic: {reference:?}");
    let spans = reference[0]["spans"].as_array().expect("a diagnostic lists its spans");
    let primary = spans.iter().find(|span| span["primary"] == true).expect("a diagnostic has a primary span");
    assert_eq!(primary["line"].as_u64(), Some(PARALLEL_ERROR_LINE), "the error is at `label`");
    assert_eq!(
        one_thread.len(),
        BODY_CHECK_FUNCTION_COUNT + 3,
        "every body checks once: both `step`s, `label`, each count"
    );
    let one_thread_ids: BTreeSet<u64> = one_thread.iter().copied().collect();
    assert_eq!(one_thread_ids.len(), 1, "one worker checks every body on one thread");
    let mut counts = vec![2, PARALLEL_WORKERS, platform.environment.thread_count()];
    counts.dedup();
    for threads in counts {
        let (code, diagnostics, spans) = parallel_check(threads);
        assert_eq!((code, &diagnostics), (1, &reference), "the diagnostics at {threads} threads equal one thread's");
        assert_eq!(spans.len(), one_thread.len(), "every body checks once at {threads} threads");
        if threads == PARALLEL_WORKERS {
            let ids: BTreeSet<u64> = spans.iter().copied().collect();
            assert!(ids.len() > 1, "bodies check on more than one of {threads} threads: {ids:?}");
        }
    }
}

const NEGATIVE_ZERO_SOURCE_PATH: &str = "target/determinism/negative_zero/main.nl";
const NEGATIVE_ZERO_SOURCE: &str = r#"scope main;

const io := scope "std/io";

const sign := fn(zero: f64) -> String {
    if 1.0 / zero < 0.0 {
        return "negative";
    }
    return "positive";
};

const answer := fn(holds: b8) -> String {
    if holds {
        return "true";
    }
    return "false";
};

const main := fn() {
    io.println(sign(-0.0));
    io.println(sign(-(-0.0)));
    io.println(sign(0.0 * -2));
    io.println(sign(-0.0 * 2));
    io.println(sign(-0.0 + -0.0));
    io.println(sign(-0.0 - 0.0));
    io.println(sign(-0.0 + 0.0));
    io.println(sign(1.0 - 1.0));
    io.println(sign(-0));
    io.println(answer(-0.0 == 0.0));
    io.println(answer(-0.0 < 0.0));
};
"#;
const NEGATIVE_ZERO_OUTPUT: &str =
    "negative\npositive\nnegative\nnegative\nnegative\nnegative\npositive\npositive\npositive\ntrue\nfalse\n";

#[test]
fn r261_untyped_float_fold_keeps_the_sign_of_zero() {
    let (platform, console) = platform_real_captured();
    platform
        .files
        .write(Path::new(NEGATIVE_ZERO_SOURCE_PATH), NEGATIVE_ZERO_SOURCE.as_bytes())
        .expect("the program writes");
    let code = cli::run(&arguments(&["run", NEGATIVE_ZERO_SOURCE_PATH, "-format", "json"]), &platform);
    assert_eq!(code, 0);
    let output = String::from_utf8(console.output()).expect("json lines are UTF-8");
    let text: String = output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "output" && event["stream"] == "stdout")
        .filter_map(|event| event["text"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(text, NEGATIVE_ZERO_OUTPUT, "each fold gives the zero IEEE 754 rounding to nearest gives");
}

/// A simulated platform holding the checkout's `std/` at `STD_PATH`, under `NYA_LIB`, and the cycle's files.
fn platform_cycle(console: Arc<SimulatedConsole>) -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), console, ..platform };
    std_write(platform.files.as_ref(), Path::new(STD_PATH));
    for (path, source) in CYCLE_FILES {
        platform.files.write(Path::new(path), source).expect("the simulated file system writes");
    }
    platform
}

/// `nya check -format <format>` over the cycle under one schedule seed: the exit code and what the console got.
fn cycle_check(seed: Seed, format: &str) -> (u8, String) {
    let console = Arc::new(SimulatedConsole::new());
    let platform = platform_cycle(console.clone());
    let seed_text = seed.0.to_string();
    let code =
        cli::run(&arguments(&["check", CYCLE_SOURCE_PATH, "-format", format, "-compiler_seed", &seed_text]), &platform);
    (code, String::from_utf8_lossy(&console.output()).into_owned())
}

/// The diagnostic events of a `-format json` run.
fn diagnostic_events(output: &str) -> Vec<serde_json::Value> {
    output
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .filter(|event| event["event"] == "diagnostic")
        .collect()
}

/// Where each step first stands in what a diagnostic says, in reading order: its message, its spans' labels and its
/// notes; `None` for a step it never names.
fn step_positions(diagnostic: &serde_json::Value) -> Vec<Option<usize>> {
    let mut said = diagnostic["message"].as_str().unwrap_or_default().to_owned();
    for span in diagnostic["spans"].as_array().into_iter().flatten() {
        said.push('\n');
        said.push_str(span["label"].as_str().unwrap_or_default());
    }
    for note in diagnostic["notes"].as_array().into_iter().flatten() {
        said.push('\n');
        said.push_str(note["text"].as_str().unwrap_or_default());
    }
    CYCLE_STEPS.iter().map(|step| said.find(step)).collect()
}

#[test]
fn r198_cycle_diagnostic_identical_under_100_schedule_seeds() {
    let (code, json) = cycle_check(Seed(0), "json");
    let diagnostics = diagnostic_events(&json);
    assert_eq!((code, diagnostics.len()), (1, 1), "the ring is one cycle, reported once: {diagnostics:?}");
    let positions = step_positions(&diagnostics[0]);
    assert!(
        positions.iter().all(Option::is_some) && positions.is_sorted(),
        "the cycle diagnostic names {CYCLE_STEPS:?} in that order, from the smallest stable key: {}",
        diagnostics[0]
    );
    let platform = Platform::real();
    let files = RealFileSystem::new();
    let (code, rendered) = cycle_check(Seed(0), "human");
    assert_eq!(code, 1, "the human run reports the cycle: {rendered}");
    if platform.environment.variable("NYA_BLESS").is_some_and(|value| value == "1") {
        files.write(Path::new(CYCLE_GOLDEN_PATH), rendered.as_bytes()).expect("the golden writes");
    }
    let golden = files.read(Path::new(CYCLE_GOLDEN_PATH)).expect("the cycle's golden is checked in");
    let golden = String::from_utf8(golden).expect("the golden is UTF-8");
    assert_eq!(rendered, golden, "schedule 0 renders the checked-in golden {CYCLE_GOLDEN_PATH}");
    let test = SeededTest::new("determinism", "r198_cycle_diagnostic_identical_under_100_schedule_seeds", 100);
    seeded_run(&test, |seed| {
        let (code, rendered) = cycle_check(seed, "human");
        if code != 1 || rendered != golden {
            return Err(format!("schedule {} exits {code} with\n{rendered}\nnot the golden\n{golden}", seed.0));
        }
        Ok(())
    });
}

// ------------------------------------------------------------------------------- cold and warm builds, R-014

const CORPUS_LINES: &str = "1000000";
const CORPUS_SEED: &str = "1";
/// The generated corpus's root file, written by `nya develop corpus` under the directory it runs in.
const CORPUS_ROOT: &str = "out/corpus/main.nl";
const COLD_BUILD_DIRECTORY: &str = "target/determinism/r014_cold";
const WARM_BUILD_DIRECTORY: &str = "target/determinism/r014_warm";
const STAGES_BUILD_DIRECTORY: &str = "target/determinism/r014_stages";
const CHECK_DIRECTORY: &str = "target/determinism/r014_check";
const BUILD_THREADS: &str = "8";
/// The full check with compile time code runs on one core, R-014.
const CHECK_THREADS: &str = "1";
/// The row of `benches/budgets.toml` holding R-014's cold debug build target and gate, `target_ms` and `gate_ms`.
const COLD_ROW: &str = "compile_cold";
/// The row holding R-014's warm build budget, `budget_ms`.
const WARM_ROW: &str = "compile_warm";
/// The row holding the target P4 sets for the full check with compile time code, `target_ms`.
const CHECK_ROW: &str = "compile_check";
const CACHE_DIRECTORY: &str = "out/cache";
/// The build outputs a cold build starts without: the executable and the cache, beside the corpus under `out/`.
const BUILD_OUTPUTS: &[&str] = &["out/bin", CACHE_DIRECTORY];
const COLD_TRACE_PATH: &str = "out/cold_trace.json";
const CHECK_TRACE_PATH: &str = "out/check_trace.json";
const WARM_TRACE_PATH: &str = "out/warm_trace.json";
/// Functions whose machine code a build generated.
const FUNCTIONS_COUNTER: &str = "codegen.functions";
/// Functions whose machine code a build wrote to `out/cache/`, R-017.
const CACHE_WRITES_COUNTER: &str = "cache.writes";
/// Functions whose machine code a build took from `out/cache/`, R-017, R-378's cache hits.
const CACHE_HITS_COUNTER: &str = "cache.hits";
/// Bytes of `out/cache/` files a build mapped, COMPILER_SPEC, `FileSystem::map_read_only`.
const CACHE_MAPPED_COUNTER: &str = "cache.mapped_bytes";
/// Compile time evaluations a build ran, R-017's compile time results.
const EVALUATIONS_COUNTER: &str = "compile_time.evaluations";
/// Compile time results a build took from `out/cache/`, R-017.
const CONSTANT_HITS_COUNTER: &str = "cache.constant_hits";

/// The `nya` that `cargo xtask ci` builds, `NYA_BIN`, as an absolute path, since it runs in another directory.
fn nya_binary(platform: &Platform) -> PathBuf {
    let path = PathBuf::from(
        platform
            .environment
            .variable("NYA_BIN")
            .expect("NYA_BIN is unset: `cargo xtask test determinism` builds nya and sets it"),
    );
    if path.is_absolute() {
        return path;
    }
    platform.environment.current_directory().expect("the current directory reads").join(path)
}

fn budgets_read(platform: &Platform) -> toml::Table {
    let text = platform.files.read(Path::new(BUDGETS_PATH)).expect("benches/budgets.toml reads");
    String::from_utf8(text).expect("budgets.toml is UTF-8").parse().expect("budgets.toml parses")
}

/// The milliseconds `key` of `[speed.<row>]` in `benches/budgets.toml`, where R-014's speed budgets live, so a dated
/// decision raising one edits that file and no test.
fn speed_ms(budgets: &toml::Table, row: &str, key: &str) -> u64 {
    let value = budgets.get("speed").and_then(|speed| speed.get(row)).and_then(|row| row.get(key));
    let value = value.and_then(toml::Value::as_integer).and_then(|value| u64::try_from(value).ok());
    value.unwrap_or_else(|| panic!("benches/budgets.toml has no [speed.{row}] {key} in milliseconds"))
}

/// Runs `nya <words>` in `directory` as its own process, and returns its output and its wall time in milliseconds.
fn nya_spawn(platform: &Platform, directory: &Path, words: &[&str]) -> (ProcessOutput, u64) {
    let command = ProcessCommand {
        program: nya_binary(platform),
        arguments: arguments(words),
        directory: Some(directory.to_path_buf()),
        environment: Vec::new(),
    };
    let started_ns = platform.clock.now_ns();
    let output = platform.processes.run(&process::core_limited(&command)).expect("nya starts");
    let elapsed_ms = platform.clock.now_ns().saturating_sub(started_ns) / 1_000_000;
    (output, elapsed_ms)
}

/// A succeeded `nya ... -format json`: exit 0 and a last event that is a summary of exit code 0.
fn build_succeeded(output: &ProcessOutput, what: &str) {
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.code, Some(0), "{what} failed: {stdout}{stderr}");
    let summary: serde_json::Value =
        serde_json::from_str(stdout.lines().last().expect("a summary closes the output")).expect("one JSON event");
    assert_eq!((summary["event"].as_str(), summary["exit_code"].as_u64()), (Some("summary"), Some(0)), "{what}");
}

fn build_outputs_remove(platform: &Platform, directory: &Path) {
    for output in BUILD_OUTPUTS {
        files_remove(platform.files.as_ref(), &directory.join(output)).expect("a build output is removed");
    }
}

/// Writes the 1M-line corpus into an emptied `directory` with `nya develop corpus`, run there, after the command line
/// in `command.txt`, whose write creates the directory `nya` runs in.
fn corpus_write(platform: &Platform, directory: &Path) {
    corpus_write_lines(platform, directory, CORPUS_LINES);
}

/// `corpus_write` for a corpus of `lines` lines.
fn corpus_write_lines(platform: &Platform, directory: &Path, lines: &str) {
    files_remove(platform.files.as_ref(), directory).expect("the last run's files are removed");
    let words = ["develop", "corpus", "-lines", lines, "-seed", CORPUS_SEED, "-format", "json"];
    let command = format!("nya {}\n", words.join(" "));
    platform.files.write(&directory.join("command.txt"), command.as_bytes()).expect("the command line writes");
    let (output, _) = nya_spawn(platform, directory, &words);
    build_succeeded(&output, "nya develop corpus");
    assert!(platform.files.exists(&directory.join(CORPUS_ROOT)), "the corpus has its root {CORPUS_ROOT}");
}

/// The generated corpus the arena test builds, and where.
const ARENA_CORPUS_LINES: &str = "40000";
/// Where a build of the corpus writes, beside its root file.
const ARENA_OUTPUT_DIRECTORY: &str = "out/corpus/out";
const ARENA_BUILD_DIRECTORY: &str = "target/determinism/r378_llvm_arena";
/// The words of `NYA_LLVM_ARENA` of each build of the arena test: LLVM on the system's allocator; on its arena; on its
/// arena with each closed slice unreadable; and with the teardown of LLVM left out as well.
const ARENA_WORDS: [&str; 4] = ["off", "stats", "protect stats", "protect forget stats"];

/// One build of the arena test: the corpus in `directory`, in `mode`, under the `NYA_LLVM_ARENA` words `words`.
struct ArenaBuild<'a> {
    directory: &'a Path,
    mode: &'a str,
    words: &'a str,
}

/// What one build of the arena test left: its executable, what it printed to standard error, and its trace.
struct ArenaBuilt {
    executable: Vec<u8>,
    stderr: String,
    trace: serde_json::Value,
}

/// Where the trace of an arena build is written, in the directory it runs in, outside what a build removes.
const ARENA_TRACE_PATH: &str = "out/arena_trace.json";

fn arena_build(platform: &Platform, build: &ArenaBuild) -> ArenaBuilt {
    let ArenaBuild { directory, mode, words } = build;
    files_remove(platform.files.as_ref(), &directory.join(ARENA_OUTPUT_DIRECTORY)).expect("the last build is removed");
    let command = ProcessCommand {
        program: nya_binary(platform),
        arguments: arguments(&[
            "build",
            CORPUS_ROOT,
            mode,
            "-compiler_threads",
            BUILD_THREADS,
            "-format",
            "json",
            "-compiler_trace",
            ARENA_TRACE_PATH,
        ]),
        directory: Some(directory.to_path_buf()),
        environment: vec![("NYA_LLVM_ARENA".to_owned(), (*words).to_owned())],
    };
    let output = platform.processes.run(&process::core_limited(&command)).expect("nya starts");
    build_succeeded(&output, &format!("the {mode} build under NYA_LLVM_ARENA={words:?}"));
    let executable = directory.join(ARENA_OUTPUT_DIRECTORY).join("bin/main");
    let executable = platform.files.read(&executable).expect("the build wrote its executable");
    let trace = platform.files.read(&directory.join(ARENA_TRACE_PATH)).expect("the build's trace is written");
    let trace = serde_json::from_slice(&trace).expect("the trace is JSON");
    ArenaBuilt { executable, stderr: String::from_utf8_lossy(&output.stderr).into_owned(), trace }
}

/// What a counter of the arena reads in the line `nya` prints at its end under `stats`.
fn arena_counter(stderr: &str, name: &str) -> Option<u64> {
    let line = stderr.lines().find(|line| line.starts_with("llvm arena:"))?;
    let mut words = line.split_whitespace();
    words.find(|word| *word == name)?;
    words.next()?.parse().ok()
}

/// The names of the counters in the line `nya` prints under `stats`, which `llvm_arena.cpp` makes from its one list.
fn arena_counter_names(stderr: &str) -> Vec<&str> {
    let line = stderr.lines().find(|line| line.starts_with("llvm arena:")).unwrap_or_default();
    line.split_whitespace().skip(2).step_by(2).collect()
}

/// A build of a generated corpus gives one executable byte for byte whether LLVM runs on the system's allocator, on its
/// arena, with each closed slice unreadable, or with LLVM's teardown left out as well, in `debug` and `release`; the
/// arena ran, which its counters say, with no part short of a slice and no block freed after its part.
#[test]
fn r378_build_is_byte_equal_with_llvm_arena_on_off_protected_and_without_teardown() {
    let platform = Platform::real();
    let directory = Path::new(ARENA_BUILD_DIRECTORY);
    corpus_write_lines(&platform, directory, ARENA_CORPUS_LINES);
    for mode in ["debug", "release"] {
        let reference = arena_build(&platform, &ArenaBuild { directory, mode, words: ARENA_WORDS[0] });
        assert_eq!(
            arena_counter(&reference.stderr, "parts"),
            None,
            "the {mode} build with the arena off printed counters"
        );
        assert_eq!(
            chrome_counter_total(&reference.trace, "arena.parts"),
            Some(0),
            "the arena off counted parts in the trace"
        );
        for words in &ARENA_WORDS[1..] {
            let built = arena_build(&platform, &ArenaBuild { directory, mode, words });
            assert!(built.executable == reference.executable, "the {mode} executable differs under {words:?}");
            let stderr = &built.stderr;
            let counter =
                |name: &str| arena_counter(stderr, name).unwrap_or_else(|| panic!("{words:?}: no {name}\n{stderr}"));
            assert!(counter("parts") > 0, "the {mode} build under {words:?} ran no part on the arena");
            assert!(counter("images") > 0, "the {mode} build under {words:?} kept no machine image");
            // A thread-local object made inside a part would keep a block of its slice past the reset, which the door of
            // thread-local destructors counts: LLVM makes none while a part runs, and that is held here.
            for gate in ["no_slice", "spilled_calls", "foreign_frees", "foreign_reallocs", "thread_exits"] {
                assert_eq!(counter(gate), 0, "the {mode} build under {words:?} counted {gate}");
            }
            // The same counters are in the trace, `nya`'s own record of a run, and equal to what the process printed under
            // each name, whichever names it printed.
            let names = arena_counter_names(stderr);
            assert!(names.len() > 1, "{words:?}: no counters in the line stats printed\n{stderr}");
            for name in names {
                let traced = chrome_counter_total(&built.trace, &format!("arena.{name}"));
                assert_eq!(
                    traced,
                    Some(counter(name)),
                    "the {mode} trace under {words:?} holds arena.{name} unlike stats"
                );
            }
            for name in ["no_slice", "spilled_calls", "foreign_frees", "foreign_reallocs", "refused"] {
                let traced = chrome_counter_total(&built.trace, &format!("arena.{name}")).unwrap_or(0);
                assert_eq!(traced, 0, "the {mode} trace under {words:?} holds arena.{name}");
            }
        }
    }
    files_remove(platform.files.as_ref(), directory).expect("the test's files are removed");
}

const DEBUG_BUILD: &[&str] = &["build", CORPUS_ROOT, "debug", "-compiler_threads", BUILD_THREADS, "-format", "json"];

/// The debug build of the corpus in `directory`, untraced, and its wall time in milliseconds.
fn build_timed(platform: &Platform, directory: &Path, what: &str) -> u64 {
    let (output, elapsed_ms) = nya_spawn(platform, directory, DEBUG_BUILD);
    build_succeeded(&output, what);
    elapsed_ms
}

/// The debug build of the corpus in `directory` with its trace at `trace_path`, and the trace.
fn build_traced(platform: &Platform, directory: &Path, trace_path: &str, what: &str) -> serde_json::Value {
    let words = [DEBUG_BUILD, &["-compiler_trace", trace_path]].concat();
    let (output, _) = nya_spawn(platform, directory, &words);
    build_succeeded(&output, what);
    let trace = platform.files.read(&directory.join(trace_path)).expect("the build's trace is written");
    serde_json::from_slice(&trace).expect("the trace is JSON")
}

/// A cold build's trace: it generated functions, wrote each one's machine code to `out/cache/`, which it fills, and
/// returns how many.
fn cold_cache_written(platform: &Platform, directory: &Path, trace: &serde_json::Value) -> u64 {
    let generated = chrome_counter_total(trace, FUNCTIONS_COUNTER).expect("the cold build counted generated functions");
    assert!(generated > 0, "the cold build generated no function");
    assert_eq!(
        chrome_counter_total(trace, CACHE_WRITES_COUNTER),
        Some(generated),
        "the cold build cached a count of functions other than it generated"
    );
    let cache = platform.files.read_dir(&directory.join(CACHE_DIRECTORY)).expect("the cold build wrote out/cache/");
    assert!(!cache.is_empty(), "the cold build left out/cache/ empty");
    generated
}

/// A cold `debug` build of one million lines on 8 cores, no cache, from LLVM at `-O0` with the cache of R-017
/// written as it goes, finishes under the gate of `[speed.compile_cold]` and is reported against its target. A miss
/// first moves `debug` to TPDE, R-294, and reruns; a second miss fails until a dated decision raises the gate.
#[test]
fn r014_cold_debug_build_of_1m_lines_on_8_cores_under_6_s() {
    let platform = Platform::real();
    let budgets = budgets_read(&platform);
    let (target_ms, gate_ms) = (speed_ms(&budgets, COLD_ROW, "target_ms"), speed_ms(&budgets, COLD_ROW, "gate_ms"));
    let directory = Path::new(COLD_BUILD_DIRECTORY);
    corpus_write(&platform, directory);
    let trace = build_traced(&platform, directory, COLD_TRACE_PATH, "the traced cold debug build");
    cold_cache_written(&platform, directory, &trace);
    build_outputs_remove(&platform, directory);
    let elapsed_ms = build_timed(&platform, directory, "the cold debug build");
    platform.console.output_write(
        format!(
            "r014 cold debug build, {CORPUS_LINES} lines, {BUILD_THREADS} threads: {elapsed_ms} ms, target \
             {target_ms} ms, gate {gate_ms} ms\n"
        )
        .as_bytes(),
    );
    if wall_time_clause_runs("r014_cold_debug_build_of_1m_lines_on_8_cores_under_6_s", &platform) {
        assert!(
            elapsed_ms < gate_ms,
            "the cold debug build took {elapsed_ms} ms, the gate is {gate_ms}: a first miss moves `debug` to TPDE, \
             R-294, and reruns; a second miss fails until a dated decision raises the gate"
        );
    }
    files_remove(platform.files.as_ref(), directory).expect("the test's files are removed");
}

/// A warm build of the same million lines, every function's machine code and every compile time result cached by
/// the cold build before it, maps `out/cache/`, takes every function the cold build generated from it, generates
/// none, runs no compile time code, and finishes under the budget of `[speed.compile_warm]`.
#[test]
fn r014_warm_build_of_1m_lines_from_the_cache_under_1_s() {
    let platform = Platform::real();
    let budget_ms = speed_ms(&budgets_read(&platform), WARM_ROW, "budget_ms");
    let directory = Path::new(WARM_BUILD_DIRECTORY);
    corpus_write(&platform, directory);
    let cold = build_traced(&platform, directory, COLD_TRACE_PATH, "the cold debug build");
    let generated = cold_cache_written(&platform, directory, &cold);
    let evaluations = chrome_counter_total(&cold, EVALUATIONS_COUNTER).expect("the cold build counted evaluations");
    assert!(evaluations > 0, "the cold build ran no compile time code");
    let elapsed_ms = build_timed(&platform, directory, "the warm debug build");
    let warm = build_traced(&platform, directory, WARM_TRACE_PATH, "the traced warm debug build");
    let total = |counter: &str| chrome_counter_total(&warm, counter).unwrap_or(0);
    assert_eq!(
        [FUNCTIONS_COUNTER, CACHE_HITS_COUNTER, EVALUATIONS_COUNTER].map(total),
        [0, generated, 0],
        "the warm build's functions generated, functions from the cache and compile time evaluations"
    );
    assert!(total(CACHE_MAPPED_COUNTER) > 0, "the warm build mapped none of out/cache/");
    assert!(total(CONSTANT_HITS_COUNTER) > 0, "the warm build took no compile time result from out/cache/");
    platform.console.output_write(
        format!("r014 warm debug build, {CORPUS_LINES} lines: {elapsed_ms} ms, budget {budget_ms} ms\n").as_bytes(),
    );
    if wall_time_clause_runs("r014_warm_build_of_1m_lines_from_the_cache_under_1_s", &platform) {
        assert!(elapsed_ms < budget_ms, "the warm build took {elapsed_ms} ms, the budget is {budget_ms}");
    }
    files_remove(platform.files.as_ref(), directory).expect("the test's files are removed");
}

/// The microseconds each thread of a Chrome trace spent inside a span named one of `names`, summed over the threads;
/// a span nested in another of `names` counts once, inside its outer span.
fn spans_total_us(events: &[serde_json::Value], names: &[String]) -> f64 {
    let mut open: Vec<(u64, u64, f64)> = Vec::new();
    let mut total_us = 0.0;
    for event in events.iter().filter(|event| names.iter().any(|name| event["name"] == name.as_str())) {
        let (Some(thread), Some(time)) = (event["tid"].as_u64(), event["ts"].as_f64()) else { continue };
        let depth = open.iter().filter(|(open_thread, _, _)| *open_thread == thread).count() as u64;
        match event["ph"].as_str() {
            Some("B") => open.push((thread, depth, time)),
            Some("E") => {
                let index = open.iter().rposition(|(open_thread, _, _)| *open_thread == thread);
                let (_, depth, began) = open.remove(index.expect("a span ends after it began on its thread"));
                if depth == 0 {
                    total_us += time - began;
                }
            }
            _ => {}
        }
    }
    total_us
}

/// How a row of COMPILER_SPEC's stage budgets is gated, each in the unit the table states.
#[derive(Clone, Copy, Debug)]
enum StageUnit {
    /// Source lines per second per core, at least the row's `lines_per_core_s`, over the summed time of its `probes`.
    LinesPerCore,
    /// Bytes of the row's `counter` per second per core, at least its `bytes_per_core_s`: read and hash, 2 GB/s.
    BytesPerCore,
    /// The row's `counter` per source line, at most its `llvm_instructions_per_line`: LLVM `-O0` codegen, gated as
    /// about 5 LLVM instructions per line. A count, so it is gated on every machine.
    LlvmInstructionsPerLine,
    /// Bytes of the row's `counter` per second of its `probes`, which run serially, at least its `bytes_per_s`: the
    /// lld link, measured MB/s.
    BytesPerSecond,
}

impl StageUnit {
    fn key(self) -> &'static str {
        match self {
            Self::LinesPerCore => "lines_per_core_s",
            Self::BytesPerCore => "bytes_per_core_s",
            Self::LlvmInstructionsPerLine => "llvm_instructions_per_line",
            Self::BytesPerSecond => "bytes_per_s",
        }
    }
}

/// Which cold build of the corpus a stage row is measured on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StageBuild {
    Debug,
    Release,
}

/// Every row of COMPILER_SPEC's stage budget table that a cold build measures, by its `[stage_budget.<row>]` in
/// `benches/budgets.toml`, its unit and its build. Template expansion counts inside body check, the table says so;
/// the edit-path rows, salsa revalidation, the body edit rebuilt, save to pending, the executable rewritten, one-file
/// `nya check` and `nya format`, are no cold build's and are gated by `benches/hot_reload` and
/// `benches/compile_frontend` with R-016, R-312 and R-004.
const STAGE_BUDGETS: [(&str, StageUnit, StageBuild); 10] = [
    ("read_and_hash", StageUnit::BytesPerCore, StageBuild::Debug),
    ("lex_and_parse", StageUnit::LinesPerCore, StageBuild::Debug),
    ("summary_and_names", StageUnit::LinesPerCore, StageBuild::Debug),
    ("fold", StageUnit::LinesPerCore, StageBuild::Debug),
    ("signatures", StageUnit::LinesPerCore, StageBuild::Debug),
    ("body_check", StageUnit::LinesPerCore, StageBuild::Debug),
    ("ir_lowering", StageUnit::LinesPerCore, StageBuild::Debug),
    ("codegen_debug", StageUnit::LlvmInstructionsPerLine, StageBuild::Debug),
    ("link_debug", StageUnit::BytesPerSecond, StageBuild::Debug),
    ("codegen_release", StageUnit::LinesPerCore, StageBuild::Release),
];

/// Every row of COMPILER_SPEC's memory budgets at one million lines that a cold debug build reaches, by its
/// `[memory.<row>]` in `benches/budgets.toml`, each its `bytes` and the trace `counter` whose peak it bounds: source
/// text 40 MB, tokens and nodes 150 MB, salsa bookkeeping as measured, summaries, tables and signatures 40 MB, checked
/// bodies 120 MB, expansions and origins 60 MB, one compile time evaluation 1 GB, machine code in flight 100 MB and the
/// cold build peak 3 GB. IR is in flight only and the type pool is listed, neither a number; the language server's
/// steady state is asserted in the simulated session suite.
const MEMORY_BUDGETS: [&str; 9] = [
    "source_text",
    "tokens_and_nodes",
    "salsa_bookkeeping",
    "summaries_tables_signatures",
    "checked_bodies",
    "expansions_and_origins",
    "compile_time_evaluation",
    "machine_code_in_flight",
    "cold_build_peak",
];

const RELEASE_TRACE_PATH: &str = "out/release_trace.json";

/// The `[<table>.<row>]` of `benches/budgets.toml`.
fn budget_row<'a>(budgets: &'a toml::Table, table: &str, row: &str) -> &'a toml::Table {
    let found = budgets.get(table).and_then(|rows| rows.get(row)).and_then(toml::Value::as_table);
    found.unwrap_or_else(|| panic!("benches/budgets.toml has no [{table}.{row}] row of COMPILER_SPEC's budgets"))
}

/// The number `key` of a budget row, integer or float.
fn row_number(row: &toml::Table, name: &str, key: &str) -> f64 {
    match row.get(key) {
        Some(toml::Value::Integer(value)) => *value as f64,
        Some(toml::Value::Float(value)) => *value,
        _ => panic!("[{name}] has no number {key}, its unit"),
    }
}

fn row_text<'a>(row: &'a toml::Table, name: &str, key: &str) -> &'a str {
    row.get(key).and_then(toml::Value::as_str).unwrap_or_else(|| panic!("[{name}] names no {key}"))
}

/// One stage row measured over `trace`: its value in its unit, its budget, and whether it holds.
fn stage_measure(trace: &serde_json::Value, budgets: &toml::Table, row: &str, unit: StageUnit) -> (f64, f64, bool) {
    let budget_row = budget_row(budgets, "stage_budget", row);
    let name = format!("stage_budget.{row}");
    let budget = row_number(budget_row, &name, unit.key());
    let lines: f64 = CORPUS_LINES.parse().expect("the corpus line count is a number");
    let counted = || {
        let counter = row_text(budget_row, &name, "counter");
        let total = chrome_counter_total(trace, counter);
        total.unwrap_or_else(|| panic!("the cold build never counted {counter} of [{name}]")) as f64
    };
    let seconds = || {
        let probes: Vec<String> = budget_row
            .get("probes")
            .and_then(toml::Value::as_array)
            .unwrap_or_else(|| panic!("[{name}] names no probes"))
            .iter()
            .filter_map(|probe| probe.as_str().map(str::to_owned))
            .collect();
        let events = trace["traceEvents"].as_array().expect("the trace has its events");
        let seconds = spans_total_us(events, &probes) / 1e6;
        assert!(seconds > 0.0, "the cold build ran no span of [{name}]'s probes {probes:?}");
        seconds
    };
    match unit {
        StageUnit::LlvmInstructionsPerLine => {
            let per_line = counted() / lines;
            (per_line, budget, per_line <= budget)
        }
        StageUnit::LinesPerCore => {
            let per_core = lines / seconds();
            (per_core, budget, per_core >= budget)
        }
        StageUnit::BytesPerCore | StageUnit::BytesPerSecond => {
            let per_second = counted() / seconds();
            (per_second, budget, per_second >= budget)
        }
    }
}

/// The stage and memory budgets of COMPILER_SPEC, Speed and memory budgets, are gates from P4. Every row of both
/// tables that a cold build measures has its `benches/budgets.toml` row in its own unit, and holds over the cold
/// builds of the 1M-line corpus on 8 cores, `release` for LLVM release and `debug` for the rest: the throughput rows
/// on the reference machine, LLVM instructions per line and every memory row's peak on every machine.
#[test]
fn r014_stage_and_memory_budgets_hold_on_the_cold_build_of_1m_lines() {
    let platform = Platform::real();
    let budgets = budgets_read(&platform);
    let directory = Path::new(STAGES_BUILD_DIRECTORY);
    corpus_write(&platform, directory);
    let debug = build_traced(&platform, directory, COLD_TRACE_PATH, "the traced cold debug build");
    build_outputs_remove(&platform, directory);
    let words = [CORPUS_ROOT, "release", "-compiler_threads", BUILD_THREADS, "-format", "json"];
    let words = [&["build"], &words[..], &["-compiler_trace", RELEASE_TRACE_PATH]].concat();
    let (output, _) = nya_spawn(&platform, directory, &words);
    build_succeeded(&output, "the traced cold release build");
    let release = platform.files.read(&directory.join(RELEASE_TRACE_PATH)).expect("the release trace is written");
    let release: serde_json::Value = serde_json::from_slice(&release).expect("the trace is JSON");
    let mut timed_misses = Vec::new();
    let mut counted_misses = Vec::new();
    for (row, unit, build) in STAGE_BUDGETS {
        let trace = if build == StageBuild::Release { &release } else { &debug };
        let (value, budget, holds) = stage_measure(trace, &budgets, row, unit);
        let line = format!("{row}: {value:.2} {}, budget {budget}", unit.key());
        platform.console.output_write(format!("r014 stage {line}\n").as_bytes());
        match (holds, unit) {
            (true, _) => {}
            (false, StageUnit::LlvmInstructionsPerLine) => counted_misses.push(line),
            (false, _) => timed_misses.push(line),
        }
    }
    for row in MEMORY_BUDGETS {
        let name = format!("memory.{row}");
        let budget_row = budget_row(&budgets, "memory", row);
        let bytes = row_number(budget_row, &name, "bytes");
        let counter = row_text(budget_row, &name, "counter");
        let peak = chrome_counter_total(&debug, counter);
        let peak = peak.unwrap_or_else(|| panic!("the cold build never counted {counter} of [{name}]")) as f64;
        if peak > bytes {
            counted_misses.push(format!("{row}: {peak} bytes, budget {bytes}"));
        }
    }
    assert_eq!(counted_misses, Vec::<String>::new(), "budgets counted on the cold builds of 1M lines exceeded");
    if wall_time_clause_runs("r014_stage_and_memory_budgets_hold_on_the_cold_build_of_1m_lines", &platform) {
        assert_eq!(timed_misses, Vec::<String>::new(), "stage budgets missed on the cold builds of 1M lines");
    }
    files_remove(platform.files.as_ref(), directory).expect("the test's files are removed");
}

const CHECK: &[&str] = &["check", CORPUS_ROOT, "-compiler_threads", CHECK_THREADS, "-format", "json"];

/// Checking the bodies of one million lines with their compile time code, on one core, is reported against the
/// target P4 sets in `[speed.compile_check]`; a cold check of the same corpus, traced, ran compile time code, so the
/// time includes it.
#[test]
fn r014_check_with_compile_time_code_of_1m_lines_on_1_core_reported_against_its_target() {
    let platform = Platform::real();
    let target_ms = speed_ms(&budgets_read(&platform), CHECK_ROW, "target_ms");
    let directory = Path::new(CHECK_DIRECTORY);
    corpus_write(&platform, directory);
    let (output, elapsed_ms) = nya_spawn(&platform, directory, CHECK);
    build_succeeded(&output, "the check");
    build_outputs_remove(&platform, directory);
    let words = [CHECK, &["-compiler_trace", CHECK_TRACE_PATH]].concat();
    let (output, _) = nya_spawn(&platform, directory, &words);
    build_succeeded(&output, "the traced check");
    let trace = platform.files.read(&directory.join(CHECK_TRACE_PATH)).expect("the check's trace is written");
    let trace: serde_json::Value = serde_json::from_slice(&trace).expect("the trace is JSON");
    let evaluations = chrome_counter_total(&trace, EVALUATIONS_COUNTER).unwrap_or(0);
    assert!(evaluations > 0, "the cold check of the corpus ran no compile time code");
    platform.console.output_write(
        format!(
            "r014 check with compile time code, {CORPUS_LINES} lines, {CHECK_THREADS} thread: {elapsed_ms} ms, \
             target {target_ms} ms\n"
        )
        .as_bytes(),
    );
    files_remove(platform.files.as_ref(), directory).expect("the test's files are removed");
}

// ------------------------------------------------------------------------------- salsa's bookkeeping, R-003

/// Functions per file, four lines each.
const SCALING_FUNCTIONS: u32 = 100;
/// `file_<index>.nl`: an entry calling the first of a chain of `SCALING_FUNCTIONS` functions, each calling the next.
fn scaling_file(index: u32) -> String {
    let mut text =
        format!("scope file_{index};\n\npub const entry := fn() -> u64 {{\n    return function_0({index});\n}};\n");
    for function in 0..SCALING_FUNCTIONS {
        let body = if function + 1 == SCALING_FUNCTIONS {
            "value".to_owned()
        } else {
            format!("function_{}(value + {function})", function + 1)
        };
        text.push_str(&format!("\nconst function_{function} := fn(value: u64) -> u64 {{\n    return {body};\n}};\n"));
    }
    text
}

/// The program's `main.nl`, importing each of `files` files and summing their entries.
fn scaling_main(files: u32) -> String {
    let mut text = "scope main;\n\n".to_owned();
    for index in 0..files {
        text.push_str(&format!("const file_{index} := scope \"file_{index}\";\n"));
    }
    text.push_str("\nconst main := fn() {\n    let mut total: u64 = 0;\n");
    for index in 0..files {
        text.push_str(&format!("    total += file_{index}.entry();\n"));
    }
    text.push_str("};\n");
    text
}

/// Writes a program of `files` files under `directory` and returns its entry.
fn scaling_program_write(platform: &Platform, directory: &Path, files: u32) -> String {
    for index in 0..files {
        let path = directory.join(format!("file_{index}.nl"));
        platform.files.write(&path, scaling_file(index).as_bytes()).expect("the file is written");
    }
    let entry = directory.join("main.nl");
    platform.files.write(&entry, scaling_main(files).as_bytes()).expect("the main file is written");
    entry.to_string_lossy().into_owned()
}

const BOOKKEEPING_DIRECTORY: &str = "target/determinism/bookkeeping";
/// 250 files of 100 functions at about 405 lines each: about 100 000 lines.
const BOOKKEEPING_FILES: u32 = 250;
/// The counter of the nanoseconds salsa spends outside query bodies: memo lookups, revalidation and dependency edges.
const BOOKKEEPING_COUNTER: &str = "salsa.bookkeeping_ns";
/// The span of `nya check`'s whole run, its check time.
const CHECK_SPAN: &str = "check";
const BOOKKEEPING_SHARE_MAX: f64 = 0.15;

/// The microseconds between the begin and the end of the first span named `name` in a Chrome trace.
fn span_duration_us(trace: &serde_json::Value, name: &str) -> Option<f64> {
    let events = trace["traceEvents"].as_array()?;
    let begin = events.iter().position(|event| event["ph"] == "B" && event["name"] == name)?;
    let thread = &events[begin]["tid"];
    let mut depth = 0u32;
    for event in &events[begin..] {
        if &event["tid"] != thread {
            continue;
        }
        match event["ph"].as_str() {
            Some("B") => depth += 1,
            Some("E") => {
                depth -= 1;
                if depth == 0 {
                    return Some(event["ts"].as_f64()? - events[begin]["ts"].as_f64()?);
                }
            }
            _ => {}
        }
    }
    None
}

/// R-003 and its Salsa section, COMPILER_SPEC: the query grain on the real checker, measured in the release build of
/// the full tier, keeps salsa's bookkeeping under 15% of check time, its share the counter over the `check` span.
#[test]
fn r003_salsa_bookkeeping_stays_under_15_percent_of_check_time_on_the_real_checker() {
    let (platform, console) = platform_real_captured();
    let directory = Path::new(BOOKKEEPING_DIRECTORY);
    let entry = scaling_program_write(&platform, directory, BOOKKEEPING_FILES);
    let trace_path = directory.join("out/trace.json");
    let trace_text = trace_path.to_string_lossy().into_owned();
    let words = ["check", entry.as_str(), "-format", "json", "-compiler_threads", "1", "-compiler_trace", &trace_text];
    let code = cli::run(&arguments(&words), &platform);
    assert_eq!(code, 0, "the corpus checks: {}", String::from_utf8_lossy(&console.output()));
    let trace: serde_json::Value =
        serde_json::from_slice(&platform.files.read(&trace_path).expect("the check wrote its trace"))
            .expect("the trace is JSON");
    let bookkeeping_ns = trace["traceEvents"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|event| event["ph"] == "C" && event["name"] == BOOKKEEPING_COUNTER)
        .filter_map(|event| event["args"]["value"].as_u64())
        .next_back()
        .expect("the trace counts salsa's bookkeeping");
    let check_ns = span_duration_us(&trace, CHECK_SPAN).expect("the trace holds the check span") * 1000.0;
    assert!(bookkeeping_ns > 0, "the checker's queries cost bookkeeping");
    assert!((bookkeeping_ns as f64) < check_ns, "bookkeeping is part of check time: {bookkeeping_ns} of {check_ns}");
    let name = "r003_salsa_bookkeeping_stays_under_15_percent_of_check_time_on_the_real_checker";
    if harness::sim::wall_time_clause_runs(name, &Platform::real()) {
        let share = bookkeeping_ns as f64 / check_ns;
        assert!(share < BOOKKEEPING_SHARE_MAX, "salsa bookkeeping is {share:.3} of check time at the pair grain");
    }
}
