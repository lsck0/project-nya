//! The `gungraun` instruction-count gate of every row's input, each a library benchmark named for its row, run at
//! one thread; `cargo xtask bench` runs it with `--save-summary=json` and reads each bench's `Ir`. gungraun's `main!`
//! reads `std::env::args` and reports through `eprintln!`, so this file lifts those two lists, COMPILER_SPEC,
//! Deterministic simulation with seeds and faults.
#![allow(
    clippy::disallowed_methods,
    clippy::disallowed_macros,
    reason = "gungraun's `main!` reads the arguments and prints by itself"
)]

mod inputs;

use gungraun::{library_benchmark, library_benchmark_group, main};

/// What the row's input counts, its preparation run while gungraun sets the bench up, outside the counted
/// instructions; what the measured part returns is dropped after the benchmark function, outside them too.
fn input_prepare(name: &str) -> inputs::Measured {
    match inputs::INPUTS.iter().find(|input| input.name == name) {
        Some(input) => inputs::measured(input),
        None => panic!("{name} is no input of benches/inputs.rs"),
    }
}

#[library_benchmark]
#[bench::lex(args = ("lex"), setup = input_prepare)]
#[bench::parse(args = ("parse"), setup = input_prepare)]
#[bench::format(args = ("format"), setup = input_prepare)]
#[bench::trace_ring(args = ("trace_ring"), setup = input_prepare)]
#[bench::batch(args = ("batch"), setup = input_prepare)]
#[bench::command_parse(args = ("command_parse"), setup = input_prepare)]
#[bench::mutate(args = ("mutate"), setup = input_prepare)]
#[bench::codegen(args = ("codegen"), setup = input_prepare)]
#[bench::codegen_sharing(args = ("codegen_sharing"), setup = input_prepare)]
#[bench::shader(args = ("shader"), setup = input_prepare)]
#[bench::bind(args = ("bind"), setup = input_prepare)]
#[bench::render(args = ("render"), setup = input_prepare)]
#[bench::intern(args = ("intern"), setup = input_prepare)]
#[bench::type_intern(args = ("type_intern"), setup = input_prepare)]
#[bench::memory_owned(args = ("memory_owned"), setup = input_prepare)]
#[bench::memory_push(args = ("memory_push"), setup = input_prepare)]
#[bench::memory_push_vec(args = ("memory_push_vec"), setup = input_prepare)]
#[bench::memory_scope(args = ("memory_scope"), setup = input_prepare)]
#[bench::memory_append(args = ("memory_append"), setup = input_prepare)]
#[bench::memory_append_box(args = ("memory_append_box"), setup = input_prepare)]
#[bench::language_server_edit(args = ("language_server_edit"), setup = input_prepare)]
#[bench::language_server(args = ("language_server"), setup = input_prepare)]
#[bench::language_server_place(args = ("language_server_place"), setup = input_prepare)]
#[bench::editor(args = ("editor"), setup = input_prepare)]
#[bench::generate(args = ("generate"), setup = input_prepare)]
#[bench::load(args = ("load"), setup = input_prepare)]
#[bench::fold(args = ("fold"), setup = input_prepare)]
#[bench::precedence_table(args = ("precedence_table"), setup = input_prepare)]
#[bench::expand(args = ("expand"), setup = input_prepare)]
#[bench::expand_nested(args = ("expand_nested"), setup = input_prepare)]
#[bench::check(args = ("check"), setup = input_prepare)]
#[bench::check_program(args = ("check_program"), setup = input_prepare)]
#[bench::check_ahead(args = ("check_ahead"), setup = input_prepare)]
#[bench::lower_hash(args = ("lower_hash"), setup = input_prepare)]
#[bench::lower(args = ("lower"), setup = input_prepare)]
#[bench::ir(args = ("ir"), setup = input_prepare)]
#[bench::check_literal(args = ("check_literal"), setup = input_prepare)]
#[bench::names(args = ("names"), setup = input_prepare)]
#[bench::query(args = ("query"), setup = input_prepare)]
#[bench::names_layers(args = ("names_layers"), setup = input_prepare)]
#[bench::interpret(args = ("interpret"), setup = input_prepare)]
#[bench::outline(args = ("outline"), setup = input_prepare)]
#[bench::check_grown_std(args = ("check_grown_std"), setup = input_prepare)]
#[bench::constants(args = ("constants"), setup = input_prepare)]
fn input(measured: inputs::Measured) -> inputs::Kept {
    measured()
}

library_benchmark_group!(name = compile_frontend, benchmarks = [input]);

main!(library_benchmark_groups = compile_frontend);
