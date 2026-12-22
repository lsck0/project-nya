//! What every crate shares: simulation, the executor, interners, tracing, the logger and the crash funnel.

pub mod crash;
pub mod intern;
pub mod jobs;
pub mod log;
pub mod sim;
pub mod trace;

pub use crash::{NotSupported, not_supported};
