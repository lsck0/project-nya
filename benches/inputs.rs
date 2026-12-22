//! Every bench's input as one function, which `benches/compile_frontend.rs`, `benches/compile_frontend_ir.rs` and
//! `tests/checklist.rs` call: a `[stage]` row's `bench = "compile_frontend::<name>"` names `inputs::<name>`. Each runs
//! its stage on a one-thread `ThreadExecutor`.

use std::hint::black_box;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use backend::codegen_llvm::{CodegenOptions, modules_generate};
use backend::link::executable_link;
use frontend::diagnostic::{
    Applicability, Code, Diagnostic, FileId, LineIndex, SourceView, Span, render_human, render_terminal,
};
use fuzz::fuzz::Mutator;
use fuzz::generate_ir::{hello_module, module_random};
use harness::intern::NameInterner;
use harness::jobs::{Executor, ThreadExecutor};
use harness::log::Level;
use harness::sim::{Faults, Platform, Random, Seed, SimulatedClock, SimulatedEnvironment};
use harness::trace::{SessionOptions, session_begin};

pub struct Input {
    pub name: &'static str,
    pub run: fn(),
    /// Builds what `run` reads but does not count, called before it is measured.
    #[allow(dead_code, reason = "tests/checklist.rs runs the inputs unprepared, each building what it reads on use")]
    pub prepare: Option<fn()>,
    /// What one run processes, divan's throughput: lines for a stage over source, IR functions for codegen, whose
    /// input is IR, events, command lines, mutations or names otherwise.
    #[allow(dead_code, reason = "benches/compile_frontend_ir.rs runs the inputs without their throughput")]
    pub items: u64,
}

pub const INPUTS: &[Input] = &[
    Input { name: "lex", run: lex, prepare: None, items: lines_count(HELLO) + lines_count(&GENERATED) },
    Input { name: "trace_ring", run: trace_ring, prepare: None, items: TRACE_EVENT_COUNT },
    Input { name: "command_parse", run: command_parse, prepare: None, items: COMMAND_LINES.len() as u64 },
    Input { name: "mutate", run: mutate, prepare: None, items: MUTATION_COUNT },
    Input { name: "codegen", run: codegen, prepare: None, items: CODEGEN_FUNCTION_COUNT },
    Input { name: "render", run: render, prepare: None, items: RENDER_DIAGNOSTICS },
    Input { name: "intern", run: intern, prepare: Some(intern_prepare), items: INTERN_DRAW_COUNT },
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

// ------------------------------------------------------------------------------------------------------------- render

/// The diagnostics of R-140's renderer clause, 10k in under 10 ms.
const RENDER_DIAGNOSTICS: u64 = 10_000;
const RENDER_MAIN: &[u8] = b"scope main;\n\nconst report := scope \"report\";\n\nconst main := fn() {\n    let count := report.shuot(\"hello\");\n};\n";
const RENDER_REPORT: &[u8] = b"scope report;\n\npub const shout := fn(text: String) -> u32 {\n    return 1;\n};\n";

/// The byte offset of the first `needle` in `source`.
fn render_offset(source: &[u8], needle: &[u8]) -> u32 {
    let offset = source.windows(needle.len()).position(|window| window == needle);
    u32::try_from(offset.unwrap_or_else(|| panic!("the render input holds its needle"))).unwrap_or(u32::MAX)
}

/// Renders 10k diagnostics, each a primary span, a secondary one in another file, a note and a help heading a
/// `certain` edit, in the human form plain and for a terminal, R-140; the diagnostics are built before the count's
/// loop.
pub fn render() {
    let name = render_offset(RENDER_MAIN, b"shuot");
    let declared = render_offset(RENDER_REPORT, b"shout");
    let diagnostics: Vec<Diagnostic> = (0..RENDER_DIAGNOSTICS)
        .map(|index| {
            Diagnostic::error(Code::MissingScopeLine, format!("diagnostic {index} of the renderer's budget"))
                .with_primary(Span::new(FileId(0), name, name + 5), "not found in `report`")
                .with_secondary(Span::new(FileId(1), declared, declared + 5), "a function of a close name")
                .with_note("candidates:\n    report.shout: fn(text: String) -> u32")
                .with_help("use the closest name")
                .with_edit(Applicability::Certain, Span::new(FileId(0), name, name + 5), "shout")
        })
        .collect();
    ThreadExecutor::new(1).run(Box::new(move |_| {
        let main_lines = LineIndex::new(RENDER_MAIN);
        let report_lines = LineIndex::new(RENDER_REPORT);
        let files = [
            SourceView { path: "/project/main.nl", source: RENDER_MAIN, lines: &main_lines },
            SourceView { path: "/project/report.nl", source: RENDER_REPORT, lines: &report_lines },
        ];
        for diagnostic in &diagnostics {
            black_box(render_human(black_box(diagnostic), &files));
            black_box(render_terminal(black_box(diagnostic), &files));
        }
    }));
}

// ------------------------------------------------------------------------------------------------------------- intern

const INTERN_VOCABULARY_SIZE: u64 = 4096;
const INTERN_DRAW_COUNT: u64 = 65_536;
const INTERN_SEED: Seed = Seed(0x696e_7465);

/// The names `intern` interns, built once per process and outside what it counts: a vocabulary of names of 1 to 16
/// letters and a `_<index>` keeping them distinct, and `INTERN_DRAW_COUNT` seeded draws from it, half of them from its
/// first tenth, as identifiers repeat in source.
struct InternStream {
    vocabulary: Vec<String>,
    draws: Vec<u32>,
}

static INTERN_STREAM: LazyLock<InternStream> = LazyLock::new(|| {
    let mut random = Random::from_seed(INTERN_SEED);
    let vocabulary: Vec<String> = (0..INTERN_VOCABULARY_SIZE)
        .map(|index| {
            let stem: String = (0..=random.below(16)).map(|_| char::from(b'a' + random.below(26) as u8)).collect();
            format!("{stem}_{index}")
        })
        .collect();
    let common = INTERN_VOCABULARY_SIZE / 10;
    let draws = (0..INTERN_DRAW_COUNT)
        .map(|_| {
            let bound = if random.below(2) == 0 { common } else { INTERN_VOCABULARY_SIZE };
            random.below(bound) as u32
        })
        .collect();
    InternStream { vocabulary, draws }
});

fn intern_prepare() {
    LazyLock::force(&INTERN_STREAM);
}

/// Interns the seeded draws into a fresh interner, reading each id's name back.
pub fn intern() {
    let stream: &'static InternStream = &INTERN_STREAM;
    ThreadExecutor::new(1).run(Box::new(move |_| {
        let interner = NameInterner::new();
        for &draw in &stream.draws {
            let id = interner.intern(black_box(&stream.vocabulary[draw as usize]));
            black_box(interner.name(id));
        }
    }));
}
