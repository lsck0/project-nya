//! Every bench's input as one function, which `benches/compile_frontend.rs`, `benches/compile_frontend_ir.rs` and
//! `tests/checklist.rs` call: a `[stage]` row's `bench = "compile_frontend::<name>"` names `inputs::<name>`. Each runs
//! its stage on a one-thread `ThreadExecutor`.

pub struct Input {
    pub name: &'static str,
    pub run: fn(),
}

pub const INPUTS: &[Input] = &[];
