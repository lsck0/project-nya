//! Every bench's input as one function, which `benches/compile_frontend.rs`, `benches/compile_frontend_ir.rs` and
//! `tests/checklist.rs` call: a `[stage]` row's `bench = "compile_frontend::<name>"` names `inputs::<name>`. Each runs
//! its stage on a one-thread `ThreadExecutor`.

use std::hint::black_box;
use std::path::Path;
use std::sync::Arc;

use backend::codegen_llvm::{CodegenOptions, modules_generate};
use backend::link::executable_link;
use fuzz::fuzz::Mutator;
use fuzz::generate_ir::{hello_module, module_random};
use harness::jobs::{Executor, ThreadExecutor};
use harness::log::Level;
use harness::sim::{Faults, Platform, Random, Seed, SimulatedClock, SimulatedEnvironment};
use harness::trace::{SessionOptions, session_begin};

pub struct Input {
    pub name: &'static str,
    pub run: fn(),
    /// What one run processes, divan's throughput: lines for a stage over source, IR functions for codegen, whose
    /// input is IR, events, command lines or mutations otherwise.
    #[allow(dead_code, reason = "tests/checklist.rs runs the inputs without their throughput")]
    pub items: u64,
}

pub const INPUTS: &[Input] = &[
    Input { name: "lex", run: lex, items: lines_count(HELLO) + lines_count(&GENERATED) },
    Input { name: "trace_ring", run: trace_ring, items: TRACE_EVENT_COUNT },
    Input { name: "command_parse", run: command_parse, items: COMMAND_LINES.len() as u64 },
    Input { name: "mutate", run: mutate, items: MUTATION_COUNT },
    Input { name: "codegen", run: codegen, items: CODEGEN_FUNCTION_COUNT },
];

const HELLO: &[u8] = include_bytes!("../examples/hello/main.nl");

const fn lines_count(source: &[u8]) -> u64 {
    let mut lines = 0;
    let mut index = 0;
    while index < source.len() {
        if source[index] == b'\n' {
            lines += 1;
        }
        index += 1;
    }
    lines
}

// ---------------------------------------------------------------------------------------------------------------- lex

/// The generated input's body lines, the 1 240 lines the first budgets were measured on, COMPILER_SPEC, Benchmarks
/// and budgets.
const GENERATED_LINES: usize = 1240;
const GENERATED_HEADER: &[u8] = b"scope generated;\n\nconst io := scope \"std/io\";\n\n";
/// The body's lines in turn, each `#` a digit of the line's number, so no two lines are equal.
const GENERATED_TEMPLATES: &[&[u8]] = &[
    b"const value_#### := fn(left: i64, right: i64) -> i64 {\n",
    b"    let sum := left + right * 0x2a - 1_000;\n",
    b"    let text := \"line #### says \\\"hello\\\"\\n\";\n",
    b"    // the comment of line ####, kept as trivia\n",
    b"    if sum >= 3.25e2 && right != left { io.print_line(text); };\n",
    b"    return sum % 7 + 'c' as i64;\n",
    b"};\n",
    b"\n",
];
const PLACEHOLDER: u8 = b'#';
const PLACEHOLDER_DIGITS: [usize; 4] = [1000, 100, 10, 1];

const fn generated_length() -> usize {
    let mut length = GENERATED_HEADER.len();
    let mut line = 0;
    while line < GENERATED_LINES {
        length += GENERATED_TEMPLATES[line % GENERATED_TEMPLATES.len()].len();
        line += 1;
    }
    length
}

const fn generated() -> [u8; generated_length()] {
    let mut bytes = [0; generated_length()];
    let mut position = 0;
    while position < GENERATED_HEADER.len() {
        bytes[position] = GENERATED_HEADER[position];
        position += 1;
    }
    let mut line = 0;
    while line < GENERATED_LINES {
        let template = GENERATED_TEMPLATES[line % GENERATED_TEMPLATES.len()];
        let mut index = 0;
        let mut digit = 0;
        while index < template.len() {
            bytes[position] = if template[index] == PLACEHOLDER {
                digit += 1;
                b'0' + (line / PLACEHOLDER_DIGITS[digit - 1] % 10) as u8
            } else {
                template[index]
            };
            position += 1;
            index += 1;
        }
        line += 1;
    }
    bytes
}

static GENERATED: [u8; generated_length()] = generated();

/// Lexes hello and the generated input.
pub fn lex() {
    ThreadExecutor::new(1).run(Box::new(|_| {
        black_box(frontend::syntax::lex(black_box(HELLO)));
        black_box(frontend::syntax::lex(black_box(&GENERATED)));
    }));
}

// --------------------------------------------------------------------------------------------------------- trace_ring

/// One span is two events, its begin and its end.
const TRACE_EVENT_COUNT: u64 = 1_000_000;

