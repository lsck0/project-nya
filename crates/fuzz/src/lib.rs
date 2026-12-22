//! The program generator, its typed model, the differentials' processes, the mutator, the reducer and every fuzz
//! target's body.

pub mod differential;
pub mod fuzz;
#[cfg(feature = "backend")]
pub mod generate_ir;
pub mod model;
pub mod reduce;
pub mod targets;
