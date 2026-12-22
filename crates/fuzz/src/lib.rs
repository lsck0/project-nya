//! The program generator, the mutator, the reducer and every fuzz target's body.

pub mod fuzz;
#[cfg(feature = "backend")]
pub mod generate_ir;
pub mod reduce;
pub mod targets;
