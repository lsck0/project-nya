//! Every bench's input as one function, which `benches/compile_frontend.rs`, `benches/compile_frontend_ir.rs` and
//! `tests/checklist.rs` call: a `[stage]` row's `bench = "compile_frontend::<name>"` names `inputs::<name>`. Each runs
//! its stage on a one-thread `ThreadExecutor`. `tests/lsp/` builds its sessions' projects with the functions here, so
//! a test and the bench it gates share one project.

use std::any::Any;
use std::collections::BTreeSet;
use std::hint::black_box;
use std::path::Path;
use std::sync::{Arc, LazyLock};

use backend::bind::header_bind;
use backend::codegen_llvm::{CodegenOptions, SharingWalk, modules_generate};
use backend::codegen_spirv::{Form, Shader, shaders_generate};
use backend::ir::{IrFunction, Module, module_verify};
use backend::link::{Libraries, executable_link};
use backend::lower;
use cli::LanguageServer;
use frontend::check::{CheckedBody, Expression, Pattern, Statement, Target, Type};
use frontend::check_ahead::program_check_ahead;
use frontend::database::{Database, DeclarationKind, Instance, SourceText};
use frontend::diagnostic::{
    Applicability, Code, Diagnostic, FileId, LineIndex, SourceView, Span, render_human, render_terminal,
};
use frontend::interpret::{Limits, evaluate};
use frontend::lang::{Operation, Scalar};
use frontend::outline::{OutlineEntry, outline_read};
use frontend::syntax::lex as tokens_read;
use fuzz::checkout::std_reached;
use fuzz::fuzz::Mutator;
use fuzz::generate::{GenerateOptions, program_generate, program_replay};
use fuzz::generate_body::{Rows, Written, database_of, declared};
use fuzz::generate_ir::{hello_module, module_halves, module_random};
use fuzz::generate_shader::{DEPTH_MAX, image_fragment, image_vertex, shader_random};
use fuzz::session::Script;
use harness::intern::{NameInterner, TypeId, TypePool};
use harness::jobs::{BatchItems, Claims, Executor, SimulatedExecutor, ThreadExecutor, batch_run};
use harness::log::Level;
use harness::memory::{KeptStore, Life, Memory, OwnedColumn, Rows as KeptRows, Unlimited, scratch_with};
use harness::sim::{Faults, Platform, Random, Seed, SimulatedClock, SimulatedEnvironment};
use harness::trace::{SessionOptions, session_begin};
use lsp_server::{Message, Notification, Request, RequestId};
use serde_json::{Value, json};

#[path = "board_program.rs"]
mod board_program;

/// The part of an input a bench counts and times, left by the input's preparation, which it neither counts nor times.
/// It returns what it kept alive, which the bench drops outside the count and the time.
pub type Measured = Box<dyn FnOnce() -> Kept>;
/// What a measured part leaves to drop, `()` for one that keeps nothing.
pub type Kept = Box<dyn Any>;

pub struct Input {
    pub name: &'static str,
    /// The whole input, its preparation included, as `tests/checklist.rs` runs it.
    pub run: fn(),
    /// The input's preparation, for an input whose bench counts only a part of `run`; `None` counts all of it.
    #[allow(dead_code, reason = "tests/checklist.rs runs the inputs whole")]
    pub prepare: Option<fn() -> Measured>,
    /// What one run processes, divan's throughput: lines for a stage over source, IR functions for codegen, whose
    /// input is IR, events, command lines, mutations, programs or names otherwise.
    #[allow(dead_code, reason = "benches/compile_frontend_ir.rs runs the inputs without their throughput")]
    pub items: u64,
}

pub const INPUTS: &[Input] = &[
    Input { name: "lex", run: lex, prepare: None, items: lines_count(HELLO) + lines_count(&GENERATED) },
    Input { name: "parse", run: parse, prepare: None, items: lines_count(HELLO) + lines_count(&PROGRAM) },
    Input { name: "format", run: format, prepare: None, items: lines_count(HELLO) + lines_count(&PROGRAM) },
    Input { name: "trace_ring", run: trace_ring, prepare: None, items: TRACE_EVENT_COUNT },
    Input { name: "batch", run: batch, prepare: None, items: BATCH_ITEM_COUNT as u64 },
    Input { name: "command_parse", run: command_parse, prepare: None, items: COMMAND_LINES.len() as u64 },
    Input { name: "mutate", run: mutate, prepare: None, items: MUTATION_COUNT },
    Input { name: "codegen", run: codegen, prepare: None, items: CODEGEN_FUNCTION_COUNT },
    Input {
        name: "codegen_sharing",
        run: codegen_sharing,
        prepare: Some(codegen_sharing_prepare),
        items: CODEGEN_SHARING_FUNCTION_COUNT,
    },
    Input { name: "shader", run: shader, prepare: None, items: SHADER_COUNT + 2 },
    Input { name: "bind", run: bind, prepare: Some(bind_prepare), items: BIND_DECLARATIONS },
    Input { name: "render", run: render, prepare: None, items: RENDER_DIAGNOSTICS },
    Input { name: "intern", run: intern, prepare: Some(intern_prepare), items: INTERN_DRAW_COUNT },
    Input { name: "type_intern", run: type_intern, prepare: None, items: TYPE_DRAW_COUNT },
    Input { name: "memory_push", run: memory_push, prepare: None, items: MEMORY_PUSHES },
    Input { name: "memory_owned", run: memory_owned, prepare: None, items: MEMORY_PUSHES },
    Input { name: "memory_push_vec", run: memory_push_vec, prepare: None, items: MEMORY_PUSHES },
    Input { name: "memory_scope", run: memory_scope, prepare: None, items: MEMORY_SCOPES },
    Input { name: "memory_append", run: memory_append, prepare: Some(memory_append_prepare), items: MEMORY_ANSWERS },
    Input {
        name: "memory_append_box",
        run: memory_append_box,
        prepare: Some(memory_append_box_prepare),
        items: MEMORY_ANSWERS,
    },
    Input {
        name: "language_server_edit",
        run: language_server_edit,
        prepare: Some(language_server_edit_prepare),
        items: (CORPUS_FILES * CORPUS_FUNCTIONS * FUNCTION_LINES) as u64,
    },
    Input {
        name: "language_server",
        run: language_server,
        prepare: None,
        items: SERVER_EDITS * (lines_count(HELLO) + STD_LINES),
    },
    Input {
        name: "language_server_place",
        run: language_server_place,
        prepare: None,
        items: lines_count(HELLO) + STD_LINES,
    },
    Input { name: "editor", run: editor, prepare: None, items: lines_count(HELLO) + STD_LINES },
    Input { name: "generate", run: generate, prepare: None, items: GENERATED_PROGRAMS },
    Input { name: "load", run: load, prepare: None, items: lines_count(HELLO) + lines_count(&GENERATED) },
    Input { name: "fold", run: fold, prepare: Some(fold_prepare), items: lines_count(&CHAINS) },
    Input {
        name: "precedence_table",
        run: precedence_table,
        prepare: Some(precedence_table_prepare),
        items: STD_CORE_LINES,
    },
    Input { name: "expand", run: expand, prepare: Some(expand_prepare), items: lines_count(&FORMS) },
    Input {
        name: "expand_nested",
        run: expand_nested,
        prepare: Some(expand_nested_prepare),
        items: lines_count(&NESTED_FORMS),
    },
    Input { name: "check", run: check, prepare: None, items: lines_count(HELLO) + STD_LINES },
    Input {
        name: "names",
        run: names,
        prepare: None,
        items: lines_count(NAMES_ROOT) + lines_count(NAMES_SHAPES) + NAMES_RING,
    },
    Input {
        name: "check_program",
        run: check_program,
        prepare: Some(check_program_prepare),
        items: BOARD_FILES as u64 * BOARD_FILE_LINES,
    },
    Input {
        name: "check_ahead",
        run: check_ahead,
        prepare: Some(check_ahead_prepare),
        items: LOWERED_FILES as u64 * BOARD_FILE_LINES,
    },
    Input {
        name: "lower_hash",
        run: lower_hash,
        prepare: Some(lower_hash_prepare),
        items: LOWERED_FILES as u64 * BOARD_FILE_LINES,
    },
    Input { name: "lower", run: lower, prepare: Some(lower_prepare), items: LOWERED_FILES as u64 * BOARD_FILE_LINES },
    Input { name: "ir", run: ir, prepare: Some(ir_prepare), items: LOWERED_FILES as u64 * BOARD_FILE_FUNCTIONS },
    Input { name: "check_literal", run: check_literal, prepare: None, items: LITERAL_FIELD_COUNT },
    Input { name: "query", run: query, prepare: None, items: lines_count(HELLO) + STD_LINES },
    Input { name: "names_layers", run: names_layers, prepare: None, items: NAMES_LAYERS * NAMES_LAYER },
    Input { name: "interpret", run: interpret, prepare: None, items: INTERPRET_STEPS },
    Input { name: "outline", run: outline, prepare: Some(outline_prepare), items: STD_CORE_LINES },
    Input {
        name: "check_grown_std",
        run: check_grown_std,
        prepare: Some(check_grown_std_prepare),
        items: lines_count(HELLO),
    },
    Input {
        name: "constants",
        run: constants,
        prepare: Some(constants_prepare),
        items: CONSTANT_ROUNDS * ROUND_CONSTANTS,
    },
];

/// What a bench counts and times of `input`: the part its preparation leaves, or the whole run.
#[allow(dead_code, reason = "tests/checklist.rs runs the inputs whole")]
pub fn measured(input: &Input) -> Measured {
    match input.prepare {
        Some(prepare) => prepare(),
        None => {
            let run = input.run;
            Box::new(move || {
                run();
                Box::new(())
            })
        }
    }
}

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

/// A generated input: its header, then `lines` body lines taken from the templates in turn, each `#` a digit of the
/// line's number, so no two lines are equal.
struct Generated {
    header: &'static [u8],
    templates: &'static [&'static [u8]],
    lines: usize,
}

