//! The tests of `crates/harness`, one module per source file.

mod crash;
mod intern;
mod invariant;
mod jobs;
mod log;
#[path = "../process.rs"]
#[allow(dead_code, reason = "this target starts its processes itself, not through `cli::run`")]
mod process;
mod sim;
mod trace;
