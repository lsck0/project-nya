//! The tests of `crates/fuzz`, one module per source file.

mod checkout;
mod control_forms;
mod differential;
mod evaluate;
mod executors;
mod fuzz;
mod generate;
mod generate_body;
mod generate_header;
mod generate_ir;
mod generate_shader;
mod grammar;
mod kept;
mod model;
mod oracle;
mod overloads;
mod port;
#[path = "../process.rs"]
#[allow(dead_code, reason = "this target starts its processes itself, not through `cli::run`")]
mod process;
mod reduce;
mod session;
mod shifts;
mod targets;
