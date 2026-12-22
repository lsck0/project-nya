//! The `gungraun` instruction-count gate of every row's input, each a library benchmark named for its row, run at
//! one thread; `cargo xtask bench` runs it with `--save-summary=json` and reads each bench's `Ir`. gungraun's `main!`
//! reads `std::env::args` and reports through `eprintln!`, so this file lifts those two lists, COMPILER_SPEC,
//! Deterministic simulation with seeds and faults.
#![allow(clippy::disallowed_methods, clippy::disallowed_macros)]

mod inputs;

use gungraun::{library_benchmark, library_benchmark_group, main};

/// The row's input, found and prepared while gungraun sets the bench up, outside the counted instructions.
fn input_find(name: &str) -> fn() {
    let Some(input) = inputs::INPUTS.iter().find(|input| input.name == name) else {
        panic!("{name} is no input of benches/inputs.rs");
    };
    if let Some(prepare) = input.prepare {
        prepare();
    }
    input.run
}

#[library_benchmark]
#[bench::lex(input_find("lex"))]
#[bench::trace_ring(input_find("trace_ring"))]
#[bench::command_parse(input_find("command_parse"))]
#[bench::mutate(input_find("mutate"))]
#[bench::codegen(input_find("codegen"))]
#[bench::render(input_find("render"))]
#[bench::intern(input_find("intern"))]
fn input(run: fn()) {
    run();
}

library_benchmark_group!(name = compile_frontend, benchmarks = [input]);

main!(library_benchmark_groups = compile_frontend);