/// The lexer's input, the 1 240 body lines the first budgets were measured on, COMPILER_SPEC, Benchmarks and budgets.
const LEX_INPUT: Generated = Generated {
    header: b"scope generated;\n\nconst io := scope \"std/io\";\n\n",
    templates: &[
        b"const value_#### := fn(left: i64, right: i64) -> i64 {\n",
        b"    let sum := left + right * 0x2a - 1_000;\n",
        b"    let text := \"line #### says \\\"hello\\\"\\n\";\n",
        b"    // the comment of line ####, kept as trivia\n",
        b"    if sum >= 3.25e2 && right != left { io.println(text); };\n",
        b"    return sum % 7 + 'c' as i64;\n",
        b"};\n",
        b"\n",
    ],
    lines: 1240,
};

/// The parser's and the formatter's input, a valid program of 2 479 body lines ending in a declaration's `};`,
/// formatted as `nya format` writes it.
const PROGRAM_INPUT: Generated = Generated {
    header: b"scope generated;\n\nconst io := scope \"std/io\";\n\n",
    templates: &[
        b"const value_#### := fn(left: i64, right: i64) -> i64 {\n",
        b"    let sum := left + right * 0x2A - 1_000;\n",
        b"    let text := \"line #### says \\\"hello\\\"\\n\";\n",
        b"    // the comment of line ####, kept as trivia\n",
        b"    if sum >= 3.25e2 and right != left { io.println(text); }\n",
        b"    return sum % 7 + i64.('c') |> clamp(0, 9_999);\n",
        b"};\n",
        b"\n",
    ],
    lines: 2479,
};

/// The fold's input, chains of every group `language/core` declares an operator in, each folding clean.
const CHAIN_INPUT: Generated = Generated {
    header: b"scope generated;\n\n",
    templates: &[
        b"const value_#### := fn(left: u64, right: u64) -> b8 {\n",
        b"    let sum := left + right * 0x2A - 1_000 / left;\n",
        b"    let bits := (left & right ^ sum | 1####) + left * left * right;\n",
        b"    let same := sum - 1 < right + 2 * left == bits <= sum;\n",
        b"    return left % 1####;\n",
        b"};\n",
        b"\n",
    ],
    lines: 2_100,
};

/// The expansion's input, a program of 1 200 body lines whose functions hold a form of each kind of `language/core`.
const FORMS_INPUT: Generated = Generated {
    header: b"scope main;\n\n",
    templates: &[
        b"const value_#### := fn(count: u32, ready: b8) -> u32 {\n",
        b"    let mut total := count;\n",
        b"    for index in 0..count {\n",
        b"        if index == 1#### and ready { continue; } else if not ready { break index; }\n",
        b"        while total > index limit iterations 1#### { total = total - 1; }\n",
        b"        if let .some(level) := found(index) and level > 1#### { total = total + level; }\n",
        b"    }\n",
        b"    let .some(last) := found(total) else { return 1####; };\n",
        b"    let far := last > 1#### or total < last;\n",
        b"    return if far { last } else { total };\n",
        b"};\n",
        b"\n",
    ],
    lines: 1200,
};

/// The expansion's second input, 1 209 body lines whose functions each also hold a form of the program's own, whose
/// quote holds forms.
const NESTED_FORMS_INPUT: Generated = Generated {
    header: b"scope main;\n\n\
        const meta := scope \"std/meta\";\n\n\
        const (unless _ {_}) := fn(condition: b8, $body: meta.Code) -> meta.Code {\n\
        \x20   return quote { if not $condition { $body } };\n\
        };\n\n",
    templates: &[
        b"const value_#### := fn(count: u32, ready: b8) -> u32 {\n",
        b"    let mut total := count;\n",
        b"    for index in 0..count {\n",
        b"        if index == 1#### and ready { continue; } else if not ready { break index; }\n",
        b"        while total > index limit iterations 1#### { total = total - 1; }\n",
        b"        unless total < 1#### { total = total - 1; }\n",
        b"        if let .some(level) := found(index) and level > 1#### { total = total + level; }\n",
        b"    }\n",
        b"    let .some(last) := found(total) else { return 1####; };\n",
        b"    let far := last > 1#### or total < last;\n",
        b"    return if far { last } else { total };\n",
        b"};\n",
        b"\n",
    ],
    lines: 1209,
};
const PLACEHOLDER: u8 = b'#';
const PLACEHOLDER_DIGITS: [usize; 4] = [1000, 100, 10, 1];

const fn generated_length(input: &Generated) -> usize {
    let mut length = input.header.len();
    let mut line = 0;
    while line < input.lines {
        length += input.templates[line % input.templates.len()].len();
        line += 1;
    }
    length
}

