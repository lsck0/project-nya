//! The program generator, its typed model, the differentials' processes, the mutator, the reducer, every fuzz
//! target's body, the port probes' C twins, the executors P3's differentials compare, the oracle of
//! `engine/oracle/` and the oracles outside the checker.

pub mod differential;
#[cfg(feature = "backend")]
pub mod executors;
pub mod fuzz;
pub mod generate;
#[cfg(feature = "backend")]
pub mod generate_ir;
#[cfg(feature = "tree_sitter")]
pub mod grammar;
pub mod model;
#[cfg(feature = "backend")]
pub mod oracle;
pub mod port;
pub mod reduce;
pub mod targets;
