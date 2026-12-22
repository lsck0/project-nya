//! The program generator, its typed model, the differentials' processes, the mutator, the reducer, every fuzz
//! target's body and the port probes' C twins.

pub mod differential;
pub mod fuzz;
#[cfg(feature = "backend")]
pub mod generate_ir;
pub mod model;
pub mod port;
pub mod reduce;
pub mod targets;