const fn generated<const LENGTH: usize>(input: &Generated) -> [u8; LENGTH] {
    let mut bytes = [0; LENGTH];
    let mut position = 0;
    while position < input.header.len() {
        bytes[position] = input.header[position];
        position += 1;
    }
    let mut line = 0;
    while line < input.lines {
        let template = input.templates[line % input.templates.len()];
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

static GENERATED: [u8; generated_length(&LEX_INPUT)] = generated(&LEX_INPUT);
static PROGRAM: [u8; generated_length(&PROGRAM_INPUT)] = generated(&PROGRAM_INPUT);
static FORMS: [u8; generated_length(&FORMS_INPUT)] = generated(&FORMS_INPUT);
static NESTED_FORMS: [u8; generated_length(&NESTED_FORMS_INPUT)] = generated(&NESTED_FORMS_INPUT);

/// Lexes hello and the generated input.
pub fn lex() {
    ThreadExecutor::new(1).run(Box::new(|_| {
        black_box(frontend::syntax::lex(black_box(HELLO)));
        black_box(frontend::syntax::lex(black_box(&GENERATED)));
    }));
}

// -------------------------------------------------------------------------------------------------------------- parse

/// Parses hello, `examples/hello/main.nl`, and the generated program, each without a diagnostic under its file's stem.
pub fn parse() {
    ThreadExecutor::new(1).run(Box::new(|_| {
        for (source, stem) in [(HELLO, "main"), (&PROGRAM[..], "generated")] {
            let tree = frontend::syntax::parse(black_box(source), FileId(0), stem);
            if !tree.diagnostics.is_empty() {
                panic!("the parse input reports {:?}", tree.diagnostics);
            }
            black_box(tree);
        }
    }));
}

// ------------------------------------------------------------------------------------------------------------- format

/// Formats hello and the generated program, each to itself.
pub fn format() {
    ThreadExecutor::new(1).run(Box::new(|_| {
        for (source, stem) in [(HELLO, "main"), (&PROGRAM[..], "generated")] {
            match frontend::format::format(black_box(source), FileId(0), stem) {
                Ok(output) if output == source => {
                    black_box(output);
                }
                Ok(_) => panic!("the format input is not formatted as `nya format` writes it"),
                Err(refusal) => panic!("the format input is refused: {refusal}"),
            }
        }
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

// -------------------------------------------------------------------------------------------------------------- batch

const BATCH_ITEM_COUNT: u32 = 100_000;
/// The items a range of a batch holds where nothing was measured for its stage.
const BATCH_GRAIN: u32 = 64;

/// Hands out one hundred thousand items that do nothing and reads their outputs back: what a batch itself costs.
pub fn batch() {
    let executor = ThreadExecutor::new(1);
    let items = BatchItems::stateless(BATCH_ITEM_COUNT, BATCH_GRAIN);
    let work = |(): (), claims: &mut Claims<'_, u32>| {
        while let Some(range) = claims.next_range() {
            for index in range {
                claims.item(index, || black_box(index));
            }
        }
    };
    black_box(batch_run(&executor, items, work).outputs_or_resume().count());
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
    &["develop", "lex", "-lines", "100", "-seed", "1"],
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

/// A corpus that holds the IR instructions asked for and not those its seed happens to give.
struct IrCorpus {
    seed: Seed,
    rows: usize,
    unit_size_max: u32,
}

impl IrCorpus {
    /// Draws units until `rows` is full. A unit past the rows left is dropped and halves the size of the next, so the
    /// smallest units fill what the large ones leave.
    fn units_draw<Unit, Draw, Functions>(&self, mut unit_draw: Draw, unit_functions: Functions) -> Vec<Unit>
    where
        Draw: FnMut(&mut Random, usize, u32) -> Unit,
        Functions: Fn(&Unit) -> &[IrFunction],
    {
        let mut random = Random::from_seed(self.seed);
        let mut units = Vec::new();
        let mut rows_left = self.rows;
        let mut unit_size = self.unit_size_max;
        while unit_size > 0 {
            let unit = unit_draw(&mut random, units.len(), unit_size);
            random.step_next();
            let unit_rows: usize = unit_functions(&unit).iter().map(|function| function.instructions.len()).sum();
            if unit_rows > rows_left {
                unit_size /= 2;
                continue;
            }
            rows_left -= unit_rows;
            units.push(unit);
        }
        units
    }
}

const CODEGEN_SEED: Seed = Seed(0x636f_6465);
const CODEGEN_ROWS: usize = 5_472;
const CODEGEN_MODULE_FUNCTIONS: u32 = 16;
/// Hello's two functions and the generated modules'.
const CODEGEN_FUNCTION_COUNT: u64 = 2 + 126;
const CODEGEN_OBJECT_DIRECTORY: &str = "/bench/out/objects";
const CODEGEN_EXECUTABLE_PATH: &str = "/bench/out/bin/main";

/// Hello's IR and a seeded corpus of generated modules through `modules_generate`, then the link on the simulated
/// platform, whose `Processes` refuses `cc`, so the count holds the objects written and never a linker's run. The
/// input is IR built without the frontend, so the count measures codegen alone.
pub fn codegen() {
    let mut modules = vec![Arc::new(hello_module())];
    modules.extend(codegen_modules(CODEGEN_ROWS).into_iter().map(Arc::new));
    let functions: usize = modules.iter().map(|module| module.functions.len()).sum();
    assert_eq!(functions as u64, CODEGEN_FUNCTION_COUNT, "the functions the bench counts");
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
        &Libraries::default(),
        Path::new(CODEGEN_OBJECT_DIRECTORY),
        Path::new(CODEGEN_EXECUTABLE_PATH),
    );
    black_box(linked.is_err());
}

/// Generated modules of `rows` instructions together.
fn codegen_modules(rows: usize) -> Vec<Module> {
    IrCorpus { seed: CODEGEN_SEED, rows, unit_size_max: CODEGEN_MODULE_FUNCTIONS }.units_draw(
        |random, index, functions| module_random(random, &format!("generated{index}"), u64::from(functions)),
        |module| &module.functions,
    )
}

const CODEGEN_SHARING_ROWS: usize = 21_567;
const CODEGEN_SHARING_FUNCTION_COUNT: u64 = 497;
/// The modules `codegen_sharing` generates as `release` does beside the walk.
const CODEGEN_RELEASE_MODULES: usize = 2;

/// Each module split into two files whose halves call each other.
fn codegen_halves(modules: &[Module]) -> Vec<Arc<Module>> {
    modules.iter().flat_map(module_halves).collect()
}

/// Builds and verifies the files outside the count, leaving the walk that finds what they share in `release`, without
/// LLVM, whose `-O2` would hide it.
fn codegen_sharing_prepare() -> Measured {
    let options = CodegenOptions::release();
    let files = codegen_halves(&codegen_modules(CODEGEN_SHARING_ROWS));
    let functions: usize = files.iter().map(|file| file.functions.len()).sum();
    assert_eq!(functions as u64, CODEGEN_SHARING_FUNCTION_COUNT, "the functions the bench counts");
    let walk = SharingWalk::new(files, &options).expect("the generated IR verifies");
    Box::new(move || {
        let copies = walk.copies(&ThreadExecutor::new(1), &options);
        assert!(black_box(copies).is_ok_and(|copies| copies > 0), "the files share functions");
        Box::new(walk)
    })
}

/// The walk, then two of the modules generated as `release` does.
pub fn codegen_sharing() {
    drop(codegen_sharing_prepare()());
    let files = codegen_halves(&codegen_modules(CODEGEN_SHARING_ROWS)[..CODEGEN_RELEASE_MODULES]);
    let objects = modules_generate(&ThreadExecutor::new(1), files, &CodegenOptions::release());
    assert!(black_box(objects).iter().all(Result::is_ok), "the generated modules generate");
}

// ------------------------------------------------------------------------------------------------------------- shader

const SHADER_SEED: Seed = Seed(0x7368_6164);
const SHADER_ROWS: usize = 109_420;
const SHADER_COUNT: u64 = 28;

/// Generated compute entries of `SHADER_ROWS` instructions together, every second one with traps.
fn shaders_random() -> Vec<Shader> {
    IrCorpus { seed: SHADER_SEED, rows: SHADER_ROWS, unit_size_max: DEPTH_MAX }.units_draw(
        |random, index, depth| shader_random(random, "generated", index % 2 == 1, depth),
        |shader| &shader.module.functions,
    )
}

/// The two shaders that draw an image and a seeded corpus of generated compute entries, half of them with
/// traps, through `shaders_generate`. The input is IR built without the frontend, so the count measures the SPIR-V
/// back end and the generator alone.
pub fn shader() {
    let mut shaders = vec![Arc::new(image_vertex()), Arc::new(image_fragment())];
    shaders.extend(shaders_random().into_iter().map(Arc::new));
    assert_eq!(shaders.len() as u64, 2 + SHADER_COUNT, "the shaders the bench counts");
    for result in shaders_generate(&ThreadExecutor::new(1), black_box(shaders), Form::Combined) {
        black_box(result.unwrap_or_else(|error| panic!("the shader input compiles: {error}")));
    }
}
// --------------------------------------------------------------------------------------------------------------- bind

/// The records and functions of `bind`'s header.
const BIND_DECLARATIONS: u64 = 400;
const BIND_HEADER_PATH: &str = "/project/bench.h";

/// A header of records, each holding the one before and named by a function, a macro of each kind among them.
fn bind_header() -> String {
    let mut header = String::from("#define BENCH_LIMIT 16\n#define BENCH_TWICE(x) ((x) * 2)\n");
    for index in 0..BIND_DECLARATIONS / 2 {
        let held = index.checked_sub(1).map_or("int first".to_owned(), |held| format!("Record{held} *next"));
        header.push_str(&format!(
            "typedef struct Record{index} {{ {held}; char name[16]; unsigned int low : 3; long count; }} Record{index};\n\
             int record{index}_read(const Record{index} *record, unsigned long mask);\n"
        ));
    }
    header
}

/// Writes the header outside the count, leaving the bind to measure.
fn bind_prepare() -> Measured {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let path = Path::new(BIND_HEADER_PATH);
    platform.files.write(path, bind_header().as_bytes()).unwrap_or_else(|error| panic!("the header writes: {error}"));
    Box::new(move || {
        let binding = header_bind(&platform, &ThreadExecutor::new(1), path);
        Box::new(black_box(binding.unwrap_or_else(|error| panic!("the header binds: {error}"))))
    })
}

/// Binds the header for every target of R-012, clang's reading of it counted too.
pub fn bind() {
    bind_prepare()();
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

/// Builds the seeded draws outside the count, leaving the interning to measure.
fn intern_prepare() -> Measured {
    LazyLock::force(&INTERN_STREAM);
    Box::new(|| {
        intern();
        Box::new(())
    })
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

// ---------------------------------------------------------------------------------------------------------- type pool

const TYPE_DRAW_COUNT: u64 = 65_536;
const TYPE_LEAF_COUNT: u64 = 256;

/// A key of a type's shape: a leaf, or a pointer or function over earlier types.
#[derive(PartialEq, Eq, Hash)]
enum TypeShape {
    Leaf(u32),
    Pointer(TypeId),
    Function([TypeId; 2]),
}

/// Interns a seeded stream of type keys into a fresh pool, half of them leaves, reading each id's key back.
pub fn type_intern() {
    ThreadExecutor::new(1).run(Box::new(move |_| {
        let mut random = Random::from_seed(INTERN_SEED);
        let pool = TypePool::new((0..TYPE_LEAF_COUNT as u32).map(TypeShape::Leaf));
        for _ in 0..TYPE_DRAW_COUNT {
            let mut earlier = || TypeId(random.below(TYPE_LEAF_COUNT) as u32);
            let (first, second) = (earlier(), earlier());
            let key = match (first.0 ^ second.0) % 4 {
                0 | 1 => TypeShape::Leaf(first.0),
                2 => TypeShape::Pointer(first),
                _ => TypeShape::Function([first, second]),
            };
            black_box(pool.key(pool.intern(black_box(key))));
        }
    }));
}

// ------------------------------------------------------------------------------------------------------------- memory

const MEMORY_PUSHES: u64 = 65_536;
const MEMORY_SCOPES: u64 = 65_536;
const MEMORY_ANSWERS: u64 = 16_384;

/// Pushes rows one by one into a scratch column that starts empty.
pub fn memory_push() {
    scratch_with(|scratch| {
        let mut column = scratch.column::<u64>(0);
        for row in 0..MEMORY_PUSHES {
            column.push(black_box(row));
        }
        black_box(&column[..]);
    });
}

/// Pushes rows one by one into an owned column that was told their count, reading the last row back after each.
pub fn memory_owned() {
    let mut column = OwnedColumn::<u64>::new(&Memory::new(Box::new(Unlimited)), MEMORY_PUSHES as usize);
    for row in 0..MEMORY_PUSHES {
        column.push(black_box(row));
        black_box(column.last());
    }
}

/// What `memory_push` is held against: the same rows into a `Vec`.
pub fn memory_push_vec() {
    let mut column = Vec::<u64>::new();
    for row in 0..MEMORY_PUSHES {
        column.push(black_box(row));
    }
    black_box(&column[..]);
}

/// Opens a scope inside another, puts four rows into a column of it and leaves it, over and over.
pub fn memory_scope() {
    scratch_with(|scratch| {
        for row in 0..MEMORY_SCOPES {
            scratch.scope(|inner| {
                let mut column = inner.column::<u64>(4);
                column.extend_from_slice(&black_box([row; 4]));
                black_box(&column[..]);
            });
        }
    });
}

/// The rows of `MEMORY_ANSWERS` seeded answers of 24 to 400 bytes, a typical answer of a query.
static MEMORY_ROWS: LazyLock<Vec<Vec<u64>>> = LazyLock::new(|| {
    let mut random = Random::from_seed(INTERN_SEED);
    (0..MEMORY_ANSWERS).map(|_| (0..3 + random.below(48)).map(|_| random.next_u64()).collect()).collect()
});

fn memory_append_prepare() -> Measured {
    let answers: &'static [Vec<u64>] = &MEMORY_ROWS;
    let store = KeptStore::new(Memory::new(Box::new(Unlimited)), 0);
    let mut kept: Vec<KeptRows<(u64,)>> = Vec::with_capacity(answers.len());
    Box::new(move || {
        kept.extend(answers.iter().map(|rows| store.append(Life::File, (&rows[..],))));
        black_box(&kept);
        kept.clear();
        Box::new((store, kept))
    })
}

/// Keeps every answer and then drops them all.
pub fn memory_append() {
    memory_append_prepare()();
}

fn memory_append_box_prepare() -> Measured {
    let answers: &'static [Vec<u64>] = &MEMORY_ROWS;
    let mut kept: Vec<Box<[u64]>> = Vec::with_capacity(answers.len());
    Box::new(move || {
        kept.extend(answers.iter().map(|rows| Box::from(&rows[..])));
        black_box(&kept);
        kept.clear();
        Box::new(kept)
    })
}

/// What `memory_append` is held against: a box for each answer.
pub fn memory_append_box() {
    memory_append_box_prepare()();
}

// ----------------------------------------------------------------------------------------------------------- generate

const GENERATED_PROGRAMS: u64 = 256;

/// Programs of seeds `0..GENERATED_PROGRAMS` under the standard bounds, each replayed from its choices, the two calls
/// every property, simulation and fuzz run of the generator makes.
pub fn generate() {
    ThreadExecutor::new(1).run(Box::new(|_| {
        for seed in 0..GENERATED_PROGRAMS {
            let program = program_generate(Seed(black_box(seed)), &GenerateOptions::STANDARD);
            black_box(program_replay(black_box(&program.choices), &GenerateOptions::STANDARD));
        }
    }));
}

// ----------------------------------------------------------------------------------------------- language_server_edit

/// The language server's corpus, R-312: `CORPUS_FILES` files of `CORPUS_FUNCTIONS` functions, each file importing the
/// one before it, 1M lines in all, and `src/main.nl` calling into the last.
pub const CORPUS_FILES: usize = 625;
pub const CORPUS_FUNCTIONS: usize = 200;
/// The lines of one function, its blank line included; the second is `let doubled := record.left * 2;`.
pub const FUNCTION_LINES: usize = 8;
/// The file a session opens and edits.
pub const OPEN_UNIT: usize = CORPUS_FILES / 2;
/// Where the toolchain's `lib/` stands.
pub const LIBRARY_PATH: &str = "/toolchain";
pub const PROJECT_ROOT: &str = "/project";

/// The `build.nl` of `benches/language_server_edit`'s project: its loop subscribes to every declaration of the corpus
/// and reads each one's tags.
pub const SUBSCRIBED_BUILD: &str = r#"scope build;

const .{ build, meta } := scope "std";

const TAGS_MAX: u64 = 8;

const main := fn(builder: *mut build.Builder) {
    let corpus := build.add_executable(builder, .{ name = "corpus", root = "src/main.nl" });
    let every: build.Subscription = .{ kinds = .{ .declaration, .checked } };
    for message in build.messages(builder, corpus, every) {
        switch message {
            case .declaration(declaration): {
                if meta.tags(declaration).count > TAGS_MAX {
                    build.report(builder, meta.Diagnostic.error(declaration.span, "more than 8 tags"));
                }
            };
            case _: {};
        }
    }
};
"#;

pub fn unit_header(unit: usize) -> String {
    let import =
        if unit == 0 { String::new() } else { format!("const previous := scope \"src/unit_{}\";\n\n", unit - 1) };
    format!("scope unit_{unit};\n\n{import}const Record := struct {{ left: u64; right: u64; }};\n\n")
}

fn unit_function(unit: usize, function: usize, extra: u64) -> String {
    let call = match (unit, function) {
        (0, 0) => "value".to_owned(),
        (_, 0) => "previous.step_0(value)".to_owned(),
        _ => format!("step_{}(value)", function - 1),
    };
    format!(
        "const step_{function} := fn(value: u64) -> u64 {{\n    let record: Record = .{{ left = value, right = \
         {function} }};\n    let doubled := record.left * 2;\n    let shifted := doubled + record.right + {extra};\n    \
         let folded := shifted + {call};\n    return folded;\n}};\n\n"
    )
}

/// The text of unit `unit`: function `n` adding `extras[n]`, a body edit, and the `added` declarations after them, a
/// summary change.
pub fn unit_text(unit: usize, extras: &[u64], added: &[String]) -> String {
    let mut text = unit_header(unit);
    for (function, extra) in extras.iter().enumerate() {
        text.push_str(&unit_function(unit, function, *extra));
    }
    for declaration in added {
        text.push_str(declaration);
    }
    text
}

/// The corpus's files by their path from the project root, with `SUBSCRIBED_BUILD` as `build.nl` when `subscribed`.
pub fn corpus_files(subscribed: bool) -> Vec<(String, Vec<u8>)> {
    let extras = vec![0; CORPUS_FUNCTIONS];
    let mut files: Vec<(String, Vec<u8>)> = (0..CORPUS_FILES)
        .map(|unit| (format!("src/unit_{unit}.nl"), unit_text(unit, &extras, &[]).into_bytes()))
        .collect();
    let main = format!(
        "scope main;\n\nconst last := scope \"src/unit_{}\";\n\nconst main := fn() {{\n    _ = last.step_{}(1);\n}};\n",
        CORPUS_FILES - 1,
        CORPUS_FUNCTIONS - 1
    );
    files.push(("src/main.nl".to_owned(), main.into_bytes()));
    if subscribed {
        files.push(("build.nl".to_owned(), SUBSCRIBED_BUILD.as_bytes().to_vec()));
    }
    files
}

/// A simulated platform holding `files` under the project root and what they reach of the checkout's `std/` at
/// `STD_PATH`, under `NYA_LIB`.
pub fn project_platform(files: &[(String, Vec<u8>)]) -> Platform {
    let simulated = Platform::simulated(Seed(0), Faults::NONE);
    let environment = SimulatedEnvironment::new(Vec::new(), vec![("NYA_LIB".to_owned(), LIBRARY_PATH.to_owned())], 1);
    let platform = Platform { environment: Arc::new(environment), ..simulated };
    let sources: Vec<&[u8]> = files.iter().map(|(_, bytes)| bytes.as_slice()).collect();
    for (path, bytes) in std_reached(&sources) {
        platform.files.write(&Path::new(LIBRARY_PATH).join(path), bytes).expect("the simulated file system writes");
    }
    for (path, bytes) in files {
        platform.files.write(&Path::new(PROJECT_ROOT).join(path), bytes).expect("the simulated file system writes");
    }
    platform
}

pub fn file_uri(path: &str) -> String {
    format!("file://{PROJECT_ROOT}/{path}")
}

const EDITED_FUNCTION: usize = CORPUS_FUNCTIONS / 2;
const EDITED_EXTRA: u64 = 7;

/// The diagnostics count of the last `publishDiagnostics` for `uri` among `sent`, `None` where there is none.
fn last_published(sent: &[Message], uri: &str) -> Option<usize> {
    sent.iter()
        .filter_map(|message| match message {
            Message::Notification(notification) if notification.method == "textDocument/publishDiagnostics" => {
                Some(&notification.params)
            }
            _ => None,
        })
        .rfind(|params| params["uri"] == uri)
        .and_then(|params| params["diagnostics"].as_array())
        .map(Vec::len)
}

/// One `nya lsp` session over the subscribed corpus on the calling thread, R-312: the preparation answers
/// `initialize` and checks the open unit cold, its diagnostics none; the measured part is one body edit and its save,
/// the change's check and the save's loop, rerunning for the one declaration that changed, ending at their publishes,
/// the last of which holds no diagnostic; it returns the server, so the cold-open state is dropped outside the count
/// and the time. So the count gates the body edit path and never the cold open.
pub fn language_server_edit_prepare() -> Measured {
    let platform = project_platform(&corpus_files(true));
    let path = format!("src/unit_{OPEN_UNIT}.nl");
    let wanted = file_uri(&path);
    let mut extras = vec![0; CORPUS_FUNCTIONS];
    let opened = unit_text(OPEN_UNIT, &extras, &[]);
    extras[EDITED_FUNCTION] = EDITED_EXTRA;
    let edited = unit_text(OPEN_UNIT, &extras, &[]);
    let root = format!("file://{PROJECT_ROOT}");
    let document = json!({ "uri": wanted, "languageId": "nya", "version": 1, "text": opened });
    let changed = json!({ "uri": wanted, "version": 2 });
    let notification =
        |method: &str, params: Value| Message::Notification(Notification::new(method.to_owned(), params));
    let mut server = LanguageServer::new(&platform);
    let mut sent = server.handle(Message::Request(Request::new(
        RequestId::from(1),
        "initialize".to_owned(),
        json!({ "processId": null, "rootUri": root, "capabilities": {} }),
    )));
    sent.extend(server.handle(notification("initialized", json!({}))));
    sent.extend(server.handle(notification("textDocument/didOpen", json!({ "textDocument": document }))));
    assert_eq!(last_published(&sent, &wanted), Some(0), "the corpus checks clean");
    let change = notification(
        "textDocument/didChange",
        json!({ "textDocument": changed, "contentChanges": [{ "text": edited }] }),
    );
    let save = notification("textDocument/didSave", json!({ "textDocument": { "uri": wanted } }));
    Box::new(move || {
        let mut sent = server.handle(black_box(change));
        sent.extend(server.handle(black_box(save)));
        assert_eq!(last_published(&sent, &wanted), Some(0), "the edited corpus checks clean");
        Box::new(server)
    })
}

/// `language_server_edit_prepare` and its measured part, as `tests/checklist.rs` runs the input.
pub fn language_server_edit() {
    drop(language_server_edit_prepare()());
}

// --------------------------------------------------------------------------------------------------------------- load

const LOAD_ROOT: &str = "/project/main.nl";
const LOAD_STD: &str = "/toolchain/std";
/// The `lib/` it stands in.
const LOAD_LIBRARY: &str = "/toolchain";

/// Loads hello, whose `std/io` is the generated input here, over the simulated file system: two files read, parsed
/// once each, summarized and copied declaration by declaration.
pub fn load() {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let files = [(LOAD_ROOT, HELLO), ("/toolchain/std/io.nl", &GENERATED[..])];
    for (path, bytes) in files {
        if platform.files.write(std::path::Path::new(path), bytes).is_err() {
            panic!("the simulated file system refused {path}");
        }
    }
    let layout = frontend::loader::Layout {
        library: frontend::loader::Library::of_scopes(LOAD_LIBRARY, &["engine", "std"]),
        project: "/project".into(),
    };
    let executor = ThreadExecutor::new(1);
    let loaded = frontend::loader::load(
        &platform,
        &executor,
        layout,
        black_box(std::path::Path::new(LOAD_ROOT)),
        lower::spirv_compile,
    );
    assert_eq!(loaded.files.len(), files.len(), "the load reaches both files");
    black_box(loaded);
}

// --------------------------------------------------------------------------------------------------------------- fold

static CHAINS: [u8; generated_length(&CHAIN_INPUT)] = generated(&CHAIN_INPUT);

/// The chains beside the checkout's `language/core`, both split into declarations and each declaration's copies read.
fn chains_database() -> Database {
    let layout = frontend::loader::Layout {
        library: frontend::loader::Library::of_scopes(LOAD_LIBRARY, &["engine", "std"]),
        project: "/project".into(),
    };
    let mut database = Database::new(layout, 1, lower::spirv_compile);
    let files = [(LOAD_ROOT, &CHAINS[..]), (STD_CORE_PATH, STD_CORE), ("/toolchain/std/meta.nl", STD_META)];
    database.apply_edit(
        &files.map(|(path, _)| path.into()),
        files.map(|(_, bytes)| SourceText::read(bytes.to_vec())).to_vec(),
    );
    for &file in database.files() {
        assert!(database.file_diagnostics(file).is_empty(), "the chains and std/ parse clean");
        for &declaration in &database.file_summary(file).declarations {
            black_box(database.declaration_syntax(declaration));
            black_box(database.signature_syntax(declaration));
        }
    }
    database
}

/// The measured part folds every declaration of the chains, the table built.
fn fold_prepare() -> Measured {
    let database = chains_database();
    assert!(database.precedence_table().problems().is_empty(), "std/'s groups join");
    let main = database.file(Path::new(LOAD_ROOT)).expect("the chains are held");
    let declarations = database.file_summary(main).declarations.clone();
    Box::new(move || {
        for &declaration in &declarations {
            let folded = database.expression_fold(declaration);
            assert!(folded.diagnostics.is_empty(), "the chains fold clean");
        }
        Box::new(database)
    })
}

/// `fold_prepare` and its measured part, as `tests/checklist.rs` runs the input.
pub fn fold() {
    black_box(fold_prepare()());
}

/// The measured part reads the group literal and every operator head of `language/core` and builds the table.
fn precedence_table_prepare() -> Measured {
    let database = chains_database();
    Box::new(move || {
        assert!(database.precedence_table().problems().is_empty(), "std/'s groups join");
        Box::new(database)
    })
}

/// `precedence_table_prepare` and its measured part, as `tests/checklist.rs` runs the input.
pub fn precedence_table() {
    black_box(precedence_table_prepare()());
}

// ------------------------------------------------------------------------------------------------------------- expand

/// Loads a program of forms over the checkout's `std/`; the measured part finds each declaration's uses and
/// writes its core tree once, as a check of it does.
fn forms_prepare(program: &'static [u8]) -> Measured {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let files = [(LOAD_ROOT, program), (STD_CORE_PATH, STD_CORE), ("/toolchain/std/meta.nl", STD_META)];
    for (path, bytes) in files {
        if platform.files.write(Path::new(path), bytes).is_err() {
            panic!("the simulated file system refused {path}");
        }
    }
    let layout = frontend::loader::Layout {
        library: frontend::loader::Library::of_scopes(LOAD_LIBRARY, &["engine", "std"]),
        project: "/project".into(),
    };
    let loaded =
        frontend::loader::load(&platform, &ThreadExecutor::new(1), layout, Path::new(LOAD_ROOT), lower::spirv_compile);
    Box::new(move || {
        let database = &loaded.database;
        let Some(file) = database.file(Path::new(LOAD_ROOT)) else { panic!("the load holds its root") };
        assert!(database.file_diagnostics(file).is_empty(), "the expansion's input parses");
        for &declaration in &database.file_summary(file).declarations {
            // The program's own template expands at its uses alone.
            let Some(expanded) = database.expanded(declaration) else { continue };
            assert!(expanded.diagnostics.is_empty(), "every form expands: {:?}", expanded.diagnostics);
            black_box(expanded);
        }
        Box::new(loaded)
    })
}

fn expand_prepare() -> Measured {
    forms_prepare(&FORMS)
}

fn expand_nested_prepare() -> Measured {
    forms_prepare(&NESTED_FORMS)
}

/// Both inputs of the expansion whole, as `tests/checklist.rs` runs its stage: the second one alone reaches what a
/// template whose quote holds forms needs. Each has a count of its own.
pub fn expand() {
    drop(expand_prepare()());
    expand_nested();
}

/// `expand_nested_prepare` and its measured part.
pub fn expand_nested() {
    drop(expand_nested_prepare()());
}

// -------------------------------------------------------------------------------------------------------------- check

const STD_CORE_PATH: &str = "/toolchain/language/core.nl";
const STD_CORE: &[u8] = include_bytes!("../lib/language/core.nl");
const STD_IO: &[u8] = include_bytes!("../lib/std/io.nl");
const STD_META: &[u8] = include_bytes!("../lib/std/meta.nl");
/// Counted once here, since each count is one step of the compiler per byte.
const STD_CORE_LINES: u64 = lines_count(STD_CORE);
const STD_LINES: u64 = STD_CORE_LINES + lines_count(STD_IO) + lines_count(STD_META);

/// The bytes of `std/` and the prelude that `input` reads, for one whose row holds `instructions_per_byte`; `None` for
/// any other. `outline` reads `language/core` alone, and `check_grown_std` grows its own from it. Those of `query` are
/// counted over the files the load of its program found, so a file of `std/` it does not reach adds none.
#[allow(dead_code, reason = "benches/compile_frontend_ir.rs runs the inputs without their bytes")]
pub fn bytes_read(input: &Input) -> Option<u64> {
    if ["outline", "check_grown_std"].contains(&input.name) {
        return Some(STD_CORE.len() as u64);
    }
    if input.name != "query" {
        return None;
    }
    let database = &hello_load().database;
    let of_std = database.files().iter().filter(|&&file| database.path(file).starts_with(LOAD_LIBRARY));
    Some(of_std.map(|&file| database.text(file).bytes().len() as u64).sum())
}

/// `files`, the first the root, and the checkout's `std/` written on `platform`, the simulated file system.
fn std_write(platform: &Platform, files: &[(&str, &[u8])]) {
    std_write_with(platform, files, STD_CORE);
}

/// `std_write` with `core` in place of the checkout's `language/core`.
fn std_write_with(platform: &Platform, files: &[(&str, &[u8])], core: &[u8]) {
    let std = [(STD_CORE_PATH, core), ("/toolchain/std/io.nl", STD_IO), ("/toolchain/std/meta.nl", STD_META)];
    for &(path, bytes) in files.iter().chain(&std) {
        if platform.files.write(Path::new(path), bytes).is_err() {
            panic!("the simulated file system refused {path}");
        }
    }
}

/// `std_write`'s files loaded.
fn std_load(platform: &Platform, executor: &ThreadExecutor, files: &[(&str, &[u8])]) -> frontend::loader::Loaded {
    std_write(platform, files);
    std_written_load(platform, executor, files[0].0)
}

/// The program of `root` over the `std/` that `platform` holds.
fn std_written_load(platform: &Platform, executor: &ThreadExecutor, root: &str) -> frontend::loader::Loaded {
    let layout = frontend::loader::Layout {
        library: frontend::loader::Library::of_scopes(LOAD_LIBRARY, &["engine", "std"]),
        project: "/project".into(),
    };
    frontend::loader::load(platform, executor, layout, black_box(Path::new(root)), lower::spirv_compile)
}

/// The simulated platform with hello as `/project/main.nl` over the checkout's `std/`.
fn hello_platform() -> Platform {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    std_write(&platform, &[(LOAD_ROOT, HELLO)]);
    platform
}

const SERVER_URI: &str = "file:///project/main.nl";
/// The edits one `language_server` run types, each checked to its end.
const SERVER_EDITS: u64 = 32;
/// The edits after which the client asks for formatting, symbols and code actions, as a save and an outline do.
const SERVER_EDITS_PER_REQUEST: u64 = 8;

/// A session over hello and `std/`: the cold open, then a body typed one digit at a time, every fourth text with a
/// type error to publish, and the requests an editor sends beside it.
pub fn language_server() {
    let platform = hello_platform();
    let hello = String::from_utf8_lossy(HELLO).into_owned();
    let text = |edit: u64| match edit {
        0 => hello.clone(),
        _ => {
            let value = if edit.is_multiple_of(4) { "300".to_owned() } else { edit.to_string() };
            format!("{hello}\nconst typed := fn() -> u8 {{\n    return {value};\n}};\n")
        }
    };
    let mut script = Script::new();
    script.open(SERVER_URI, 0, &text(0));
    for edit in 1..=SERVER_EDITS {
        script.edit(SERVER_URI, edit as i32, &text(edit - 1), &text(edit));
        if edit % SERVER_EDITS_PER_REQUEST == 0 {
            script.formatting(SERVER_URI);
            script.symbols(SERVER_URI);
            script.actions(SERVER_URI);
        }
    }
    let transcript = black_box(script).run(&platform, Seed(0));
    assert_eq!(transcript.code, 0, "the session ends with `shutdown` and `exit`");
    assert_eq!(transcript.diagnostics(SERVER_URI).len(), 1, "the last text holds one type error");
    black_box(transcript);
}

/// A session asking for hover, completion, definition and references once each at hello's call of `print_line`, cold:
/// the open, then the project's load for the references.
pub fn language_server_place() {
    let platform = hello_platform();
    let hello = String::from_utf8_lossy(HELLO);
    let Some(call) = hello.find("println") else { panic!("hello prints") };
    let mut script = Script::new();
    script.open(SERVER_URI, 0, &hello);
    let [hover, _, definition, references] = script.place(SERVER_URI, &hello, call);
    let transcript = black_box(script).run(&platform, Seed(0));
    for id in [hover, definition] {
        assert!(transcript.result(id).is_object(), "the call has an answer");
    }
    assert_eq!(transcript.result(references).as_array().map(Vec::len), Some(2), "its declaration and the call");
    black_box(transcript);
}

/// What an editor asks of hello while a call is written into it, cold, over the queries alone: the hints of the file, a
/// hover, the fields of a value, a value's completion with the names of the scopes not imported, and the call's
/// signatures.
pub fn editor() {
    use frontend::completion::{Outside, OutsideScope, call_help, complete};
    use frontend::editor::{HintKinds, describe, hints};

    const WRITTEN: &str = "
const Pair := struct {
    left: u64;
    right: u64;
};

const sum := fn(pair: Pair, scale: u64) -> u64 {
    let total := pair.left;
    let scaled := sum(pair, total);
    return sum(pair, scaled);
};
";
    let platform = hello_platform();
    let source = [HELLO, WRITTEN.as_bytes()].concat();
    platform.files.write(Path::new(LOAD_ROOT), &source).expect("the simulated file system writes");
    let layout = frontend::loader::Layout {
        library: frontend::loader::Library::of_scopes(LOAD_LIBRARY, &["engine", "std"]),
        project: "/project".into(),
    };
    let executor = ThreadExecutor::new(1);
    let loaded =
        frontend::loader::load(&platform, &executor, layout, black_box(Path::new(LOAD_ROOT)), lower::spirv_compile);
    let database = &loaded.database;
    let Some(main) = database.file(Path::new(LOAD_ROOT)) else { panic!("hello is loaded") };
    let text = String::from_utf8_lossy(&source);
    let behind = |context: &str| match text.find(context) {
        Some(at) => (at + context.len()) as u32,
        None => panic!("the file holds {context:?}"),
    };
    let scopes_read = || {
        let core = platform.files.read(Path::new(STD_CORE_PATH)).expect("language/core reads");
        vec![Arc::new(OutsideScope::read_of_std(&Path::new(LOAD_STD).join("copy.nl"), core))]
    };
    let outside = Outside { paths_list: &Vec::new, scopes_read: &scopes_read };
    let kinds = HintKinds { types: true, arguments: true };
    assert_eq!(hints(database, main, [0, source.len() as u32], kinds).len(), 5, "two types and three arguments");
    assert!(describe(database, main, behind("return su")).is_some(), "the function has a description");
    assert_eq!(complete(database, main, behind("total := pair."), outside).items.len(), 2, "its fields");
    assert!(!black_box(complete(database, main, behind("return s"), outside)).items.is_empty());
    assert!(call_help(database, main, behind("return sum(pair, ")).is_some(), "the call has a signature");
}

/// Hello over the checkout's `std/` on the simulated file system, loaded on one thread.
fn hello_load() -> frontend::loader::Loaded {
    std_load(&Platform::simulated(Seed(0), Faults::NONE), &ThreadExecutor::new(1), &[(LOAD_ROOT, HELLO)])
}

/// Every query of R-340 the program answers today, cold, over hello and `std/`: the names and types of each
/// declaration, what `println` is where hello calls it, its definition and its uses, and a pattern's symbols.
pub fn query() {
    use frontend::query;

    let loaded = hello_load();
    let database = &loaded.database;
    let names: usize = database
        .files()
        .iter()
        .flat_map(|&file| database.declarations(file))
        .map(|declaration| database.declaration_names(declaration).names.len())
        .sum();
    assert!(names > 0, "hello and std/ write names");
    let Some(main) = database.file(Path::new(LOAD_ROOT)) else { panic!("hello is loaded") };
    let Some(call) = HELLO.windows(b"println".len()).position(|window| window == b"println") else {
        panic!("hello prints")
    };
    let call = call as u32;
    assert!(query::type_at(database, main, call).is_some_and(|found| found.overload.is_some()));
    let Some(query::TargetAnswer { target, location: place }) = query::target_at(database, main, call) else {
        panic!("the call names a function")
    };
    assert!(query::definition(database, target).is_some());
    let symbol = query::target_symbol(database, target).unwrap_or_default();
    assert_eq!(query::symbol_find(database, &symbol), [target]);
    assert!(query::references(database, target).contains(&place), "the call is a use");
    assert!(!black_box(query::symbols(database, "print")).is_empty());
}

/// Checks hello over the checkout's `std/` on the simulated file system: every declaration's signature and body and
/// what they read of `std/`, then lowers each function the program reaches to nya IR as `nya check` does, through
/// `function_code`, and once more into one module per file as `nya build` does.
pub fn check() {
    check_over(STD_CORE);
}

/// The measured part reads the outline of `language/core` and what it says of the file.
fn outline_prepare() -> Measured {
    let layout = frontend::loader::Layout {
        library: frontend::loader::Library::of_scopes(LOAD_LIBRARY, &["engine", "std"]),
        project: "/project".into(),
    };
    let mut database = Database::new(layout, 1, lower::spirv_compile);
    let added = database.apply_edit(&[STD_CORE_PATH.into()], vec![SourceText::read(STD_CORE.to_vec())]).added;
    Box::new(move || {
        let outline = database.file_outline(added[0]).expect("language/core has an outline");
        assert_eq!(database.file_head(added[0]).scope_name, "core");
        Box::new((outline, database))
    })
}

/// `outline_prepare` and its measured part, as `tests/checklist.rs` runs the input.
pub fn outline() {
    black_box(outline_prepare()());
}

/// How many times the size of `language/core` the grown one is at least.
const GROWN_SIZE: usize = 10;

/// `language/core` with copies of its declarations behind it, the types of each copy, and with them the owners of what
/// they attach, named for it. A `@lang` item and a free operator, a form among them, are the language's and not copied.
fn core_grown() -> Vec<u8> {
    let outline = outline_read(STD_CORE).expect("language/core has an outline");
    let text = |[start, end]: [u32; 2]| &STD_CORE[start as usize..end as usize];
    let owners = outline.entries.iter().map(|entry| text([entry.name[0], entry.owner_end]));
    let names = outline.entries.iter().filter(|entry| !entry.operator && entry.owner_end == entry.name[0]);
    let renamed: BTreeSet<&[u8]> =
        owners.chain(names.map(|entry| text(entry.name))).filter(|name| !name.is_empty()).collect();
    let copied = |entry: &&OutlineEntry| {
        let is_free = entry.operator && entry.owner_end == entry.name[0];
        entry.kind != DeclarationKind::Import && !is_free && !text(entry.span).starts_with(b"@lang")
    };
    let mut grown = STD_CORE.to_vec();
    for copy in 0.. {
        for entry in outline.entries.iter().filter(copied) {
            if grown.len() >= GROWN_SIZE * STD_CORE.len() {
                return grown;
            }
            let declaration = text(entry.span);
            for item in tokens_read(declaration).items(declaration) {
                grown.extend_from_slice(item.text);
                if renamed.contains(item.text) {
                    grown.extend_from_slice(format!("_{copy}").as_bytes());
                }
            }
            grown.push(b'\n');
        }
    }
    grown
}

/// `check` over a `language/core` of ten times the size, of which the program uses what it uses of the real one: what a
/// declaration no program names costs.
fn check_grown_std_prepare() -> Measured {
    let core = core_grown();
    assert!(outline_read(&core).is_some(), "the grown language/core has an outline");
    Box::new(move || {
        check_over(&core);
        Box::new(core)
    })
}

/// `check_grown_std_prepare` and its measured part, as `tests/checklist.rs` runs the input.
pub fn check_grown_std() {
    black_box(check_grown_std_prepare()());
}

fn check_over(core: &[u8]) {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    std_write_with(&platform, &[(LOAD_ROOT, HELLO)], core);
    let executor = ThreadExecutor::new(1);
    let mut loaded = std_written_load(&platform, &executor, LOAD_ROOT);
    loaded.database.code_hasher_install(lower::function_hash);
    let database = &loaded.database;
    for &file in database.files() {
        assert_eq!(database.file_check_diagnostics(file), [], "hello and std/ check clean");
    }
    database.check_count(database.files().iter().map(|&file| database.declarations_read(file)).sum());
    let lowered = loaded.database.functions_lower(&executor);
    assert_eq!(lowered.count, 2, "hello's `main` and `io.println` lower, nothing else of std/");
    let modules = lower::program_lower(&loaded, Path::new(LOAD_ROOT), |path| path.display().to_string());
    assert_eq!(modules.len(), 2, "one module for each file with a function");
    black_box(modules);
    black_box(loaded);
}

// ------------------------------------------------------------------------------------------------------ board program

/// The files of the program the compiler's speed is measured with, `benches/board_program.rs`.
pub const BOARD_FILES: u32 = 100;
const BOARD_FILE_LINES: u64 = 841;
const BOARD_FILE_FUNCTIONS: u64 = board_program::FILE_FUNCTIONS as u64;
/// The files of it that a count of one stage takes: each costs as much as the next.
const LOWERED_FILES: u32 = 10;

/// What a file of it lacks for the check ahead: a constant, an instance that nothing but a call asks for, and a tag that
/// a constant lists.
const BOARD_INSTANCE: &str = "
const SCALE: u32 = 2;

const scaled := fn(value: $T) -> T {
    return value;
};

pub const scaled_twice := fn(value: u32) -> u32 {
    return scaled(value * SCALE) * SCALE;
};

const meta := scope \"std/meta\";

const Scaling := struct {
    factor: u32;
};

#Scaling.{ factor = 2 }
const scaled_tagged := fn() -> u64 {
    return meta.tagged(Scaling).count;
};
";

fn board_platform(file_count: u32) -> Platform {
    texts_platform(board_program::program_files(file_count))
}

fn texts_platform(texts: Vec<(String, String)>) -> Platform {
    let files: Vec<(String, Vec<u8>)> = texts.into_iter().map(|(path, text)| (path, text.into_bytes())).collect();
    project_platform(&files)
}

/// `file_count` files of the program loaded, their bodies not checked.
pub fn board_load(executor: &ThreadExecutor, file_count: u32) -> frontend::loader::Loaded {
    let mut loaded = std_written_load(&board_platform(file_count), executor, LOAD_ROOT);
    loaded.database.code_hasher_install(lower::function_hash);
    loaded
}

/// Checks every body of a loaded program, which holds no mistake, on all of the executor's threads.
pub fn board_check(loaded: &mut frontend::loader::Loaded, executor: &dyn Executor) {
    program_check_ahead(&mut loaded.database, executor);
    for &file in loaded.database.files() {
        assert_eq!(loaded.database.file_check_diagnostics(file), [], "the program checks clean");
    }
}

/// Lowers each function to hash it, as `nya check` does.
pub fn board_hash(loaded: &mut frontend::loader::Loaded, executor: &dyn Executor) {
    assert!(black_box(loaded.database.functions_lower(executor)).count > 0, "the program's functions lower");
}

/// Lowers each file into its module, as `nya build` does after it hashed the functions.
pub fn board_lower(loaded: &frontend::loader::Loaded) -> Vec<Arc<Module>> {
    lower::program_lower(loaded, Path::new(LOAD_ROOT), |path| path.display().to_string())
}

/// `nya check` over the whole program on one worker, from its arguments to its exit code.
fn check_program_prepare() -> Measured {
    let platform = board_platform(BOARD_FILES);
    let arguments = ["check", LOAD_ROOT, "-compiler_threads", "1"].map(str::to_owned);
    Box::new(move || {
        assert_eq!(cli::run(black_box(&arguments), &platform), 0, "the program checks clean");
        Box::new(platform)
    })
}

pub fn check_program() {
    drop(check_program_prepare()());
}

/// The measured part asks ahead all that a check of the program reads, in a seeded order on one thread.
fn check_ahead_prepare() -> Measured {
    let mut texts = board_program::program_files(LOWERED_FILES);
    let (_, first_text) = &mut texts[0];
    first_text.push_str(BOARD_INSTANCE);
    let mut loaded = std_written_load(&texts_platform(texts), &ThreadExecutor::new(1), LOAD_ROOT);
    Box::new(move || {
        program_check_ahead(&mut loaded.database, &SimulatedExecutor::new(Seed(0)));
        Box::new(loaded)
    })
}

pub fn check_ahead() {
    drop(check_ahead_prepare()());
}

/// The measured part is the first lowering, of a program that checked.
fn lower_hash_prepare() -> Measured {
    let executor = ThreadExecutor::new(1);
    let mut loaded = board_load(&executor, LOWERED_FILES);
    board_check(&mut loaded, &executor);
    Box::new(move || {
        board_hash(&mut loaded, &executor);
        Box::new(loaded)
    })
}

pub fn lower_hash() {
    drop(lower_hash_prepare()());
}

/// The measured part is the second lowering, of a program whose functions are hashed.
fn lower_prepare() -> Measured {
    let executor = ThreadExecutor::new(1);
    let mut loaded = board_load(&executor, LOWERED_FILES);
    board_check(&mut loaded, &executor);
    board_hash(&mut loaded, &executor);
    Box::new(move || {
        let modules = board_lower(&loaded);
        assert_eq!(modules.len(), LOWERED_FILES as usize + 1, "one module for each file");
        Box::new((modules, loaded))
    })
}

/// Both lowerings, as `tests/checklist.rs` runs the stage.
pub fn lower() {
    drop(lower_prepare()());
}

/// The measured part verifies the program's modules, R-347.
fn ir_prepare() -> Measured {
    let executor = ThreadExecutor::new(1);
    let mut loaded = board_load(&executor, LOWERED_FILES);
    board_check(&mut loaded, &executor);
    let modules = board_lower(&loaded);
    Box::new(move || {
        for module in &modules {
            assert_eq!(module_verify(black_box(module)), Ok(()), "the program's IR verifies");
        }
        Box::new(modules)
    })
}

pub fn ir() {
    drop(ir_prepare()());
}

// -------------------------------------------------------------------------------------------------------------- names

const NAMES_ROOT: &[u8] = b"scope scopes;\n\nconst ring := scope \"ring\";\n\
    const parts := scope \"parts\";\n\
    const .{ shapes = .{ area } } := scope \"parts\";\n\n\
    const twice := fn(side: u32) -> u32 {\n    const FACTOR: u32 = 2;\n    return area(side) * FACTOR;\n};\n\n\
    const thrice := fn(side: u32) -> u32 {\n    return twice(side) + parts.shapes.area(side);\n};\n\n\
    const same := fn(side: ?u32) -> ?u32 {\n    return side;\n};\n\n\
    const Shade := union { light; dark; };\n\n\
    const is_dark := fn(shade: Shade) -> b8 {\n    \
    return switch shade { case .dark: { true }; case .light: { false }; };\n};\n\n\
    const Square := struct { side: u32; };\n\n\
    const square_area := fn(side: u32) -> u32 {\n    \
    let square := Square.{ side = side };\n    return area(square.side);\n};\n\n\
    const level := fn() -> u32 {\n    return context.level;\n};\n";
/// `std/context` with one field, since the declared fields of the checkout's own read most of `std/`.
const NAMES_CONTEXT: &[u8] = b"scope context;\n\n@lang(.context) pub const Context := struct { level: u32; };\n";
const NAMES_SHAPES: &[u8] = b"scope shapes;\n\npub const area := fn(side: u32) -> u32 {\n    return side * side;\n};\n";
/// The constants of the cycle, more than `frontend::check::NEEDS_MAX`, so the one search for it is measured.
const NAMES_RING: u64 = 300;

/// The structs in layers, each holding two of the layer before by value: as many needs in a row as layers, and a whole
/// layer ahead of each struct.
const NAMES_LAYERS: u64 = 40;
const NAMES_LAYER: u64 = 25;

/// Checks what names cost apart from `std/`'s declarations: a file beside a directory's scope, a pattern's aliases, a
/// body's constant, a union's variants, an operator attached to a type, a value of a struct, which may be no shape,
/// R-223, a field that `std.Context` declares, R-200, and a file whose constants form one cycle, R-198, its one error. A cycle in `std/` is left to
/// `tests/frontend/outline.rs`: a mistake there has the whole program read a second time, `Database::names_read`, which
/// would hide what names cost.
pub fn names() {
    let mut ring = String::from("scope ring;\n\n");
    for index in 0..NAMES_RING {
        ring.push_str(&format!("const c{index}: u32 = c{};\n", (index + 1) % NAMES_RING));
    }
    let files = [
        ("/project/scopes.nl", NAMES_ROOT),
        ("/project/ring.nl", ring.as_bytes()),
        ("/project/parts/shapes.nl", NAMES_SHAPES),
        ("/toolchain/std/context.nl", NAMES_CONTEXT),
    ];
    names_check(&files, 1);
}

/// Checks a file whose types stand in layers, wide and deep, none too far, R-198.
pub fn names_layers() {
    let mut layers = String::from("scope scopes;\n\n");
    for (layer, index) in (0..NAMES_LAYERS).flat_map(|layer| (0..NAMES_LAYER).map(move |index| (layer, index))) {
        let below = |step: u64| match layer {
            0 => String::from("u8"),
            _ => format!("S{}x{}", layer - 1, (2 * index + step) % NAMES_LAYER),
        };
        layers.push_str(&format!("const S{layer}x{index} := struct {{ a: {}; b: {}; }};\n", below(0), below(1)));
    }
    names_check(&[("/project/scopes.nl", layers.as_bytes())], 0);
}

/// Loads and checks files beside `std/`, the first the root, which have `wanted` errors.
fn names_check(files: &[(&str, &[u8])], wanted: usize) {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let loaded = std_load(&platform, &ThreadExecutor::new(1), files);
    let database = &loaded.database;
    let errors: usize = database.files().iter().map(|&file| database.file_check_diagnostics(file).len()).sum();
    assert_eq!(errors, wanted, "a cycle is one error and nothing else is any");
    for declaration in database.declarations(loaded.files[0].file) {
        black_box(database.function_input(declaration));
    }
    database.check_count(database.files().iter().map(|&file| database.declarations_read(file)).sum());
    black_box(loaded);
}

/// The fields of `check_literal`'s struct, enough that a check growing with their square dwarfs one growing with them.
const LITERAL_FIELD_COUNT: u64 = 4_000;

/// Checks a struct of `LITERAL_FIELD_COUNT` fields and one literal naming each, the last first, over `std/`.
pub fn check_literal() {
    let mut source = String::from("scope main;\n\nconst Wide := struct {\n");
    for index in 0..LITERAL_FIELD_COUNT {
        source.push_str(&format!("    field{index}: u64;\n"));
    }
    source.push_str("};\n\nconst main := fn() {\n    let wide: Wide = .{\n");
    for index in (0..LITERAL_FIELD_COUNT).rev() {
        source.push_str(&format!("        field{index} = {index},\n"));
    }
    source.push_str("    };\n};\n");
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let loaded = std_load(&platform, &ThreadExecutor::new(1), &[(LOAD_ROOT, source.as_bytes())]);
    for &file in loaded.database.files() {
        assert!(loaded.database.file_check_diagnostics(file).is_empty(), "the literal and std/ check clean");
    }
    black_box(loaded);
}

// ---------------------------------------------------------------------------------------------------------- interpret

/// `collatz` and `total` are given their bodies row by row, so that the checker's choice of rows does not move the
/// instructions counted for running them; `twice` runs `collatz`'s own body, through the queries.
const INTERPRET_SOURCE: &str = "scope main;\n\n\
    const collatz := fn(start: u64) -> u64 {\n    return start;\n};\n\n\
    const total := fn(count: u64) -> u64 {\n    return count;\n};\n\n\
    const twice := fn(value: u64) -> u64 {\n    return collatz(collatz(value));\n};\n";
const INTERPRET_COUNT: u64 = 1_000;
/// The rounds `collatz` takes over every start up to `INTERPRET_COUNT`, and one more step for each call and for each
/// round of `total`, and `total`'s own call.
const INTERPRET_STEPS: u64 = 59_542 + 2 * INTERPRET_COUNT + 1;

/// `let mut value = start; let mut rounds = 0;`, then until `value` is 1 its half or three times it and one.
fn collatz_body(database: &Database) -> CheckedBody {
    let (scalar, number) = (Scalar::U64, Type::scalar(Scalar::U64));
    let mut rows = Rows::new(database, &[number]);
    let (value, rounds) = (rows.local(number, true), rows.local(number, true));
    let (start, zero) = (rows.read_local(0), rows.integer(scalar, 0));
    let target = rows.target(Target::Loop { limit: None });
    let (read, one) = (rows.read_local(value), rows.integer(scalar, 1));
    let ended = rows.operate(Operation::Equal, scalar, read, one);
    let result = rows.read_local(rounds);
    let done = rows.block(&[Statement::Return(Some(result))], None);
    let go_on = rows.block(&[], None);
    let arms: [(&[Pattern], _, _); 2] = [(&[Pattern::Boolean(true)], None, done), (&[Pattern::Any], None, go_on)];
    let leave = rows.switch(ended, &arms, rows.void);
    let (read, two) = (rows.read_local(value), rows.integer(scalar, 2));
    let odd = rows.operate(Operation::Remainder, scalar, read, two);
    let (read, two) = (rows.read_local(value), rows.integer(scalar, 2));
    let half = rows.operate(Operation::Divide, scalar, read, two);
    let half = rows.block(&[], Some(half));
    let (read, three) = (rows.read_local(value), rows.integer(scalar, 3));
    let tripled = rows.operate(Operation::Multiply, scalar, read, three);
    let one = rows.integer(scalar, 1);
    let more = rows.operate(Operation::Add, scalar, tripled, one);
    let more = rows.block(&[], Some(more));
    rows.body.integers.push(0);
    let even = Pattern::Integer(rows.body.integers.len() as u32 - 1);
    let next = rows.switch(odd, &[(&[even], None, half), (&[Pattern::Any], None, more)], number);
    let place = rows.place_local(value);
    let counted = rows.place_local(rounds);
    let (read, one) = (rows.read(counted), rows.integer(scalar, 1));
    let count = rows.operate(Operation::Add, scalar, read, one);
    let round = [
        Statement::Expression(leave),
        Statement::Assign { place, value: next },
        Statement::Assign { place: counted, value: count },
    ];
    let block = rows.block(&round, None);
    let repeated = rows.push(Expression::Loop { block, target }, rows.void);
    rows.finish(&[
        Statement::Let { local: value, value: start },
        Statement::Let { local: rounds, value: zero },
        Statement::Expression(repeated),
    ])
}

/// The sum of `collatz` over every number from `count` down to 1.
fn total_body(database: &Database, collatz: Instance) -> CheckedBody {
    let (scalar, number) = (Scalar::U64, Type::scalar(Scalar::U64));
    let mut rows = Rows::new(database, &[number]);
    let (left, sum) = (rows.local(number, true), rows.local(number, true));
    let (start, zero) = (rows.read_local(0), rows.integer(scalar, 0));
    let target = rows.target(Target::Loop { limit: None });
    let (read, none) = (rows.read_local(left), rows.integer(scalar, 0));
    let ended = rows.operate(Operation::Equal, scalar, read, none);
    let result = rows.read_local(sum);
    let done = rows.block(&[Statement::Return(Some(result))], None);
    let go_on = rows.block(&[], None);
    let arms: [(&[Pattern], _, _); 2] = [(&[Pattern::Boolean(true)], None, done), (&[Pattern::Any], None, go_on)];
    let leave = rows.switch(ended, &arms, rows.void);
    let place = rows.place_local(sum);
    let (read, argument) = (rows.read(place), rows.read_local(left));
    let call = rows.call(collatz, &[argument], number);
    let more = rows.operate(Operation::Add, scalar, read, call);
    let counted = rows.place_local(left);
    let (read, one) = (rows.read(counted), rows.integer(scalar, 1));
    let less = rows.operate(Operation::Subtract, scalar, read, one);
    let round = [
        Statement::Expression(leave),
        Statement::Assign { place, value: more },
        Statement::Assign { place: counted, value: less },
    ];
    let block = rows.block(&round, None);
    let repeated = rows.push(Expression::Loop { block, target }, rows.void);
    rows.finish(&[
        Statement::Let { local: left, value: start },
        Statement::Let { local: sum, value: zero },
        Statement::Expression(repeated),
    ])
}

/// Compiles two bodies to bytecode and runs them for `INTERPRET_STEPS`, then evaluates a checked function through its
/// queries.
pub fn interpret() {
    let database = database_of(INTERPRET_SOURCE);
    let argument = number_argument(INTERPRET_COUNT);
    let [collatz, total, twice] = ["collatz", "total", "twice"].map(|name| declared(&database, name));
    let mut written = Written::new(&database);
    written.write(collatz, collatz_body(&database));
    written.write(total, total_body(&database, collatz));
    let evaluation = evaluate(&database, &written, total, black_box(&argument), Limits::BUILD);
    assert!(evaluation.outcome.is_ok(), "the sum is found: {evaluation:?}");
    assert_eq!(evaluation.steps, INTERPRET_STEPS, "every call and round is a step");
    let checked = database.evaluation(twice, argument.clone());
    assert_eq!(checked.outcome.as_ref().map(frontend::interpret::Value::bytes), Ok(argument.bytes()));
}

/// The arguments of a function of one `u64`.
fn number_argument(number: u64) -> frontend::interpret::Value {
    frontend::interpret::Value::of_bytes(&number.to_le_bytes())
}

// ---------------------------------------------------------------------------------------------------------- constants

/// How often the input declares its constants, each round reading those of the round before.
const CONSTANT_ROUNDS: u64 = 64;
/// The constants whose value a body gives in one round: `SIZE`, `ROW`, `TABLE`, `LAST` and the list of `read`.
const ROUND_CONSTANTS: u64 = 5;
/// The constants that each stand as a count in the function that gives the one before.
const NESTED_COUNTS: u64 = 12;

/// A round calls a function, builds a struct with a default of its own, an array, a pointer into it and a list for a
/// slice, and a function reads them. One array's count is a constant that a function gives, evaluated uncounted with
/// the signature it stands in, and `NESTED_COUNTS` need one another, more than evaluate within each other. One function
/// reads the list of the declarations that carry a tag, and the description of its type.
static CONSTANTS: LazyLock<String> = LazyLock::new(|| {
    let mut source = "scope main;\n\nconst meta := scope \"std/meta\";\n\n\
        const Listed := struct {\n    order: u32;\n};\n\n\
        #Listed.{ order = 1 }\nconst listed_first := fn() {};\n\n#Listed.{ order = 2 }\nconst listed_second := fn() {};\n\n\
        const listed_count := fn() -> u64 {\n    return meta.tagged(Listed).count + meta.type_info(Listed).size;\n};\n\n\
        const twice := fn(value: u32) -> u32 {\n    return value * 2;\n};\n\n\
        const Row := struct {\n    size: u32 = twice(4);\n    name: String = \"row\";\n};\n\n\
        const LAST_0: *Row = &ROW_0;\nconst ROW_0: Row = .{};\n\n\
        const pair := fn() -> u64 {\n    return 2;\n};\n\n\
        const COUNT: u64 = pair();\nconst COUNTED: u32[COUNT] = .{ 1, 2 };\n"
        .to_owned();
    for count in 0..NESTED_COUNTS {
        source.push_str(&format!(
            "\nconst NESTED_{count}: u64 = nested_{count}();\n\
             const nested_{count} := fn() -> u64 {{\n    \
             let held: u8[NESTED_{}] = .{{}};\n    \
             return 1;\n}};\n",
            count + 1
        ));
    }
    source.push_str(&format!("\nconst NESTED_{NESTED_COUNTS}: u64 = 1;\n"));
    for round in 1..=CONSTANT_ROUNDS {
        let before = round - 1;
        source.push_str(&format!(
            "\nconst SIZE_{round}: u32 = twice({round} * 3) + 1;\n\
             const ROW_{round}: Row = .{{ size = SIZE_{round} + LAST_{before}.size }};\n\
             const TABLE_{round}: Row[3] = .{{ ROW_{before}, ROW_{round}, .{{}} }};\n\
             const LAST_{round}: *Row = &TABLE_{round}[1];\n\
             const read_{round} := fn(index: u64) -> u32 {{\n    \
             let sizes: Slice(*u32) = .{{ SIZE_{round}, {round} }};\n    \
             return *sizes.start + TABLE_{round}[index].size + LAST_{round}.size;\n}};\n"
        ));
    }
    source
});

/// Checks the input's bodies, uncounted; what is left evaluates its constants, each after those it reads, and makes the
/// read-only data the functions that read them lower to.
fn constants_prepare() -> Measured {
    let platform = Platform::simulated(Seed(0), Faults::NONE);
    let files = [(LOAD_ROOT, CONSTANTS.as_bytes()), (STD_CORE_PATH, STD_CORE), ("/toolchain/std/meta.nl", STD_META)];
    for (path, bytes) in files {
        if platform.files.write(Path::new(path), bytes).is_err() {
            panic!("the simulated file system refused {path}");
        }
    }
    let layout = frontend::loader::Layout {
        library: frontend::loader::Library::of_scopes(LOAD_LIBRARY, &["engine", "std"]),
        project: "/project".into(),
    };
    let mut loaded =
        frontend::loader::load(&platform, &ThreadExecutor::new(1), layout, Path::new(LOAD_ROOT), lower::spirv_compile);
    loaded.database.code_hasher_install(lower::function_hash);
    for &file in loaded.database.files() {
        for declaration in loaded.database.declarations(file) {
            black_box(loaded.database.body_check(declaration));
        }
    }
    Box::new(move || {
        let database = &loaded.database;
        for &file in database.files() {
            let diagnostics = database.file_check_diagnostics(file);
            assert!(diagnostics.is_empty(), "every constant has a value: {diagnostics:?}");
        }
        let lowered = loaded.database.functions_lower(&ThreadExecutor::new(1));
        assert!(lowered.count >= CONSTANT_ROUNDS, "every reading function lowers");
        Box::new(loaded)
    })
}

/// `constants_prepare` and its measured part, as `tests/checklist.rs` runs the input.
pub fn constants() {
    drop(constants_prepare()());
}
