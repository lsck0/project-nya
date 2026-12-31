//! What every crate shares: simulation, the executor, interners, tracing, the logger and the crash funnel, and the
//! meter of allocator calls, which `crates/nya_native` holds for its allocator.

pub mod crash;
pub mod intern;
pub mod invariant;
pub mod jobs;
pub mod log;
pub mod sim;
pub mod trace;

pub use crash::{NotSupported, not_supported};
pub use nya_native::memory;
pub use nya_native::meter;
pub use nya_native::reserve;
pub use nya_native::target;