/// Records one million probe events into a session's ring.
pub fn trace_ring() {
    ThreadExecutor::new(1).run(Box::new(|_| {
        let session = session_begin(SessionOptions {
            clock: Arc::new(SimulatedClock::new()),
            fault_probe: None,
            log_level: Level::Info,
        });
        for index in 0..TRACE_EVENT_COUNT / 2 {
            let _span = harness::probe!("bench.trace_ring", black_box(index));
        }
        black_box(session.end());
    }));
}

// ------------------------------------------------------------------------------------------------------ command_parse

/// Every command line of R-001, each with the operands its row takes.
const COMMAND_LINES: &[&[&str]] = &[
    &["build", "/project/main.nl"],
    &["run", "/project/main.nl"],
    &["watch", "/project/main.nl"],
    &["check", "/project/main.nl"],
    &["format", "/project/main.nl"],
    &["doc"],
    &["lsp"],
    &["version"],
    &["version", "+skill"],
    &["test", "-only", "main.add"],
    &["fuzz", "-only", "main.parse"],
    &["bench", "-match", "lex"],
    &["explain", "N0001"],
    &["fix"],
    &["query", "symbols", "main"],
    &["eval", "1", "-in", "/project/main.nl"],
    &["mcp"],
    &["update", "github.com/lsck0/sdl"],
    &["bind", "/project/sdl.h"],
    &["debug"],
    &["crash", "/project/report.json"],
    &["develop"],
];

/// Parses every R-001 command line through the command table alone, `cli::commands::parse`.
pub fn command_parse() {
    let lines: Vec<Vec<String>> =
        COMMAND_LINES.iter().map(|line| line.iter().map(|word| (*word).to_owned()).collect()).collect();
    let environment = SimulatedEnvironment::new(Vec::new(), Vec::new(), 1);
    ThreadExecutor::new(1).run(Box::new(move |_| {
        for line in &lines {
            black_box(cli::commands::parse(black_box(line), &environment).is_ok());
        }
    }));
}

// ------------------------------------------------------------------------------------------------------------- mutate

const MUTATION_BATCHES: u64 = 16;
const MUTATION_BATCH_INPUTS: u64 = 4096;
const MUTATION_COUNT: u64 = MUTATION_BATCHES * MUTATION_BATCH_INPUTS;
const MUTATION_SEED: Seed = Seed(0x6265_6e63);

/// Mutations of hello in batches, each input lexed by the lex target called directly: the watchdog of
/// `fuzz::fuzz::mutation_run` wakes as the scheduler lets it, so its instructions are no count to gate.
pub fn mutate() {
    ThreadExecutor::new(1).run(Box::new(|_| {
        let corpus = vec![HELLO.to_vec()];
        let mut mutator = Mutator::new(MUTATION_SEED, &corpus);
        for _ in 0..MUTATION_BATCHES {
            let batch = mutator.batch(MUTATION_BATCH_INPUTS as usize);
            for index in 0..MUTATION_BATCH_INPUTS as usize {
                fuzz::targets::lex(black_box(batch.input(index)));
            }
        }
    }));
}

// ------------------------------------------------------------------------------------------------------------ codegen

const CODEGEN_SEED: Seed = Seed(0x636f_6465);
const CODEGEN_MODULES: u64 = 8;
const CODEGEN_MODULE_FUNCTIONS: u64 = 16;
/// Hello's two functions and the generated modules'.
const CODEGEN_FUNCTION_COUNT: u64 = 2 + CODEGEN_MODULES * CODEGEN_MODULE_FUNCTIONS;
const CODEGEN_OBJECT_DIRECTORY: &str = "/bench/out/objects";
const CODEGEN_EXECUTABLE_PATH: &str = "/bench/out/bin/main";

/// Hello's IR and a seeded corpus of generated modules through `modules_generate`, then the link on the simulated
/// platform, whose `Processes` refuses `cc`, so the count holds the objects written and never a linker's run. The
/// input is IR built without the frontend, so the count measures codegen alone.
pub fn codegen() {
    let mut random = Random::from_seed(CODEGEN_SEED);
    let mut modules = vec![Arc::new(hello_module())];
    for index in 0..CODEGEN_MODULES {
        modules.push(Arc::new(module_random(&mut random, &format!("generated{index}"), CODEGEN_MODULE_FUNCTIONS)));
    }
    let options = CodegenOptions::host();
    let platform = Platform::simulated(CODEGEN_SEED, Faults::NONE);
    let executor = ThreadExecutor::new(1);
    let objects: Vec<_> = modules_generate(&executor, black_box(modules), &options)
        .into_iter()
        .map(|result| result.unwrap_or_else(|error| panic!("the codegen input generates: {error}")))
        .collect();
    let linked = executable_link(
        &platform,
        black_box(&objects),
        Path::new(CODEGEN_OBJECT_DIRECTORY),
        Path::new(CODEGEN_EXECUTABLE_PATH),
    );
    black_box(linked.is_err());
}
