//! One seed, one event sequence; one program, one executable at any thread count. P0's and P1a's determinism gates.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use harness::jobs::{Executor, Job, SimulatedExecutor, Spawner, ThreadExecutor};
use harness::sim::{Faults, Platform, ProcessCommand, Random, Seed, SeededTest, SimulatedConsole, seeded_run};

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
        assert_eq!(outputs.len(), 1, "one output event at {threads} threads");
        assert_eq!(outputs[0]["stream"], "stdout");
        assert_eq!(outputs[0]["text"], HELLO_OUTPUT);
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
    let test = SeededTest {
        target: "determinism",
        name: "r378_trace_sequence_equal_for_one_seed",
        seeds_full: 1,
        seeds_nightly: 1,
    };
    seeded_run(&test, trace_case);
}

#[test]
fn r378_trace_sequence_equal_for_1000_seeds() {
    let test = SeededTest {
        target: "determinism",
        name: "r378_trace_sequence_equal_for_1000_seeds",
        seeds_full: 1000,
        seeds_nightly: 10_000,
    };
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
    let test = SeededTest {
        target: "determinism",
        name: "r378_job_graph_one_result_under_100_schedules",
        seeds_full: 100,
        seeds_nightly: 10_000,
    };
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
        "    switch total == {} {{\n        case true {{\n            let written := write(1, \"parallel\\n\", 9);\n        }}\n        case false {{\n            let written := write(1, \"wrong\\n\", 6);\n        }}\n    }}\n}};\n",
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
        .run(&ProcessCommand {
            program: PathBuf::from(path),
            arguments: Vec::new(),
            directory: None,
            environment: Vec::new(),
        })
        .expect("the executable starts");
    (output.code, output.stdout)
}

#[test]
fn r015_files_parse_and_functions_generate_code_in_parallel() {
    let (platform, _) = platform_real_captured();
    let (source_path, executable_path) = parallel_project_write(&platform, "r015_parallel", 32);
    let trace_path = "target/p1a_gate/r015_parallel/out/trace.json";
    let line = ["build", &source_path, "-compiler_threads", PARALLEL_THREADS, "-compiler_trace", trace_path];
    assert_eq!(cli::run(&arguments(&line), &platform), 0, "nya build of 32 files");
    assert_eq!(executable_output(&platform, &executable_path), (Some(0), PARALLEL_OUTPUT.as_bytes().to_vec()));
    let trace: serde_json::Value =
        serde_json::from_slice(&platform.files.read(Path::new(trace_path)).expect("the trace is written"))
            .expect("the trace is JSON");
    let spans = trace_spans(&trace);
    for stage in ["parse", "codegen"] {
        let probes = stage_probes(stage);
        assert!(
            spans_overlap_on_two_threads(&spans, &probes),
            "two spans of the {stage} stage's probes {probes:?} ran at once on two threads"
        );
    }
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
        seeds_nightly: 100,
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
