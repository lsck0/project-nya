//! The program generator, its typed model, the differentials' processes, the mutator, the reducer, every fuzz
//! target's body, the port probes' C twins, the executors P3's differentials compare, the oracle of
//! `tests/oracle/`, the oracles outside the checker and the checkout's `std/`.

pub mod checkout;
pub mod control_forms;
#[cfg(feature = "backend")]
pub mod differential;
pub mod evaluate;
#[cfg(feature = "backend")]
pub mod executors;
pub mod fuzz;
pub mod generate;
pub mod generate_body;
#[cfg(feature = "backend")]
pub mod generate_header;
#[cfg(feature = "backend")]
pub mod generate_ir;
#[cfg(feature = "backend")]
pub mod generate_shader;
#[cfg(feature = "tree_sitter")]
pub mod grammar;
pub mod kept;
pub mod model;
pub mod oracle;
pub mod overloads;
pub mod port;
pub mod reduce;
pub mod session;
pub mod targets;
